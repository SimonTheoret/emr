use eyre::{Context, Report, Result};
use std::ops::Deref;
use std::{cmp::Ordering, str::FromStr};

use http::Uri;
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as DeError};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UriIR(pub Uri);

impl FromStr for UriIR {
    type Err = Report;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let uri =
            Uri::from_str(s).wrap_err_with(|| format!("could not parse `{}` into UriIR", s))?;
        Ok(UriIR(uri))
    }
}

impl UriIR {
    pub fn parse(s: &str) -> Result<Self> {
        Self::from_str(s)
    }
}

impl Deref for UriIR {
    type Target = Uri;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Serialize for UriIR {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        self.0.to_string().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for UriIR {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let uri = String::deserialize(deserializer)?;
        uri.parse::<Uri>().map(UriIR).map_err(D::Error::custom)
    }
}

impl PartialOrd for UriIR {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for UriIR {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.to_string().cmp(&other.0.to_string())
    }
}

impl From<UriIR> for Uri {
    fn from(value: UriIR) -> Self {
        value.0
    }
}

impl From<Uri> for UriIR {
    fn from(value: Uri) -> Self {
        Self(value)
    }
}
