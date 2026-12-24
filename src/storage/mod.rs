use ir::{DeserializationError, Exchange, Id, SerializationError};
use std::error::Error;
use std::{ffi::OsString, io, path::PathBuf};
use thiserror::Error;
mod fs_matcher;
mod fs_recorder;
mod redaction;

pub use fs_matcher::FSMatcher;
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

#[derive(Debug, Error)]
pub enum StorageMatcherError {
    #[error("could not deserialize the exchange at {1}. Underlying issue: {0}")]
    ExchangeSerialization(DeserializationError, PathBuf),
    #[error(
        "file at {:?} does not have the expected filename: {:?}",
        path,
        expected_filename
    )]
    ExchangeSerializationFilename {
        path: PathBuf,
        expected_filename: OsString,
    },
    #[error("error reading '{1}. Underlying issue: {0}")]
    ReadFile(io::Error, PathBuf),
    #[error("could not walk directory '{1}. Underlying issue: {0}")]
    RecursiveDirWalking(io::Error, PathBuf),
}

pub trait Matcher: Sized {
    fn matches(&self, id: Id) -> Option<&Exchange>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use http::HeaderMap;
    use ir::Format;
    use tempfile::TempDir;

    #[test]
    fn recorded_exchange_replays_from_one_file_in_the_mock_dir() {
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
        let matcher = FSMatcher::new(dir.path(), Format::Ron).unwrap();
        let id = Id::parse(b"user_login-2").unwrap();
        assert_eq!(matcher.matches(id), Some(&exchange()));
    }
}
