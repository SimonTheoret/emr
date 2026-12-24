use ron::{de, ser::to_string_pretty};
use std::{
    ffi::OsString,
    io,
    path::{Path, PathBuf},
};

#[cfg(feature = "json")]
use serde_json::{from_slice, to_string_pretty as json_pretty_string};

use crate::Format;
use crate::ir::{Exchange, Id};
use std::error::Error;
use thiserror::Error;
mod fs_matcher;
mod fs_recorder;
mod mock_file_name;
mod redaction;

pub use fs_matcher::FSMatcher;
pub use fs_recorder::{FSRecorder, WriterPanicked};
use mock_file_name::MockFileName;
pub use redaction::{HeaderNamePattern, QueryRule, RedactionError, Redactions};

const STAGING_DIR: &str = ".erm-staging";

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

#[derive(Debug, Error)]
pub struct SerializationError(Box<dyn Error + Send + Sync>);
impl std::fmt::Display for SerializationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

fn serialize(ex: Exchange, format: Format) -> Result<String, SerializationError> {
    match format {
        Format::Ron => to_string_pretty(&ex, ron::ser::PrettyConfig::default())
            .map_err(|err| SerializationError(Box::new(err))),
        #[cfg(feature = "json")]
        Format::Json => json_pretty_string(&ex).map_err(|err| SerializationError(Box::new(err))),
    }
}

#[derive(Debug, Error)]
pub enum WriteMockError {
    #[error("could not serialize the exchange. Underlying issue: {0}")]
    Serialization(#[from] SerializationError),
    #[error("could not write to path '{1}'. Underlying issue: {0}")]
    Write(io::Error, PathBuf),
}

/// Writes `exchange` into `dir` under the file name replay looks up, and returns that path.
pub fn write_mock(
    dir: &Path,
    exchange: Exchange,
    format: Format,
) -> Result<PathBuf, WriteMockError> {
    let path = dir.join(MockFileName::new(exchange.give_id(), format));
    let content = serialize(exchange, format)?;
    std::fs::write(&path, content).map_err(|err| WriteMockError::Write(err, path.clone()))?;
    Ok(path)
}

#[derive(Debug, Error)]
pub struct DeserializationError(Box<dyn Error>);
impl std::fmt::Display for DeserializationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

fn deserialize(data: &[u8], format: Format) -> Result<Exchange, DeserializationError> {
    match format {
        Format::Ron => de::from_bytes(data).map_err(|err| DeserializationError(Box::new(err))),
        #[cfg(feature = "json")]
        Format::Json => from_slice(data).map_err(|err| DeserializationError(Box::new(err))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{TextOrBytes, TimedFrame};
    use http::HeaderMap;
    use std::time::Duration;
    use tempfile::TempDir;

    #[test]
    fn written_mock_loads_back_under_its_id() {
        let exchange = || {
            let mut exchange = Exchange::with_headers(
                "frames-1",
                HeaderMap::new().into(),
                HeaderMap::new().into(),
            );
            exchange.response.body = vec![TimedFrame {
                content: TextOrBytes::Text("chunk".to_owned()),
                tslf: Duration::from_millis(3),
            }];
            exchange
        };
        let formats = [
            Format::Ron,
            #[cfg(feature = "json")]
            Format::Json,
        ];
        for format in formats {
            let dir = TempDir::new().unwrap();

            let path = write_mock(dir.path(), exchange(), format).unwrap();

            assert_eq!(path, dir.path().join(format!("frames-1.{format}")));
            let matcher = FSMatcher::new(dir.path(), format).unwrap();
            let id = Id::parse(b"frames-1").unwrap();
            assert_eq!(matcher.matches(id), Some(&exchange()), "{format}");
        }
    }

    #[test]
    fn writing_a_mock_into_a_missing_dir_names_the_path() {
        let dir = TempDir::new().unwrap();
        let missing = dir.path().join("missing");
        let exchange =
            Exchange::with_headers("lost", HeaderMap::new().into(), HeaderMap::new().into());

        let err = write_mock(&missing, exchange, Format::Ron).unwrap_err();

        assert!(
            matches!(&err, WriteMockError::Write(_, p) if *p == missing.join("lost.ron")),
            "{err}"
        );
    }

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
