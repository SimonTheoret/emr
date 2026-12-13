use axum::{
    Router,
    extract::Request,
    handler::Handler,
    routing::{any, get},
};
use http::StatusCode;
use tokio::signal;
use tower_http::trace::{DefaultOnResponse, TraceLayer};
use tracing::{Level, Span, field::Empty, field::debug, info, info_span};
use uuid::Uuid;

use crate::ir::ERM_HEADER_NAME;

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

pub async fn serve<T: 'static, A: Clone + Sync + Send + 'static, F: Handler<T, A> + Copy>(
    port: u16,
    state: A,
    handler: F,
) {
    let app = Router::new()
        .route("/", any(handler))
        .route("/__health", get(health))
        .route("/{*wildcard}", any(handler))
        .layer(
            TraceLayer::new_for_http()
                .make_span_with(request_span)
                .on_response(DefaultOnResponse::new().level(Level::INFO)),
        )
        .with_state(state.clone());

    let listener = tokio::net::TcpListener::bind(format!("0.0.0.0:{}", port))
        .await
        .expect("record listener init error");

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .expect("serving init error");
}
