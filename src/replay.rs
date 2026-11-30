use std::sync::Arc;
use tracing::instrument;

use axum::{Router, extract::Request, extract::State, routing::any};
use eyre::{Result, eyre};

use super::Config;

use crate::{cli::Args, ir::ERMResponse, storage::FSMatcher};

#[derive(Clone)]
struct ReplayingState {
    config: Config,
    storage: Arc<FSMatcher>,
}

#[instrument(skip(app_state, req))]
async fn handle_request(State(app_state): State<ReplayingState>, req: Request) -> ERMResponse {
    todo!()
}

async fn replay(args: Args, config: Config) -> Result<()> {
    let storage = Arc::new(
        FSMatcher::new(&config.mock_dir, args.format.into())
            .map_err(|err| eyre!("Could not initialize the replaying matcher: {err}"))?,
    );
    let state = ReplayingState { config, storage };

    let app = Router::new()
        .route("/", any(handle_request))
        .route("/{*wildcard}", any(handle_request))
        .with_state(state);

    let listener = tokio::net::TcpListener::bind(format!("0.0.0.0:{}", args.port)).await?;
    axum::serve(listener, app).await?;
    Ok(())
}
