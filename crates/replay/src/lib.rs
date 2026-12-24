use std::{
    convert::Infallible,
    ffi::OsString,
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
    #[error("could not deserialize the exchange at {1}. Underlying issue: {0}")]
    ExchangeSerialization(DeserializationError, PathBuf),
    #[error(
        "file at {:?} does not have the expected filename: {:?}",
        path,
        expected_filename
    )]
    ExchangeSerializationFilename {
        path: PathBuf,
        expected_filename: OsString,
    },
    #[error("error reading '{1}. Underlying issue: {0}")]
    ReadFile(io::Error, PathBuf),
    #[error("could not walk directory '{1}. Underlying issue: {0}")]
    RecursiveDirWalking(io::Error, PathBuf),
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

#[cfg(test)]
mod tests {
    use super::*;
    use http::HeaderMap;
    use ir::{MethodIR, VersionIR, serialize};
    use std::time::Duration;
    use tempfile::TempDir;
    use tokio::time::Instant;

    #[tokio::test(start_paused = true)]
    async fn replays_the_response_delay_and_each_frame_interval() {
        let dir = TempDir::new().unwrap();
        let mut exchange =
            Exchange::with_headers("timed", HeaderMap::new().into(), HeaderMap::new().into());
        let delay = Duration::from_millis(31);
        let frames = [("first", 17), ("second", 0), ("last", 53)];
        exchange.request.delay = delay;
        exchange.response.body = frames
            .iter()
            .map(|&(text, ms)| TimedFrame {
                content: text.to_owned().into(),
                tslf: Duration::from_millis(ms),
            })
            .collect();
        let req = ERMRequest {
            id: exchange.give_id().clone(),
            method: MethodIR::Get,
            uri: "/path".parse().unwrap(),
            version: VersionIR::Http11,
            headers: HeaderMap::new().into(),
            body: Bytes::new(),
        };
        std::fs::write(
            dir.path().join("timed.ron"),
            serialize(exchange, Format::Ron).unwrap(),
        )
        .unwrap();
        let state = ReplayingState::new(dir.path(), Format::Ron).unwrap();
        let start = Instant::now();
        let (_, mut body) = state.handle(req).await.unwrap();
        assert_eq!(start.elapsed(), delay);
        for (text, ms) in frames {
            let start = Instant::now();
            assert_eq!(body.next().await.unwrap().unwrap(), text);
            assert_eq!(start.elapsed(), Duration::from_millis(ms));
        }
        assert_eq!(body.next().await, None);
    }
}
