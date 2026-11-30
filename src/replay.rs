use http::StatusCode;
use std::sync::Arc;
use thiserror::Error;
use tracing::instrument;

use axum::{
    Router,
    extract::{Request, State},
    response::IntoResponse,
    routing::any,
};
use eyre::eyre;

use super::Config;

use crate::{
    cli::Args,
    ir::{
        BodyStreamWithDelayIR, ERMRequest, ERMResponseParts, ERMResponseWithDelay, Id, RequestError,
    },
    storage::{FSMatcher, Matcher},
};

#[derive(Clone)]
struct ReplayingState {
    storage: Arc<FSMatcher>,
}

#[derive(Debug, Error)]
pub enum ReplayError {
    #[error("no matching id found for id '{:?}'", 0)]
    NoMatchingRequestId(Id),
    #[error("{}", 0)]
    RequestConversion(#[from] RequestError),
}

impl IntoResponse for ReplayError {
    fn into_response(self) -> axum::response::Response {
        match self {
            Self::NoMatchingRequestId(_) => {
                (StatusCode::NOT_FOUND, self.to_string()).into_response()
            }
            ReplayError::RequestConversion(_) => {
                (StatusCode::BAD_REQUEST, self.to_string()).into_response()
            }
        }
    }
}

#[instrument(skip(app_state, req))]
async fn handle_request(
    State(app_state): State<ReplayingState>,
    req: Request,
) -> Result<ERMResponseWithDelay, ReplayError> {
    let erm_req = ERMRequest::from_request(req).await?;
    let id = erm_req.id.clone();
    let storage = app_state.storage;
    let rep = match storage.matches(id.clone()) {
        None => Err(ReplayError::NoMatchingRequestId(id))?,
        Some(val) => &val.rep,
    };
    let ERMResponseParts {
        url,
        version,
        headers,
        status,
    } = rep.parts.clone();
    let rep = ERMResponseWithDelay {
        body: BodyStreamWithDelayIR::new(rep.body.clone()),
        url,
        version,
        headers,
        status,
    };
    Ok(rep)
}

pub async fn replay(args: Args, config: Config) {
    let storage = Arc::new(
        FSMatcher::new(&config.mock_dir, args.format.into())
            .map_err(|err| eyre!("Could not initialize the replaying matcher: {err}"))
            .expect("replay storage init error"),
    );

    let state = ReplayingState { storage };

    let app = Router::new()
        .route("/", any(handle_request))
        .route("/{*wildcard}", any(handle_request))
        .with_state(state);

    let listener = tokio::net::TcpListener::bind(format!("0.0.0.0:{}", args.port))
        .await
        .expect("replay listener init error");
    axum::serve(listener, app)
        .await
        .expect("replay serving init error");
}
