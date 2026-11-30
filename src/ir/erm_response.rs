use std::{error::Error, fmt::Display};

use axum::response::IntoResponse;
use bytes::Bytes;
use eyre::Result;
use futures::{Stream, TryStream};
use http::HeaderMap;
use uuid::Uuid;

use super::{BodyStream, ERMResponseParts, HeadersIR, StatusCodeIR, UrlIR, VersionIR};
use crate::{
    ir::{
        TimedFrame,
        body_stream::{BodyStreamWithAcc, StreamingResponseError},
    },
    proxy::sanitize_headers,
};

pub struct ERMResponse<S> {
    pub body: BodyStreamWithAcc<S>,
    pub url: UrlIR,
    pub version: VersionIR,
    pub headers: HeadersIR,
    pub status: StatusCodeIR,
    pub id: Uuid,
}

// impl ERMResponse {
//     pub fn clone_parts(&self) -> ERMResponseParts {
//         ERMResponseParts {
//             url: self.url.clone(),
//             version: self.version,
//             headers: self.headers.clone(),
//             status: self.status,
//             id: self.id,
//         }
//     }
// }

impl<S> IntoResponse for ERMResponse<S>
where
    S: Stream<Item = Result<Bytes, StreamingResponseError>> + Send + 'static,
{
    fn into_response(self) -> axum::response::Response {
        let mut incomplete_response = axum::response::Response::builder()
            .status(self.status)
            .version(self.version.into());
        let response_headers = incomplete_response
            .headers_mut()
            .expect("Error when fetching the headers from ERMResponse");
        let mut current_headers: HeaderMap = self.headers.into();
        sanitize_headers(&mut current_headers);
        *response_headers = current_headers;
        incomplete_response
            .body(axum::body::Body::from_stream(self.body))
            .expect("Error when building a response")
    }
}
