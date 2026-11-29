use ron::{de, ser::to_string_pretty};
use std::{
    io,
    path::{Path, PathBuf},
    time,
};

use crate::Format;
use crate::ir::{Exchange, Id};
use std::error::Error;
use thiserror::Error;
mod fs_matcher;
mod fs_recorder;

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
    fn new<P: AsRef<Path>>(dir: P, format: Format) -> Result<Self, StorageRecorderError>;
    fn save(&mut self, exchange: Exchange) -> Result<(), StorageRecorderError>;
}

#[derive(Debug, Error)]
pub enum StorageMatcherError {
    #[error("could not walk directory '{1}. Underlying issue: {0}")]
    RecursiveDirWalkingError(io::Error, PathBuf),
    #[error("error reading '{1}. Underlying issue: {0}")]
    ReadFileError(io::Error, PathBuf),
    #[error("could not deserialize the exchange at {1}. Underlying issue: {0}")]
    ExchangeSerializationError(DeserializationError, PathBuf),
}

pub trait Matcher: Sized {
    fn new<P: AsRef<Path>>(dir: P, format: Format) -> Result<Self, StorageMatcherError>;
    fn matches<'a>(&'a self, id: Id) -> Option<&'a Exchange>;
}

#[derive(Debug, Error)]
struct SerializationError(Box<dyn Error>);
impl std::fmt::Display for SerializationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

fn serialize(ex: Exchange, format: Format) -> Result<String, SerializationError> {
    match format {
        Format::Ron => to_string_pretty(&ex, ron::ser::PrettyConfig::default())
            .map_err(|err| SerializationError(Box::new(err))),
    }
}

#[derive(Debug, Error)]
struct DeserializationError(Box<dyn Error>);
impl std::fmt::Display for DeserializationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

fn deserialize(data: &[u8], format: Format) -> Result<Exchange, DeserializationError> {
    match format {
        Format::Ron => de::from_bytes(data).map_err(|err| DeserializationError(Box::new(err))),
    }
}

fn exchange_file_name(id: Id, ts: time::SystemTime, format: Format) -> String {
    format!("{:?}-{:?}.{}", id, ts, format)
}
