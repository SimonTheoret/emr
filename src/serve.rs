use axum::{
    Router,
    handler::Handler,
    routing::{any, get},
};
use http::StatusCode;
use tokio::signal;
use tower_http::trace::TraceLayer;
use tracing::info;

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
        .layer(TraceLayer::new_for_http())
        .with_state(state.clone());

    let listener = tokio::net::TcpListener::bind(format!("0.0.0.0:{}", port))
        .await
        .expect("record listener init error");

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .expect("replay serving init error");
}
