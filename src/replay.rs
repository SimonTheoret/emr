use axum::{extract::Request, response::IntoResponse};
use eyre::eyre;
use http::StatusCode;
use replay::ReplayingState;
use thiserror::Error;
use tracing::instrument;

use crate::{
    cli::CommonArgs,
    serve::{ERMResponse, RequestError, convert_request, serve},
};

type ERMResponseWithDelay = ERMResponse<replay::BodyStreamWithDelayIR>;

#[derive(Debug, Error)]
enum ReplayError {
    #[error(transparent)]
    Matching(#[from] replay::ReplayError),
    #[error("{0}")]
    RequestConversion(#[from] RequestError),
}

impl IntoResponse for ReplayError {
    fn into_response(self) -> axum::response::Response {
        let status = match self {
            Self::Matching(_) => StatusCode::NOT_FOUND,
            Self::RequestConversion(_) => StatusCode::BAD_REQUEST,
        };
        (status, self.to_string()).into_response()
    }
}

#[instrument(skip_all)]
async fn replay_request(
    app_state: ReplayingState,
    req: Request,
) -> Result<ERMResponseWithDelay, ReplayError> {
    let (parts, body) = app_state.handle(convert_request(req).await?).await?;
    Ok(ERMResponseWithDelay { parts, body })
}

#[instrument(skip_all)]
pub async fn replay(common: CommonArgs) {
    let state = ReplayingState::new(&common.mock_dir, common.format.into())
        .map_err(|err| eyre!("Could not initialize the replaying matcher: {err}"))
        .expect("replay storage init error");
    serve(common.port, state, replay_request).await;
}
