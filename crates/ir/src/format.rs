use ron::{de, ser::to_string_pretty};
#[cfg(feature = "json")]
use serde_json::{from_slice, to_string_pretty as json_pretty_string};
use std::{error::Error, fmt::Display};
use thiserror::Error;

use crate::Exchange;

/// File format of recorded exchanges.
#[derive(Debug, Default, Clone, Copy)]
pub enum Format {
    #[default]
    Ron,
    #[cfg(feature = "json")]
    Json,
}

impl Display for Format {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Format::Ron => "ron".fmt(f),
            #[cfg(feature = "json")]
            Format::Json => "json".fmt(f),
        }
    }
}

#[derive(Debug, Error)]
pub struct SerializationError(Box<dyn Error + Send + Sync>);
impl std::fmt::Display for SerializationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

pub fn serialize(ex: Exchange, format: Format) -> Result<String, SerializationError> {
    match format {
        Format::Ron => to_string_pretty(&ex, ron::ser::PrettyConfig::default())
            .map_err(|err| SerializationError(Box::new(err))),
        #[cfg(feature = "json")]
        Format::Json => json_pretty_string(&ex).map_err(|err| SerializationError(Box::new(err))),
    }
}

#[derive(Debug, Error)]
pub struct DeserializationError(Box<dyn Error + Send + Sync>);
impl std::fmt::Display for DeserializationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

pub fn deserialize(data: &[u8], format: Format) -> Result<Exchange, DeserializationError> {
    match format {
        Format::Ron => de::from_bytes(data).map_err(|err| DeserializationError(Box::new(err))),
        #[cfg(feature = "json")]
        Format::Json => from_slice(data).map_err(|err| DeserializationError(Box::new(err))),
    }
}
