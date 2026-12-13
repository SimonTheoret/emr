use std::time::Duration;

use super::{ERMRequest, TextOrBytes};

use super::ERMRequestParts;

#[derive(Debug, serde::Serialize, serde::Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct FinalRequest {
    pub parts: ERMRequestParts,
    pub body: TextOrBytes,
    pub delay: Duration,
}

impl From<(ERMRequest, Duration)> for FinalRequest {
    fn from(value: (ERMRequest, Duration)) -> Self {
        let (value, dur) = value;
        let parts = ERMRequestParts {
            method: value.method,
            version: value.version,
            headers: value.headers,
            uri: value.uri,
        };
        Self {
            parts,
            body: TextOrBytes::from(value.body),
            delay: dur,
        }
    }
}
