use axum::{
    Router,
    body::Body,
    extract::{Request, State},
    response::{IntoResponse, Response},
    routing::{any, get},
    serve::{Listener, ListenerExt},
};
use http::{HeaderMap, StatusCode};
use reqwest::ResponseBuilderExt;
use std::net::SocketAddr;
use tokio::{net::TcpStream, signal};
use tower_http::trace::{DefaultOnResponse, TraceLayer};
use tracing::{Level, Span, field::Empty, field::debug, info, info_span, warn};
use uuid::Uuid;

use ir::{ERM_HEADER_NAME, ERMRequest, ERMResponseParts, Id, InvalidId, sanitize_headers};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum RequestError {
    #[error("error when converting the request body to bytes. Body too big: {}", 0)]
    BodyTooBig(#[from] axum::Error),
    #[error("'x-erm-id' header is missing")]
    ErrorMissingHeader,
    #[error(transparent)]
    InvalidId(#[from] InvalidId),
}

pub async fn convert_request(req: Request) -> Result<ERMRequest, RequestError> {
    let (parts, body_req) = req.into_parts();

    let http::request::Parts {
        method,
        version,
        mut headers,
        uri,
        ..
    } = parts;
    let id = headers
        .remove(ERM_HEADER_NAME)
        .ok_or(RequestError::ErrorMissingHeader)?;
    let id = Id::parse(id.as_bytes())?;
    let body = axum::body::to_bytes(body_req, usize::MAX).await?;
    Ok(ERMRequest {
        body,
        method: method.into(),
        version: version.into(),
        headers: headers.into(),
        uri: uri.into(),
        id,
    })
}

pub struct ERMResponse<S> {
    pub parts: ERMResponseParts,
    pub body: S,
}

impl<S> IntoResponse for ERMResponse<S>
where
    S: futures::TryStream<Ok = bytes::Bytes> + Send + 'static,
    S::Error: Into<axum::BoxError>,
{
    fn into_response(self) -> Response {
        let mut response = Response::builder()
            .status(self.parts.status)
            .version(self.parts.version.into())
            .url(self.parts.url.0);
        let mut headers: HeaderMap = self.parts.headers.into();
        sanitize_headers(&mut headers);
        *response.headers_mut().expect("invalid response metadata") = headers;
        response
            .body(Body::from_stream(self.body))
            .expect("Error when building a response")
    }
}

/// Root span for every HTTP exchange. It covers the handler, the streamed
/// response body and the tasks/threads that inherit it. `id` is the
/// client-supplied `x-erm-id` and can repeat across requests; `request_id` is a
/// fresh UUIDv7 per incoming request, so filtering on it follows exactly one
/// exchange end to end.
fn request_span(req: &Request) -> Span {
    let id = req
        .headers()
        .get(ERM_HEADER_NAME)
        .map(|value| String::from_utf8_lossy(value.as_bytes()));

    let span = info_span!(
        "request",
        "trace-id" = %Uuid::now_v7(),
        "x-erm-id" = id.as_deref(),
        method = Empty,
        uri = Empty,
        version = Empty,
        headers = Empty,
    );
    if tracing::enabled!(Level::DEBUG) {
        span.record("method", debug(req.method()));
        span.record("uri", debug(req.uri()));
        span.record("version", debug(req.version()));
        span.record("headers", debug(req.headers()));
    }
    span
}

async fn shutdown_signal() {
    let ctrl_c = async {
        signal::ctrl_c()
            .await
            .expect("failed to install Ctrl+C handler");
    };

    #[cfg(unix)]
    let terminate = async {
        signal::unix::signal(signal::unix::SignalKind::terminate())
            .expect("failed to install signal handler")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {
            info!("Shutting down ERM now")
        },
        _ = terminate => {
            info!("Shutting down ERM now")
        },
    }
}

#[inline]
async fn health() -> StatusCode {
    info!("Health is OK");
    StatusCode::OK
}

/// Listens on every interface. Accepted sockets disable Nagle's algorithm: it would hold a
/// replayed body's small frames back until the client acknowledges earlier ones.
async fn bind_listener(port: u16) -> impl Listener<Io = TcpStream, Addr = SocketAddr> {
    tokio::net::TcpListener::bind(format!("0.0.0.0:{}", port))
        .await
        .expect("record listener init error")
        .tap_io(|tcp| {
            if let Err(err) = tcp.set_nodelay(true) {
                warn!("Could not disable Nagle's algorithm on a connection: {err}");
            }
        })
}

pub fn router<S, F, R>(
    state: S,
    handler: impl Fn(S, Request) -> F + Copy + Send + Sync + 'static,
) -> Router
where
    S: Clone + Sync + Send + 'static,
    F: Future<Output = R> + Send + 'static,
    R: IntoResponse,
{
    let adapt = move |State(state): State<S>, req: Request| handler(state, req);
    Router::new()
        .route("/", any(adapt))
        .route("/__health", get(health))
        .route("/{*wildcard}", any(adapt))
        .with_state(state)
}

pub async fn serve<S, F, R>(
    port: u16,
    state: S,
    handler: impl Fn(S, Request) -> F + Copy + Send + Sync + 'static,
) where
    S: Clone + Sync + Send + 'static,
    F: Future<Output = R> + Send + 'static,
    R: IntoResponse,
{
    let app = router(state, handler).layer(
        TraceLayer::new_for_http()
            .make_span_with(request_span)
            .on_response(DefaultOnResponse::new().level(Level::INFO)),
    );

    axum::serve(bind_listener(port).await, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .expect("serving init error");
}

#[cfg(test)]
pub async fn serve_on_loopback(app: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn accepted_connections_disable_nagles_algorithm() {
        let mut listener = bind_listener(0).await;
        let port = listener.local_addr().unwrap().port();
        let _client = TcpStream::connect(("127.0.0.1", port)).await.unwrap();

        let (accepted, _) = listener.accept().await;

        assert!(accepted.nodelay().unwrap());
    }
}
