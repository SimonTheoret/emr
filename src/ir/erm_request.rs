use thiserror::Error;

use bytes::Bytes;
use eyre::Result;
use http::request::Parts;

use axum::body::to_bytes;

use crate::ir::{Id, RequestError::BodyTooBig};

use super::{HeadersIR, MethodIR, TextOrBytes, UriIR, VersionIR};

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

#[derive(Debug, Error)]
pub enum RequestError {
    #[error("Error when converting the request body to bytes. Body too big: {}", 0)]
    BodyTooBig(#[from] axum::Error),
    #[error("'x-erm-id' header is missing")]
    ErrorMissingHeader,
}

impl ERMRequest {
    pub async fn from_request(req: axum::extract::Request) -> Result<Self, RequestError> {
        let (parts, body_req) = req.into_parts();

        let Parts {
            method,
            version,
            mut headers,
            uri,
            ..
        } = parts;
        let body = to_bytes(body_req, usize::MAX).await.map_err(BodyTooBig)?;
        let id = headers
            .remove(ERM_HEADER_NAME)
            .map(Bytes::from_owner)
            .ok_or_else(|| RequestError::ErrorMissingHeader)?;
        Ok(Self {
            body,
            method: method.into(),
            version: version.into(),
            headers: headers.into(),
            uri: uri.into(),
            id: Id(TextOrBytes::from(id)),
        })
    }
}
