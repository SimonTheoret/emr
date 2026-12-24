use std::{
    convert::Infallible,
    ffi::OsString,
    fmt::{self, Display},
    io,
    path::{Path, PathBuf},
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
};

use bytes::Bytes;
use futures::{
    Stream, StreamExt,
    stream::{self, BoxStream},
};
use ir::{DeserializationError, ERMRequest, ERMResponseParts, Exchange, Format, Id, TimedFrame};
use thiserror::Error;
use tokio::time::sleep;

mod fs_matcher;
use fs_matcher::FSMatcher;

#[derive(Debug, Error)]
pub enum StorageMatcherError {
    #[error("could not walk directory '{1}'. Underlying issue: {0}")]
    RecursiveDirWalking(io::Error, PathBuf),
    #[error("could not load replay fixtures:{0}")]
    InvalidFixtures(FixtureErrors),
}

#[derive(Debug)]
pub struct FixtureErrors(Vec<FixtureError>);

impl Display for FixtureErrors {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for issue in &self.0 {
            write!(f, "\n  {issue}")?;
        }
        Ok(())
    }
}

#[derive(Debug, Error)]
enum FixtureError {
    #[error("could not deserialize the exchange at {1}. Underlying issue: {0}")]
    ExchangeSerialization(DeserializationError, PathBuf),
    #[error("file at {path} does not have the expected filename: {expected_filename:?}")]
    ExchangeSerializationFilename {
        path: PathBuf,
        expected_filename: OsString,
    },
    #[error("error reading '{1}'. Underlying issue: {0}")]
    ReadFile(io::Error, PathBuf),
}

trait Matcher: Sized {
    fn matches(&self, id: Id) -> Option<&Exchange>;
}

#[derive(Debug, Error)]
pub enum ReplayError {
    #[error("no matching id found for id '{:?}'", 0)]
    NoMatchingRequestId(Id),
}

/// A snapshot of the exchanges available for replay.
#[derive(Clone)]
pub struct ReplayingState {
    storage: Arc<FSMatcher>,
}

impl ReplayingState {
    pub fn new(mock_dir: impl AsRef<Path>, format: Format) -> Result<Self, StorageMatcherError> {
        Ok(Self {
            storage: Arc::new(FSMatcher::new(mock_dir, format)?),
        })
    }

    pub async fn handle(
        &self,
        req: ERMRequest,
    ) -> Result<(ERMResponseParts, BodyStreamWithDelayIR), ReplayError> {
        let exchange = self
            .storage
            .matches(req.id.clone())
            .ok_or(ReplayError::NoMatchingRequestId(req.id))?;
        sleep(exchange.request.delay).await;
        let response = exchange.response.clone();
        Ok((response.parts, BodyStreamWithDelayIR::new(response.body)))
    }
}

/// A response body with each frame delayed by its recorded interval.
pub struct BodyStreamWithDelayIR(BoxStream<'static, Result<Bytes, Infallible>>);

impl BodyStreamWithDelayIR {
    fn new(frames: Vec<TimedFrame>) -> Self {
        Self(
            stream::iter(frames)
                .then(|frame| async move {
                    if !frame.tslf.is_zero() {
                        sleep(frame.tslf).await;
                    }
                    Ok(frame.content.into())
                })
                .boxed(),
        )
    }
}

impl Stream for BodyStreamWithDelayIR {
    type Item = Result<Bytes, Infallible>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0.as_mut().poll_next(cx)
    }
}
