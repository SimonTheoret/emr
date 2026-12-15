use axum::response::IntoResponse;
use bytes::Bytes;
use eyre::Result;
use futures::{Stream, stream};
use http::HeaderMap;
use reqwest::{Error as ReqError, ResponseBuilderExt};

use super::{HeadersIR, StatusCodeIR, UrlIR, VersionIR};
use crate::{
    ir::{BodyStreamWithDelayIR, body_stream::BodyStreamWithAcc},
    proxy::sanitize_headers,
};

pub struct ERMResponseWithAcc<S> {
    pub body: Option<BodyStreamWithAcc<S>>,
    pub url: UrlIR,
    pub version: VersionIR,
    pub headers: HeadersIR,
    pub status: StatusCodeIR,
}

impl<S> IntoResponse for ERMResponseWithAcc<S>
where
    S: Stream<Item = Result<Bytes, ReqError>> + Send + 'static,
{
    fn into_response(self) -> axum::response::Response {
        let mut incomplete_response = axum::response::Response::builder()
            .status(self.status)
            .version(self.version.into())
            .url(self.url.0);
        let response_headers = incomplete_response
            .headers_mut()
            .expect("Error when fetching the headers from ERMResponse");
        let mut current_headers: HeaderMap = self.headers.into();
        sanitize_headers(&mut current_headers);
        *response_headers = current_headers;
        let body = match self.body {
            Some(stream) => axum::body::Body::from_stream(stream),
            None => axum::body::Body::from_stream(stream::empty::<Result<Bytes, ReqError>>()),
        };
        incomplete_response
            .body(body)
            .expect("Error when building a response")
    }
}

pub struct ERMResponseWithDelay {
    pub body: BodyStreamWithDelayIR,
    pub url: UrlIR,
    pub version: VersionIR,
    pub headers: HeadersIR,
    pub status: StatusCodeIR,
}

impl IntoResponse for ERMResponseWithDelay {
    fn into_response(self) -> axum::response::Response {
        let mut incomplete_response = axum::response::Response::builder()
            .status(self.status)
            .version(self.version.into())
            .url(self.url.0);
        let response_headers = incomplete_response
            .headers_mut()
            .expect("Error when fetching the headers from ERMResponse");
        let mut current_headers: HeaderMap = self.headers.into();
        sanitize_headers(&mut current_headers);
        *response_headers = current_headers;
        incomplete_response
            .body(self.body.stream())
            .expect("Error when building a response")
    }
}
