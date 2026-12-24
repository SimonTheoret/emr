use http::StatusCode;
use ir::{ERMResponseParts, Id, TimedFrame};
use std::sync::Arc;
use thiserror::Error;
use tokio::time::sleep;
use tracing::instrument;

use axum::{extract::Request, response::IntoResponse};
use eyre::eyre;

use crate::{
    cli::CommonArgs,
    fs_matcher::{FSMatcher, Matcher},
    response::ERMResponseWithDelay,
    serve::{RequestError, convert_request, serve},
};

use futures::{StreamExt, stream};
use std::convert::Infallible;

pub struct BodyStreamWithDelayIR(axum::body::Body);

impl BodyStreamWithDelayIR {
    pub fn new(frames: Vec<TimedFrame>) -> Self {
        Self(axum::body::Body::from_stream(stream::iter(frames).then(
            |frame| async move {
                if !frame.tslf.is_zero() {
                    sleep(frame.tslf).await;
                }
                Ok::<_, Infallible>(frame.content)
            },
        )))
    }
    pub fn stream(self) -> axum::body::Body {
        self.0
    }
}

#[derive(Clone)]
struct ReplayingState {
    storage: Arc<FSMatcher>,
}

#[derive(Debug, Error)]
pub enum ReplayError {
    #[error("no matching id found for id '{:?}'", 0)]
    NoMatchingRequestId(Id),
    #[error("{0}")]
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
    app_state: ReplayingState,
    req: Request,
) -> Result<ERMResponseWithDelay, ReplayError> {
    let erm_req = convert_request(req).await?;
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
