use bytes::Bytes;
use http::{HeaderMap, Method, StatusCode};
use ir::{ERM_HEADER_NAME, Id};
use reqwest::{Client, redirect::Policy};

use super::{erm::Port, wait::TIMEOUT};

pub const LOOPBACK: &str = "127.0.0.1";

/// An HTTP request for ERM, sent with `id` as its `x-erm-id`.
#[derive(Debug, Clone)]
pub struct Request {
    pub method: Method,
    pub path: String,
    pub id: Id,
}

/// An HTTP response; `headers` keeps repeated values in received order.
#[derive(Debug, Clone)]
pub struct Response {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Bytes,
}

/// A request sent to ERM, and its response.
#[derive(Debug, Clone)]
pub struct Exchange {
    pub request: Request,
    pub response: Response,
}

impl Request {
    /// Sends the request to the ERM listening on `port`.
    pub async fn send(&self, port: Port) -> Response {
        let response = build_client()
            .request(self.method.clone(), build_url(port, &self.path))
            .header(ERM_HEADER_NAME, self.id.as_str())
            .send()
            .await
            .unwrap_or_else(|error| panic!("sending {self:?} to ERM failed: {error}"));
        let status = response.status();
        let headers = response.headers().clone();
        let body = response
            .bytes()
            .await
            .unwrap_or_else(|error| panic!("reading the answer to {self:?} failed: {error}"));
        Response {
            status,
            headers,
            body,
        }
    }
}

/// Whether the ERM on `port` answers its health check.
pub async fn is_healthy(port: Port) -> bool {
    let answer = build_client()
        .get(build_url(port, "/__health"))
        .send()
        .await;
    answer.is_ok_and(|response| response.status() == StatusCode::OK)
}

/// A client that connects directly, even when the environment sets an HTTP proxy.
fn build_client() -> Client {
    Client::builder()
        .no_proxy()
        .redirect(Policy::none())
        .timeout(TIMEOUT)
        .build()
        .expect("build the test HTTP client")
}

fn build_url(port: Port, path: &str) -> String {
    format!("http://{LOOPBACK}:{port}{path}")
}
