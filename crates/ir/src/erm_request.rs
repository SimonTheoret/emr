use bytes::Bytes;

use super::{HeadersIR, Id, MethodIR, UriIR, VersionIR};

pub const ERM_HEADER_NAME: &str = "x-erm-id";

#[derive(Debug)]
pub struct ERMRequest {
    pub body: Bytes,
    pub method: MethodIR,
    pub version: VersionIR,
    pub headers: HeadersIR,
    pub uri: UriIR,
    pub id: Id,
}
