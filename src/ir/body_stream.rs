use std::{
    convert::Infallible,
    mem::swap,
    pin::Pin,
    task::{Context, Poll},
    time::Instant,
};

use bytes::Bytes;
use futures::{Stream, StreamExt, stream};
use thiserror::Error;
use tokio::{
    sync::oneshot::{Sender, channel},
    time::sleep,
};

use super::{FinalResponse, TextOrBytes, TimedFrame};

pub struct BodyStreamWithAcc<S> {
    pub stream: Pin<Box<S>>,
    pub acc: FinalResponse,
    pub chan: Sender<FinalResponse>,
    /// Response header time until the first body frame arrives.
    pub previous_frame_at: Instant,
}

#[derive(Debug, Error)]
pub enum StreamingResponseError {
    #[error("channel unexpectedly closed during streaming")]
    ChannelClosedError,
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
                        tslf: now - this.previous_frame_at,
                    };
                    this.acc.body.push(tf);
                    this.previous_frame_at = now;
                    Poll::Ready(Some(Ok(b)))
                }
            },
            Poll::Ready(None) => {
                // This is a bit of a hack...
                let (mut new, _) = channel();
                swap(&mut new, &mut this.chan);
                let res = new.send(this.acc.clone());
                match res {
                    Ok(_) => Poll::Ready(None),
                    Err(_) => Poll::Ready(Some(Err(StreamingResponseError::ChannelClosedError))),
                }
            }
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
