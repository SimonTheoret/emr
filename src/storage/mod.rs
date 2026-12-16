use ron::{de, ser::to_string_pretty};
use std::{
    ffi::OsString,
    fmt::{self, Display},
    io,
    path::PathBuf,
};
use tracing::{Level, instrument};

#[cfg(feature = "json")]
use serde_json::{from_slice, to_string_pretty as json_pretty_string};

use crate::Format;
use crate::ir::{Exchange, Id};
use std::error::Error;
use thiserror::Error;
mod fs_matcher;
mod fs_recorder;
mod redaction;

pub use fs_matcher::FSMatcher;
pub use fs_recorder::FSRecorder;
pub use redaction::{HeaderNamePattern, QueryRule, RedactionError, Redactions};

#[derive(Debug, Error)]
pub enum StorageRecorderError {
    #[error("could not create directory {1}. Underlying issue: {0}")]
    CreateDirError(io::Error, PathBuf),
    #[error("could not create temporary directory. Underlying issue: {0}")]
    CreateTmpDirError(io::Error),
    #[error("could not serialize the exchange. Underlying issue: {0}")]
    ExchangeSerializationError(#[from] SerializationError),
    #[error("could not write to path '{1}'. Underlying issue: {0}")]
    WriteIssue(io::Error, PathBuf),
    #[error("could not rename from '{1}' to '{2}. Underlying issue: {0}")]
    RenameError(io::Error, PathBuf, PathBuf),
    #[error("could not save the exchange, writer is closed. Send error: {0}")]
    WriterClosed(Box<dyn Error>),
}

pub trait Recorder: Sized {
    fn save(&self, exchange: Exchange) -> Result<(), StorageRecorderError>;
}

#[derive(Debug, Error)]
pub enum StorageMatcherError {
    #[error("could not walk directory '{1}'. Underlying issue: {0}")]
    RecursiveDirWalking(io::Error, PathBuf),
    #[error("could not load replay fixtures:{0}")]
    InvalidFixtures(FixtureErrors),
}

#[derive(Debug)]
pub struct FixtureErrors(Vec<FixtureError>);

impl Display for FixtureErrors {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for issue in &self.0 {
            write!(f, "\n  {issue}")?;
        }
        Ok(())
    }
}

#[derive(Debug, Error)]
enum FixtureError {
    #[error("could not deserialize the exchange at {1}. Underlying issue: {0}")]
    ExchangeSerialization(DeserializationError, PathBuf),
    #[error("file at {path} does not have the expected filename: {expected_filename:?}")]
    ExchangeSerializationFilename {
        path: PathBuf,
        expected_filename: OsString,
    },
    #[error("error reading '{1}. Underlying issue: {0}")]
    ReadFile(io::Error, PathBuf),
}

pub trait Matcher: Sized {
    fn matches(&self, id: Id) -> Option<&Exchange>;
}

#[derive(Debug, Error)]
pub struct SerializationError(Box<dyn Error>);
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

#[instrument(level = Level::INFO)]
fn exchange_file_name(id: Id, format: Format) -> OsString {
    // We do not do any validation for the id. We simply hope the user is giving
    // us a valid filename.
    let id_str = String::from_utf8_lossy(id.slice()).to_ascii_lowercase();
    format!("{}.{}", id_str, format).into()
}
