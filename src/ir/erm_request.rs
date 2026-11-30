use std::{error::Error, fmt::Display};

use bytes::Bytes;
use eyre::Result;
use http::request::Parts;

use axum::body::to_bytes;

use crate::ir::Id;

use super::{HeadersIR, MethodIR, UriIR, VersionIR};

const ERM_HEADER_NAME: &str = "x-erm-id";

#[derive(Debug)]
struct ErrorMissingHeader;
impl Error for ErrorMissingHeader {}
impl Display for ErrorMissingHeader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        "'x-erm-id' header is missing".fmt(f)
    }
}

#[derive(Debug)]
pub struct ERMRequest {
    pub body: Bytes,
    pub method: MethodIR,
    pub version: VersionIR,
    pub headers: HeadersIR,
    pub uri: UriIR,
    pub id: Id,
}

impl ERMRequest {
    pub async fn from_request(req: axum::extract::Request) -> Result<Self> {
        let (parts, body_req) = req.into_parts();

        let Parts {
            method,
            version,
            mut headers,
            uri,
            ..
        } = parts;
        let body = to_bytes(body_req, usize::MAX).await?;
        let id = headers
            .remove(ERM_HEADER_NAME)
            .map(|hv| Bytes::from_owner(hv))
            .ok_or_else(|| ErrorMissingHeader)?;
        Ok(Self {
            body,
            method: method.into(),
            version: version.into(),
            headers: headers.into(),
            uri: uri.into(),
            id: Id(id),
        })
    }
}
