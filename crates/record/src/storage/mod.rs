use ir::{Exchange, SerializationError};
use std::error::Error;
use std::{io, path::PathBuf};
use thiserror::Error;
mod fs_recorder;
mod redaction;

pub use fs_recorder::{FSRecorder, WriterPanicked};
pub use redaction::{HeaderNamePattern, QueryRule, RedactionError, Redactions};

#[derive(Debug, Error)]
pub enum StorageRecorderError {
    #[error("could not create directory {1}. Underlying issue: {0}")]
    CreateDirError(io::Error, PathBuf),
    #[error("could not prepare the staging directory '{1}'. Underlying issue: {0}")]
    StagingDirError(io::Error, PathBuf),
    #[error("could not serialize the exchange. Underlying issue: {0}")]
    ExchangeSerializationError(#[from] SerializationError),
    #[error("could not write to path '{1}'. Underlying issue: {0}")]
    WriteIssue(io::Error, PathBuf),
    #[error("could not rename from '{1}' to '{2}. Underlying issue: {0}")]
    RenameError(io::Error, PathBuf, PathBuf),
    #[error("could not save the exchange, writer is closed. Send error: {0}")]
    WriterClosed(Box<dyn Error + Send + Sync>),
}

pub trait Recorder: Sized {
    fn save(&self, exchange: Exchange) -> Result<(), StorageRecorderError>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use http::HeaderMap;
    use ir::Format;
    use tempfile::TempDir;

    #[test]
    fn recorded_exchange_round_trips_through_one_file_in_the_mock_dir() {
        let dir = TempDir::new().unwrap();
        let exchange = || {
            Exchange::with_headers(
                "user_login-2",
                HeaderMap::new().into(),
                HeaderMap::new().into(),
            )
        };
        let (recorder, writer) = FSRecorder::new(
            dir.path(),
            Format::Ron,
            Redactions::new(vec![], vec![], vec![]).unwrap(),
            tokio::sync::oneshot::channel().0,
        )
        .unwrap();

        recorder.save(exchange()).unwrap();
        drop(recorder);
        writer.wait().unwrap();

        let files: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(files, ["user_login-2.ron"]);
        let written = std::fs::read(dir.path().join(&files[0])).unwrap();
        assert_eq!(ir::deserialize(&written, Format::Ron).unwrap(), exchange());
    }
}
