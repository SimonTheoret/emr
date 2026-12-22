use std::{
    convert::Infallible,
    mem::take,
    option::Option,
    pin::Pin,
    task::{Context, Poll},
    time::Instant,
};

use bytes::Bytes;
use futures::{Stream, StreamExt, stream};
use thiserror::Error;
use tokio::time::sleep;

use super::{TextOrBytes, TimedFrame};

type OnEnd = Box<dyn FnOnce(Vec<TimedFrame>) + Send>;

/// Forwards an upstream body and records its frames.
/// Hands the frames to `on_end` once dropped, whether or not the body was polled to its end.
pub struct BodyStreamWithAcc<S> {
    stream: Pin<Box<S>>,
    frames: Vec<TimedFrame>,
    last_frame: Option<Instant>,
    on_end: Option<OnEnd>,
}

impl<S> BodyStreamWithAcc<S> {
    pub fn new(stream: S, on_end: impl FnOnce(Vec<TimedFrame>) + Send + 'static) -> Self {
        Self {
            stream: Box::pin(stream),
            frames: Vec::new(),
            last_frame: None,
            on_end: Some(Box::new(on_end)),
        }
    }
}

impl<S> Drop for BodyStreamWithAcc<S> {
    fn drop(&mut self) {
        if let Some(on_end) = self.on_end.take() {
            on_end(take(&mut self.frames));
        }
    }
}

#[derive(Debug, Error)]
pub enum StreamingResponseError {
    #[error("error when streaming the response: {0}")]
    StreamError(String),
}

impl<S: Stream<Item = Result<Bytes, reqwest::Error>>> Stream for BodyStreamWithAcc<S> {
    type Item = Result<Bytes, StreamingResponseError>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        match this.stream.as_mut().poll_next(cx) {
            Poll::Ready(Some(frame)) => match frame {
                Err(e) => Poll::Ready(Some(Err(StreamingResponseError::StreamError(
                    e.to_string(),
                )))),
                Ok(b) => {
                    let now = Instant::now();
                    let tf = TimedFrame {
                        content: TextOrBytes::from(b.clone()),
                        tslf: now - this.last_frame.unwrap_or(now),
                    };
                    this.frames.push(tf);
                    this.last_frame = Some(now);
                    Poll::Ready(Some(Ok(b)))
                }
            },
            Poll::Ready(None) => Poll::Ready(None),
            Poll::Pending => Poll::Pending,
        }
    }
}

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
