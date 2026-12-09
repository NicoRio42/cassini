//! A job of the web interface: download the selected tiles into the input
//! directory, then run `cassini batch` on it in a child process, so that a
//! failing batch never takes the server down and cancelling it is killing
//! the process.

use log::info;
use reqwest::blocking::Client;
use serde::Serialize;
use std::{
    ffi::OsString,
    fs,
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Condvar, Mutex,
    },
    thread::{sleep, spawn},
    time::Duration,
};

use super::ign::IgnTile;
use crate::{
    error::{CassiniError, Result, ResultContext},
    net::http::{self, Cancel, RetryPolicy},
    pipeline::options::BatchOptions,
};

/// The log lines a job keeps, the oldest ones dropped first.
const MAX_LOG_LINES: usize = 5000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    Downloading,
    Processing,
    Done,
    Failed,
    Cancelled,
}

impl JobStatus {
    pub fn is_running(self) -> bool {
        matches!(self, Self::Downloading | Self::Processing)
    }
}

/// The file being downloaded.
#[derive(Clone, Debug, Serialize)]
pub struct Download {
    file_name: String,
    /// Its rank among the files to download, from 1.
    index: usize,
    count: usize,
    bytes: u64,
    total: Option<u64>,
}

/// What the web interface shows of a job.
#[derive(Debug, Serialize)]
pub struct JobSnapshot {
    status: JobStatus,
    error: Option<String>,
    tiles: Vec<String>,
    download: Option<Download>,
    /// The log lines from `since`, or from the oldest one kept.
    logs: Vec<String>,
    /// The index of the next log line, the `since` of the next snapshot.
    next_log_index: usize,
}

struct JobState {
    status: JobStatus,
    error: Option<String>,
    download: Option<Download>,
    logs: Vec<String>,
    /// The index of `logs[0]` among every line of the job.
    first_log_index: usize,
}

/// What a job runs on: the tiles and where their files go.
pub struct JobInput {
    pub tiles: Vec<IgnTile>,
    pub options: BatchOptions,
    pub config_path: PathBuf,
    pub input_dir: PathBuf,
    pub output_dir: PathBuf,
}

pub struct Job {
    tile_ids: Vec<String>,
    state: Mutex<JobState>,
    cancelled: AtomicBool,
    cancel_wakeup: Condvar,
    child: Mutex<Option<Child>>,
}

impl Job {
    /// Checks the options and starts the job in its own thread.
    pub fn start(mut input: JobInput, client: Client) -> Result<Arc<Self>> {
        input.options.validate()?;
        let batch_args = input.options.to_args();
        let job = Arc::new(Self {
            tile_ids: input.tiles.iter().map(|tile| tile.id.clone()).collect(),
            state: Mutex::new(JobState {
                status: JobStatus::Downloading,
                error: None,
                download: None,
                logs: vec![],
                first_log_index: 0,
            }),
            cancelled: AtomicBool::new(false),
            cancel_wakeup: Condvar::new(),
            child: Mutex::new(None),
        });

        let running = job.clone();
        spawn(move || {
            let (status, error) = match running.run(&input, &batch_args, &client) {
                Ok(status) => (status, None),
                Err(_) if running.is_cancelled() => (JobStatus::Cancelled, None),
                Err(error) => {
                    let message = super::error_message(&error);
                    running.log(format!("Error: {message}"));
                    (JobStatus::Failed, Some(message))
                }
            };
            let mut state = running.state.lock().unwrap();
            state.status = status;
            state.error = error;
            state.download = None;
        });
        Ok(job)
    }

    pub fn status(&self) -> JobStatus {
        self.state.lock().unwrap().status
    }

    pub fn snapshot(&self, since: usize) -> JobSnapshot {
        let state = self.state.lock().unwrap();
        let start = since
            .saturating_sub(state.first_log_index)
            .min(state.logs.len());
        JobSnapshot {
            status: state.status,
            error: state.error.clone(),
            tiles: self.tile_ids.clone(),
            download: state.download.clone(),
            logs: state.logs[start..].to_vec(),
            next_log_index: state.first_log_index + state.logs.len(),
        }
    }

    /// Stops the download or kills the batch, whichever is running.
    pub fn cancel(&self) {
        {
            // Use the retry wait's mutex to avoid missing a cancellation
            // between testing the flag and going to sleep.
            let _state = self.state.lock().unwrap();
            self.cancelled.store(true, Ordering::SeqCst);
            self.cancel_wakeup.notify_all();
        }
        if let Some(child) = self.child.lock().unwrap().as_mut() {
            let _ = child.kill();
        }
    }

    fn log(&self, line: String) {
        info!("{line}");
        self.push_log(line);
    }

    fn push_log(&self, line: String) {
        let mut state = self.state.lock().unwrap();
        state.logs.push(line);
        if state.logs.len() > MAX_LOG_LINES {
            let dropped = state.logs.len() - MAX_LOG_LINES;
            state.logs.drain(..dropped);
            state.first_log_index += dropped;
        }
    }

    fn run(
        self: &Arc<Self>,
        input: &JobInput,
        batch_args: &[OsString],
        client: &Client,
    ) -> Result<JobStatus> {
        fs::create_dir_all(&input.input_dir).context(format!(
            "could not create input directory `{}`",
            input.input_dir.display()
        ))?;

        let files: Vec<(&str, PathBuf)> = input
            .tiles
            .iter()
            .flat_map(|tile| {
                [
                    (
                        tile.laz_url.as_str(),
                        input.input_dir.join(&tile.laz_file_name),
                    ),
                    (
                        tile.dem_url.as_str(),
                        input.input_dir.join(&tile.dem_file_name),
                    ),
                ]
            })
            .collect();

        for (index, (url, path)) in files.iter().enumerate() {
            if self.is_cancelled() {
                return Ok(JobStatus::Cancelled);
            }
            if path.exists() {
                self.log(format!("{} is already downloaded", path.display()));
                continue;
            }
            let download = Download {
                file_name: file_name(path),
                index: index + 1,
                count: files.len(),
                bytes: 0,
                total: None,
            };
            self.state.lock().unwrap().download = Some(download);
            self.log(format!("Downloading {}", path.display()));
            if !self.download_file(client, url, path)? {
                return Ok(JobStatus::Cancelled);
            }
        }

        if self.is_cancelled() {
            return Ok(JobStatus::Cancelled);
        }
        {
            let mut state = self.state.lock().unwrap();
            state.status = JobStatus::Processing;
            state.download = None;
        }
        self.run_batch(input, batch_args)
    }

    /// Downloads `url` to `path`, through a `.part` file renamed when
    /// complete. Returns `false` if the job was cancelled meanwhile.
    fn download_file(&self, client: &Client, url: &str, path: &Path) -> Result<bool> {
        http::download_to(
            path,
            url,
            |client| client.get(url),
            &http::Download {
                client,
                policy: RetryPolicy::DOWNLOADS,
                cancel: self,
                on_retry: &|error, delay, retries_left| {
                    self.log(format!(
                        "Download failed: {}. Retrying in {delay:.0?} ({retries_left} retries left)",
                        error.with_causes()
                    ))
                },
                on_progress: &|bytes, total| {
                    if let Some(download) = self.state.lock().unwrap().download.as_mut() {
                        download.bytes = bytes;
                        download.total = total;
                    }
                },
                // The DEM service answers errors with an XML document and
                // status 200.
                reject_documents: true,
            },
        )
    }

    fn run_batch(self: &Arc<Self>, input: &JobInput, batch_args: &[OsString]) -> Result<JobStatus> {
        let executable =
            std::env::current_exe().context("could not find the cassini executable")?;
        let mut command = Command::new(executable);
        command
            .arg("batch")
            .arg(&input.input_dir)
            .arg("--output-dir")
            .arg(&input.output_dir)
            .arg("--config")
            .arg(&input.config_path)
            .args(batch_args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        self.log(format!(
            "Running cassini {}",
            command
                .get_args()
                .map(|arg| arg.to_string_lossy())
                .collect::<Vec<_>>()
                .join(" ")
        ));

        let mut child = command.spawn().context("could not start cassini batch")?;
        let readers: Vec<_> = [
            child
                .stdout
                .take()
                .map(|out| Box::new(out) as Box<dyn Read + Send>),
            child
                .stderr
                .take()
                .map(|err| Box::new(err) as Box<dyn Read + Send>),
        ]
        .into_iter()
        .flatten()
        .map(|output| {
            let job = self.clone();
            spawn(move || {
                for line in BufReader::new(output).lines().map_while(|line| line.ok()) {
                    eprintln!("{line}");
                    job.push_log(line);
                }
            })
        })
        .collect();

        *self.child.lock().unwrap() = Some(child);
        if self.is_cancelled() {
            self.cancel();
        }

        // Polled, so that `cancel` can take the child to kill it meanwhile.
        let exit_status = loop {
            let status = self
                .child
                .lock()
                .unwrap()
                .as_mut()
                .expect("the batch child process is stored")
                .try_wait()
                .context("could not wait for cassini batch")?;
            if let Some(status) = status {
                break status;
            }
            sleep(Duration::from_millis(200));
        };
        for reader in readers {
            let _ = reader.join();
        }
        *self.child.lock().unwrap() = None;

        if self.is_cancelled() {
            self.log("Cancelled".to_owned());
            Ok(JobStatus::Cancelled)
        } else if exit_status.success() {
            self.log("Done".to_owned());
            Ok(JobStatus::Done)
        } else {
            Err(CassiniError::InvalidInput {
                message: format!("cassini batch failed ({exit_status})"),
            })
        }
    }
}

impl Cancel for Job {
    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    fn wait(&self, delay: Duration) {
        let state = self.state.lock().unwrap();
        let _ = self
            .cancel_wakeup
            .wait_timeout_while(state, delay, |_| !self.is_cancelled())
            .unwrap();
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Write, net::TcpListener, time::Instant};
    use tiny_http::{Header, Response, Server};

    fn start_download(url: String, dir: &Path) -> Arc<Job> {
        Job::start(
            JobInput {
                tiles: vec![IgnTile {
                    id: "test".to_owned(),
                    min_x: 0,
                    max_y: 1000,
                    laz_url: url.clone(),
                    dem_url: url,
                    laz_file_name: "tile.laz".to_owned(),
                    dem_file_name: "tile.tif".to_owned(),
                    points: 0,
                    corners: [[0.0; 2]; 4],
                }],
                options: BatchOptions::default(),
                config_path: dir.join("config.json"),
                input_dir: dir.to_owned(),
                output_dir: dir.join("out"),
            },
            Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(2))
                .build()
                .unwrap(),
        )
        .unwrap()
    }

    fn wait_until(condition: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(3);
        while !condition() {
            assert!(Instant::now() < deadline, "job did not respond in time");
            sleep(Duration::from_millis(5));
        }
    }

    fn assert_cancelled(job: &Job) {
        wait_until(|| !job.status().is_running());
        let snapshot = job.snapshot(0);
        assert_eq!(snapshot.status, JobStatus::Cancelled);
        assert!(snapshot.error.is_none());
        assert!(snapshot.download.is_none());
    }

    #[test]
    fn cancellation_during_a_request_takes_precedence_over_http_errors() {
        for status in [503, 404] {
            let dir = tempfile::tempdir().unwrap();
            let server = Server::http(("127.0.0.1", 0)).unwrap();
            let job = start_download(format!("http://{}/tile", server.server_addr()), dir.path());
            let request = server
                .recv_timeout(Duration::from_secs(3))
                .unwrap()
                .unwrap();
            job.cancel();
            request
                .respond(
                    Response::empty(status)
                        .with_header(Header::from_bytes("Retry-After", "60").unwrap()),
                )
                .unwrap();
            assert_cancelled(&job);
            assert!(server.try_recv().unwrap().is_none());
            assert!(!dir.path().join("tile.laz").exists());
        }
    }

    #[test]
    fn cancellation_interrupts_retry_after_without_another_request() {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::http(("127.0.0.1", 0)).unwrap();
        let job = start_download(format!("http://{}/tile", server.server_addr()), dir.path());
        server
            .recv_timeout(Duration::from_secs(3))
            .unwrap()
            .unwrap()
            .respond(
                Response::empty(503).with_header(Header::from_bytes("Retry-After", "60").unwrap()),
            )
            .unwrap();
        wait_until(|| {
            job.snapshot(0)
                .logs
                .iter()
                .any(|line| line.contains("Retrying"))
        });
        job.cancel();
        assert_cancelled(&job);
        assert!(server.try_recv().unwrap().is_none());
    }

    #[test]
    fn cancellation_after_a_read_failure_removes_the_partial_download() {
        let dir = tempfile::tempdir().unwrap();
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let job = start_download(
            format!("http://{}/tile", listener.local_addr().unwrap()),
            dir.path(),
        );
        let (mut stream, _) = listener.accept().unwrap();
        // The request has no body, so it ends with its first blank line.
        let mut request = BufReader::new(&stream);
        let mut line = String::new();
        while line != "\r\n" {
            line.clear();
            assert_ne!(request.read_line(&mut line).unwrap(), 0);
        }
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\npartial")
            .unwrap();
        drop(stream);
        wait_until(|| {
            job.snapshot(0)
                .logs
                .iter()
                .any(|line| line.contains("Retrying"))
        });
        assert!(dir.path().join("tile.laz.part").exists());
        job.cancel();
        assert_cancelled(&job);
        assert!(!dir.path().join("tile.laz.part").exists());
        assert!(!dir.path().join("tile.laz").exists());
        listener.set_nonblocking(true).unwrap();
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }
}
