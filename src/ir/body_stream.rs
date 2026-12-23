use std::{
    convert::Infallible,
    fmt::Display,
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

/// How far a proxied body was read before it was dropped.
/// `Unread` is normal: servers skip the body of HEAD, 1xx, 204 and 304 responses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BodyEnd {
    Unread,
    /// Dropped before its end, e.g. because the client went away.
    Partial,
    /// The upstream body failed.
    Failed,
    Complete,
}

impl BodyEnd {
    pub fn is_abrupt(self) -> bool {
        matches!(self, Self::Partial | Self::Failed)
    }
}

type OnEndFn = Box<dyn FnOnce(Vec<TimedFrame>, BodyEnd) + Send>;

/// Forwards an upstream body and records its frames.
/// Hands the frames to `on_end` once dropped, whether or not the body was polled to its end.
pub struct BodyStreamWithAcc<S> {
    stream: Pin<Box<S>>,
    frames: Vec<TimedFrame>,
    last_frame: Option<Instant>,
    end: BodyEnd,
    on_end_fn: Option<OnEndFn>,
}

impl<S> BodyStreamWithAcc<S> {
    pub fn new(
        stream: S,
        on_end_fn: impl FnOnce(Vec<TimedFrame>, BodyEnd) + Send + 'static,
    ) -> Self {
        Self {
            stream: Box::pin(stream),
            frames: Vec::new(),
            last_frame: None,
            end: BodyEnd::Unread,
            on_end_fn: Some(Box::new(on_end_fn)),
        }
    }
}

impl<S> Drop for BodyStreamWithAcc<S> {
    fn drop(&mut self) {
        if let Some(on_end) = self.on_end_fn.take() {
            on_end(take(&mut self.frames), self.end);
        }
    }
}

#[derive(Debug, Error)]
pub enum StreamingResponseError {
    #[error("error when streaming the response: {0}")]
    StreamError(String),
}

impl<S, E> Stream for BodyStreamWithAcc<S>
where
    S: Stream<Item = Result<Bytes, E>>,
    E: Display,
{
    type Item = Result<Bytes, StreamingResponseError>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        let poll = this.stream.as_mut().poll_next(cx);
        this.end = match (&poll, this.end) {
            (_, BodyEnd::Failed) | (Poll::Ready(Some(Err(_))), _) => BodyEnd::Failed,
            (Poll::Ready(None), _) => BodyEnd::Complete,
            _ => BodyEnd::Partial,
        };
        match poll {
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

#[cfg(test)]
mod tests {
    use super::*;
    use futures::{FutureExt, stream::BoxStream};
    use std::{io, sync::mpsc};

    type Item = Result<Bytes, io::Error>;
    type Upstream = BoxStream<'static, Item>;
    /// Name, upstream body, polls before the drop, expected frames, expected end.
    type Case = (
        &'static str,
        Upstream,
        usize,
        &'static [&'static str],
        BodyEnd,
    );

    fn frame(text: &'static str) -> Item {
        Ok(Bytes::from_static(text.as_bytes()))
    }

    fn upstream(items: Vec<Item>) -> Upstream {
        stream::iter(items).boxed()
    }

    /// Polls the body `polls` times, drops it, and returns what `on_end` received.
    fn drop_after(upstream: Upstream, polls: usize) -> (Vec<Vec<u8>>, BodyEnd) {
        let (tx, rx) = mpsc::channel();
        let mut body =
            BodyStreamWithAcc::new(upstream, move |frames, end| tx.send((frames, end)).unwrap());
        for _ in 0..polls {
            body.next().now_or_never();
        }
        drop(body);
        let (frames, end) = rx.try_recv().expect("on_end runs on drop");
        let contents = frames.iter().map(|f| f.content.as_ref().to_vec()).collect();
        (contents, end)
    }

    #[test]
    fn dropping_the_body_reports_how_far_it_was_read() {
        let ab = || upstream(vec![frame("a"), frame("b")]);
        let a_fail = || upstream(vec![frame("a"), Err(io::Error::other("upstream died"))]);
        let pending = || stream::pending().boxed();
        let cases: [Case; 7] = [
            ("never polled", ab(), 0, &[], BodyEnd::Unread),
            ("waiting on upstream", pending(), 1, &[], BodyEnd::Partial),
            ("empty", upstream(vec![]), 1, &[], BodyEnd::Complete),
            ("read to the end", ab(), 3, &["a", "b"], BodyEnd::Complete),
            ("dropped midway", ab(), 1, &["a"], BodyEnd::Partial),
            ("failed", a_fail(), 2, &["a"], BodyEnd::Failed),
            ("failed then polled", a_fail(), 3, &["a"], BodyEnd::Failed),
        ];
        for (name, upstream, polls, frames, end) in cases {
            let expected: Vec<Vec<u8>> = frames.iter().map(|f| f.as_bytes().to_vec()).collect();
            assert_eq!(drop_after(upstream, polls), (expected, end), "{name}");
        }
    }

    #[test]
    fn only_partial_and_failed_bodies_are_abrupt() {
        let cases = [
            (BodyEnd::Unread, false),
            (BodyEnd::Partial, true),
            (BodyEnd::Failed, true),
            (BodyEnd::Complete, false),
        ];
        for (end, abrupt) in cases {
            assert_eq!(end.is_abrupt(), abrupt, "{end:?}");
        }
    }
}
