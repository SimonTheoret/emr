use bytes::Bytes;
use std::time::Duration;

use crate::ir::ERMRequest;

use super::{ERMRequestParts, HeadersIR};

#[derive(Debug, serde::Serialize, serde::Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct FinalRequest {
    pub parts: ERMRequestParts,
    pub body: Bytes,
    pub delay: Duration,
}

impl FinalRequest {
    pub fn headers(&self) -> &HeadersIR {
        &self.parts.headers
    }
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
            body: value.body,
            delay: dur,
        }
    }
}
