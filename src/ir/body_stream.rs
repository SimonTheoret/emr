use std::{
    error::Error,
    fmt::Display,
    option::Option,
    pin::Pin,
    task::{Context, Poll},
    time::Instant,
};

use axum::body::BodyDataStream;
use bytes::Bytes;
use futures::Stream;
use std::mem::swap;
use thiserror::Error;
use tokio::sync::oneshot::{Sender, channel, error::RecvError};

use crate::ir::{FinalResponse, TimedFrame};

#[derive(Debug)]
pub struct BodyStream(pub BodyDataStream);

pub struct BodyStreamWithAcc<S> {
    pub stream: Pin<Box<S>>,
    acc: FinalResponse,
    chan: Sender<FinalResponse>,
    last_frame: Option<Instant>,
}

#[derive(Debug, Error)]
pub enum StreamingResponseError {
    #[error("channel unexpectedly closed during streaming")]
    ChannelClosedError,
    #[error("error when streaming the response: {0}")]
    StreamError(String),
}

// impl<S: Stream<Item = Bytes>> Stream for BodyStreamWithAcc<S> {
//     type Item = Result<Bytes, StreamingResponseError>;

//     fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
//         let this = self.get_mut();
//         match this.stream.as_mut().poll_next(cx) {
//             Poll::Ready(Some(frame)) => {
//                 let now = Instant::now();
//                 let tf = TimedFrame {
//                     content: frame.clone(),
//                     tslf: now - this.last_frame.unwrap_or(now),
//                 };
//                 this.acc.body.push(tf);
//                 this.last_frame = Some(now);
//                 Poll::Ready(Some(Ok(frame)))
//             }
//             Poll::Ready(None) => {
//                 // This is a bit of a hack...
//                 let (mut new, _) = channel();
//                 swap(&mut new, &mut this.chan);
//                 let res = new.send(this.acc.clone());
//                 match res {
//                     Ok(_) => Poll::Ready(None),
//                     Err(_) => Poll::Ready(Some(Err(StreamingResponseError::ChannelClosedError))),
//                 }
//             }
//             Poll::Pending => Poll::Pending,
//         }
//     }
// }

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
                        content: b.clone(),
                        tslf: now - this.last_frame.unwrap_or(now),
                    };
                    this.acc.body.push(tf);
                    this.last_frame = Some(now);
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
