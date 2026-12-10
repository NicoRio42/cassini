//! The HTTP client of every request Cassini makes, the retries of transient
//! failures, and downloads to files.

use reqwest::{
    blocking::{Client, RequestBuilder, Response},
    header::{CONTENT_TYPE, RETRY_AFTER},
    StatusCode,
};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    thread::sleep,
    time::{Duration, SystemTime},
};

use crate::error::{CassiniError, Result};

/// The `User-Agent` of every request.
pub const USER_AGENT: &str = concat!(
    env!("CARGO_PKG_NAME"),
    "/",
    env!("CARGO_PKG_VERSION"),
    " (+",
    env!("CARGO_PKG_REPOSITORY"),
    ")"
);

/// A client with Cassini's user agent. `timeout` applies to the request
/// until the response headers arrive, then to each read of the response
/// body, not to a whole download. `connect_timeout` limits the connection,
/// within `timeout`.
pub fn client(connect_timeout: Option<Duration>, timeout: Duration) -> Result<Client> {
    let builder = Client::builder().user_agent(USER_AGENT).timeout(timeout);
    let builder = match connect_timeout {
        Some(connect_timeout) => builder.connect_timeout(connect_timeout),
        None => builder,
    };
    builder
        .build()
        .map_err(|error| CassiniError::operation("could not create the HTTP client", error))
}

/// `response`, or an error if its status is not a success.
pub fn check_status(response: Response, url: &str) -> Result<Response> {
    let status = response.status();
    if !status.is_success() {
        return Err(CassiniError::HttpStatus {
            url: url.to_owned(),
            status: status.as_u16(),
        });
    }
    Ok(response)
}

/// Whether a request that got `status` may succeed later.
pub fn is_transient_status(status: StatusCode) -> bool {
    matches!(status.as_u16(), 429 | 500 | 502 | 503 | 504)
}

/// How a request is retried after a transient failure.
#[derive(Clone, Copy, Debug)]
pub struct RetryPolicy {
    /// The retries after the first attempt.
    pub retries: usize,
    /// The delay before a retry, unless the server sets one.
    pub default_delay: Duration,
    /// The longest delay a server's `Retry-After` can set.
    pub max_delay: Duration,
}

impl RetryPolicy {
    /// The policy of the downloads: 5 retries, 5 s apart unless the server
    /// asks for up to a minute.
    pub const DOWNLOADS: Self = Self {
        retries: 5,
        default_delay: Duration::from_secs(5),
        max_delay: Duration::from_secs(60),
    };

    /// The delay before retrying the request that got `response`: its
    /// `Retry-After`, up to `max_delay`, or `default_delay`.
    pub fn delay_after(&self, response: &Response) -> Duration {
        response
            .headers()
            .get(RETRY_AFTER)
            .and_then(|value| value.to_str().ok())
            .and_then(parse_retry_after)
            .unwrap_or(self.default_delay)
            .min(self.max_delay)
    }

    /// Runs `attempt` until it succeeds, fails for good, or the retries run
    /// out, waiting with `cancel` between attempts and telling `on_retry`
    /// about each failure retried. Returns `None` if `cancel` is cancelled,
    /// which takes precedence over the result of the attempt it interrupts.
    pub fn run<T>(
        &self,
        cancel: &dyn Cancel,
        on_retry: &dyn Fn(&CassiniError, Duration, usize),
        mut attempt: impl FnMut() -> std::result::Result<T, Failure>,
    ) -> Result<Option<T>> {
        let mut retries_left = self.retries;
        loop {
            if cancel.is_cancelled() {
                return Ok(None);
            }
            let result = attempt();
            if cancel.is_cancelled() {
                return Ok(None);
            }
            match result {
                Ok(value) => return Ok(Some(value)),
                Err(Failure::Fatal(error)) => return Err(error),
                Err(Failure::Retry { delay, error }) => {
                    if retries_left == 0 {
                        return Err(error);
                    }
                    retries_left -= 1;
                    on_retry(&error, delay, retries_left);
                    cancel.wait(delay);
                }
            }
        }
    }
}

/// A failed attempt of a request.
pub enum Failure {
    /// A failure that may not happen again, retried after `delay`. `error`
    /// is the failure of the request if no retry is left.
    Retry {
        delay: Duration,
        error: CassiniError,
    },
    /// A failure that would happen again.
    Fatal(CassiniError),
}

/// What stops a request between its attempts.
pub trait Cancel {
    fn is_cancelled(&self) -> bool;

    /// Waits `delay`, or less if cancelled meanwhile.
    fn wait(&self, delay: Duration);
}

/// The requests that only stop when they succeed or fail.
pub struct NeverCancelled;

impl Cancel for NeverCancelled {
    fn is_cancelled(&self) -> bool {
        false
    }

    fn wait(&self, delay: Duration) {
        sleep(delay);
    }
}

/// How [`download_to`] downloads.
pub struct Download<'a> {
    pub client: &'a Client,
    pub policy: RetryPolicy,
    pub cancel: &'a dyn Cancel,
    /// Called with each failure retried, the delay before the retry and the
    /// retries left.
    pub on_retry: &'a dyn Fn(&CassiniError, Duration, usize),
    /// Called with the bytes received and the `Content-Length`, at the start
    /// of each attempt and as the body arrives.
    pub on_progress: &'a dyn Fn(u64, Option<u64>),
    /// Whether an XML or HTML response is an error: some services answer
    /// errors with such a document and status 200.
    pub reject_documents: bool,
}

/// The temporary file of a download to `path`.
pub fn part_path(path: &Path) -> PathBuf {
    let mut part_path = path.as_os_str().to_owned();
    part_path.push(".part");
    PathBuf::from(part_path)
}

/// Downloads the response to `request`, a request to `url`, to `path`
/// through its [`part_path`], renamed once complete, so that an existing
/// file at `path` is always whole. Retries after transient failures,
/// including a body shorter than its `Content-Length`. Returns `false` if
/// cancelled, leaving nothing at `path`.
pub fn download_to(
    path: &Path,
    url: &str,
    request: impl Fn(&Client) -> RequestBuilder,
    download: &Download,
) -> Result<bool> {
    let part_path = part_path(path);
    let result = download.policy.run(download.cancel, download.on_retry, || {
        download_attempt(&part_path, url, &request, download)
    });
    match result {
        Ok(Some(())) => {}
        Ok(None) | Err(_) => {
            // The partial file of an attempt, kept while it is retried.
            let _ = fs::remove_file(&part_path);
            return result.map(|_| false);
        }
    }
    fs::rename(&part_path, path).map_err(|error| {
        CassiniError::operation(
            format!(
                "could not rename `{}` to `{}`",
                part_path.display(),
                path.display()
            ),
            error,
        )
    })?;
    Ok(true)
}

/// Downloads to `part_path`. Stops without error if cancelled, which
/// [`RetryPolicy::run`] then reports.
fn download_attempt(
    part_path: &Path,
    url: &str,
    request: &impl Fn(&Client) -> RequestBuilder,
    download: &Download,
) -> std::result::Result<(), Failure> {
    let retry = |error: CassiniError| Failure::Retry {
        delay: download.policy.default_delay,
        error,
    };
    let could_not_download = |error: reqwest::Error| {
        CassiniError::operation(format!("could not download `{url}`"), error)
    };

    let mut response = request(download.client)
        .send()
        .map_err(|error| retry(could_not_download(error)))?;

    let status = response.status();
    if !status.is_success() {
        let error = CassiniError::HttpStatus {
            url: url.to_owned(),
            status: status.as_u16(),
        };
        return Err(if is_transient_status(status) {
            Failure::Retry {
                delay: download.policy.delay_after(&response),
                error,
            }
        } else {
            Failure::Fatal(error)
        });
    }

    if download.reject_documents {
        let content_type = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
            .to_owned();
        if content_type.contains("xml") || content_type.contains("html") {
            let body = response.text().unwrap_or_default();
            return Err(Failure::Fatal(CassiniError::InvalidInput {
                message: format!(
                    "`{url}` returned `{content_type}` instead of a file: {}",
                    body.chars().take(500).collect::<String>()
                ),
            }));
        }
    }

    let total = response.content_length();
    (download.on_progress)(0, total);

    let fail = |context: String| {
        move |error: std::io::Error| Failure::Fatal(CassiniError::operation(context, error))
    };
    let mut file = File::create(part_path)
        .map_err(fail(format!("could not create `{}`", part_path.display())))?;
    let mut buffer = vec![0; 1 << 18];
    let mut received = 0;
    loop {
        if download.cancel.is_cancelled() {
            return Ok(());
        }
        let read = response.read(&mut buffer).map_err(|error| {
            retry(CassiniError::operation(
                format!("could not download `{url}`"),
                error,
            ))
        })?;
        if read == 0 {
            break;
        }
        file.write_all(&buffer[..read])
            .map_err(fail(format!("could not write `{}`", part_path.display())))?;
        received += read as u64;
        (download.on_progress)(received, total);
    }
    file.flush()
        .map_err(fail(format!("could not write `{}`", part_path.display())))?;

    match total {
        Some(expected) if received != expected => Err(retry(CassiniError::IncompleteDownload {
            url: url.to_owned(),
            received,
            expected,
        })),
        _ => Ok(()),
    }
}

fn parse_retry_after(value: &str) -> Option<Duration> {
    if let Ok(seconds) = value.parse::<u64>() {
        return Some(Duration::from_secs(seconds));
    }

    httpdate::parse_http_date(value).ok().map(|date| {
        date.duration_since(SystemTime::now())
            .unwrap_or(Duration::ZERO)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, net::TcpListener, thread::spawn};
    use tiny_http::{Header, Response, Server};

    #[test]
    fn parses_retry_after_as_seconds() {
        assert_eq!(parse_retry_after("12"), Some(Duration::from_secs(12)));
    }

    #[test]
    fn parses_retry_after_as_http_date() {
        assert!(parse_retry_after("Wed, 21 Oct 2099 07:28:00 GMT").is_some());
    }

    #[test]
    fn ignores_invalid_retry_after() {
        assert_eq!(parse_retry_after("not a delay"), None);
    }

    /// The retries of `RetryPolicy::DOWNLOADS`, without waiting.
    const NO_WAIT: RetryPolicy = RetryPolicy {
        retries: 2,
        default_delay: Duration::ZERO,
        max_delay: Duration::ZERO,
    };

    fn test_client() -> Client {
        Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(2))
            .build()
            .unwrap()
    }

    fn download(path: &Path, url: &str) -> Result<bool> {
        let client = test_client();
        download_to(
            path,
            url,
            |client| client.get(url),
            &Download {
                client: &client,
                policy: NO_WAIT,
                cancel: &NeverCancelled,
                on_retry: &|_, _, _| {},
                on_progress: &|_, _| {},
                reject_documents: true,
            },
        )
    }

    #[test]
    fn retries_transient_failures_then_gives_up() {
        let attempts = Cell::new(0);
        let error = NO_WAIT
            .run(&NeverCancelled, &|_, _, _| {}, || {
                attempts.set(attempts.get() + 1);
                Err::<(), _>(Failure::Retry {
                    delay: Duration::ZERO,
                    error: CassiniError::HttpStatus {
                        url: "url".to_owned(),
                        status: 503,
                    },
                })
            })
            .unwrap_err();
        assert_eq!(attempts.get(), 3);
        assert!(matches!(
            error,
            CassiniError::HttpStatus { status: 503, .. }
        ));
    }

    #[test]
    fn downloads_through_a_part_file_and_retries_server_errors() {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::http(("127.0.0.1", 0)).unwrap();
        let url = format!("http://{}/file", server.server_addr());
        let serving = spawn(move || {
            let responses = [
                Response::from_string("").with_status_code(503),
                Response::from_string("content"),
            ];
            for response in responses {
                server.recv().unwrap().respond(response).unwrap();
            }
        });

        let path = dir.path().join("file.laz");
        assert!(download(&path, &url).unwrap());
        serving.join().unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "content");
        assert!(!part_path(&path).exists());
    }

    #[test]
    fn fails_on_a_client_error_or_a_document_without_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::http(("127.0.0.1", 0)).unwrap();
        let url = format!("http://{}/file", server.server_addr());
        let serving = spawn(move || {
            let xml = Header::from_bytes("Content-Type", "application/xml").unwrap();
            let responses = [
                Response::from_string("").with_status_code(404),
                Response::from_string("<error/>").with_header(xml),
            ];
            for response in responses {
                server.recv().unwrap().respond(response).unwrap();
            }
        });

        let path = dir.path().join("file.tif");
        let error = download(&path, &url).unwrap_err();
        assert!(matches!(
            error,
            CassiniError::HttpStatus { status: 404, .. }
        ));
        let error = download(&path, &url).unwrap_err();
        assert!(error.to_string().contains("instead of a file"), "{error}");
        serving.join().unwrap();
        assert!(!path.exists());
        assert!(!part_path(&path).exists());
    }

    #[test]
    fn retries_a_body_shorter_than_its_content_length() {
        let dir = tempfile::tempdir().unwrap();
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let url = format!("http://{}/file", listener.local_addr().unwrap());
        let serving = spawn(move || {
            for _ in 0..=NO_WAIT.retries {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = std::io::BufReader::new(&stream);
                let mut line = String::new();
                while line != "\r\n" {
                    line.clear();
                    std::io::BufRead::read_line(&mut request, &mut line).unwrap();
                }
                stream
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\npartial")
                    .unwrap();
            }
        });

        let path = dir.path().join("file.laz");
        assert!(download(&path, &url).is_err());
        serving.join().unwrap();
        assert!(!path.exists());
        assert!(!part_path(&path).exists());
    }
}
