use http::StatusCode;
use std::sync::Arc;
use thiserror::Error;
use tokio::time::sleep;
use tracing::instrument;

use axum::{
    extract::{Request, State},
    response::IntoResponse,
};
use eyre::eyre;

use crate::{
    cli::CommonArgs,
    ir::{
        BodyStreamWithDelayIR, ERMRequest, ERMResponseParts, ERMResponseWithDelay, Id, RequestError,
    },
    serve::serve,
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

#[instrument(skip_all)]
async fn replay_request(
    State(app_state): State<ReplayingState>,
    req: Request,
) -> Result<ERMResponseWithDelay, ReplayError> {
    let erm_req = ERMRequest::from_request(req).await?;
    let id = erm_req.id.clone();
    let storage = app_state.storage;
    let (rep, delay) = match storage.matches(id.clone()) {
        None => Err(ReplayError::NoMatchingRequestId(id))?,
        Some(val) => (&val.response, &val.request.delay),
    };
    sleep(*delay).await;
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

#[instrument(skip_all)]
pub async fn replay(common: CommonArgs) {
    let storage = Arc::new(
        FSMatcher::new(&common.mock_dir, common.format.into())
            .map_err(|err| eyre!("Could not initialize the replaying matcher: {err}"))
            .expect("replay storage init error"),
    );

    let state = ReplayingState { storage };
    serve(common.port, state.clone(), replay_request).await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Format, ir::ERM_HEADER_NAME};
    use axum::body::{Body, to_bytes};
    use tempfile::TempDir;

    #[tokio::test]
    async fn invalid_id_gets_400_naming_the_rule() {
        let dir = TempDir::new().unwrap();
        let state = ReplayingState {
            storage: Arc::new(FSMatcher::new(dir.path(), Format::Ron).unwrap()),
        };
        let req = Request::builder()
            .uri("/")
            .header(ERM_HEADER_NAME, "Foo")
            .body(Body::empty())
            .unwrap();

        let response = replay_request(State(state), req).await.into_response();

        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body = String::from_utf8_lossy(&body);
        assert!(body.contains("1 to 200 characters"), "{body}");
        assert!(body.contains("lowercase ASCII letters"), "{body}");
    }
}
