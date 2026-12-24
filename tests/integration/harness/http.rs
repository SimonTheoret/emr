use http::StatusCode;
use reqwest::{Client, redirect::Policy};

use super::{erm::Port, wait::TIMEOUT};

pub const LOOPBACK: &str = "127.0.0.1";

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
