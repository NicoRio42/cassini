use std::{error::Error as StdError, fmt, path::PathBuf};

pub type Result<T> = std::result::Result<T, CassiniError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Lidar,
    Render,
}

impl fmt::Display for Stage {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Lidar => "LiDAR processing",
            Self::Render => "map rendering",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TileId {
    pub min_x: i64,
    pub min_y: i64,
    pub max_x: i64,
    pub max_y: i64,
}

impl fmt::Display for TileId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "({}, {})-({}, {})",
            self.min_x, self.min_y, self.max_x, self.max_y
        )
    }
}

#[derive(Debug, thiserror::Error)]
pub enum CassiniError {
    #[error("invalid input: {message}")]
    InvalidInput { message: String },

    #[error("invalid configuration: {message}")]
    InvalidConfig { message: String },

    #[error("invalid artifact `{path}`: {message}")]
    InvalidArtifact { path: PathBuf, message: String },

    #[error("could not upgrade Cassini: {message}")]
    Upgrade { message: String },

    #[error("request to `{url}` returned HTTP status {status}")]
    HttpStatus { url: String, status: u16 },

    #[error("the download of `{url}` ended after {received} of its {expected} bytes")]
    IncompleteDownload {
        url: String,
        received: u64,
        expected: u64,
    },

    #[error("{context}")]
    Operation {
        context: String,
        #[source]
        source: Box<dyn StdError + Send + Sync>,
    },

    #[error("worker panicked during {stage}{tile_suffix}: {message}")]
    WorkerPanicked {
        stage: Stage,
        tile_suffix: String,
        message: String,
    },

    #[error("batch processing failed for {failure_count} tile(s)")]
    Batch {
        failure_count: usize,
        failures: Vec<CassiniError>,
    },
}

impl CassiniError {
    pub fn operation(
        context: impl Into<String>,
        source: impl StdError + Send + Sync + 'static,
    ) -> Self {
        Self::Operation {
            context: context.into(),
            source: Box::new(source),
        }
    }

    /// The error and its causes on one line.
    pub fn with_causes(&self) -> String {
        let mut message = self.to_string();
        let mut source = StdError::source(self);
        while let Some(cause) = source {
            message.push_str(&format!(": {cause}"));
            source = cause.source();
        }
        message
    }

    pub fn tile_suffix(tile: Option<TileId>) -> String {
        tile.map(|tile| format!(" for tile {tile}"))
            .unwrap_or_default()
    }
}

pub trait ResultContext<T> {
    fn context(self, context: impl Into<String>) -> Result<T>;
}

impl<T, E> ResultContext<T> for std::result::Result<T, E>
where
    E: StdError + Send + Sync + 'static,
{
    fn context(self, context: impl Into<String>) -> Result<T> {
        self.map_err(|source| CassiniError::operation(context, source))
    }
}
