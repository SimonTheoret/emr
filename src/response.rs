use axum::response::IntoResponse;
use bytes::Bytes;
use eyre::Result;
use futures::Stream;
use http::HeaderMap;
use reqwest::{Error as ReqError, ResponseBuilderExt};

use crate::ir::{HeadersIR, StatusCodeIR, UrlIR, VersionIR};
use crate::{
    body_stream::BodyStreamWithAcc, proxy::sanitize_headers, replay::BodyStreamWithDelayIR,
};

pub struct ERMResponseWithAcc<S> {
    pub body: BodyStreamWithAcc<S>,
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
        incomplete_response
            .body(axum::body::Body::from_stream(self.body))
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
