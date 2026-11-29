use bytes::Bytes;
use uuid::Uuid;

use super::{ERMRequestParts, HeadersIR};

#[derive(Debug, serde::Serialize, serde::Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct FinalRequest {
    pub parts: ERMRequestParts,
    pub body: Vec<Bytes>,
}

impl FinalRequest {
    pub fn headers(&self) -> &HeadersIR {
        &self.parts.headers
    }

    pub fn id(&self) -> &Uuid {
        &self.parts.id
    }
}
