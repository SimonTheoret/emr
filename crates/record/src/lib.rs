//! Forward requests and persist each response when its body is dropped.

mod body_stream;
mod storage;

pub use body_stream::{BodyEnd, BodyStreamWithAcc, StreamingResponseError};
use storage::{FSRecorder, Recorder};
pub use storage::{
    HeaderNamePattern, QueryRule, RedactionError, Redactions, StorageRecorderError, WriterPanicked,
};

use bytes::Bytes;
use futures::Stream;
use ir::{
    ERMRequest, ERMResponseParts, Exchange, FinalResponse, Format, TimedFrame, UriIR, UrlIR,
    sanitize_headers,
};
use reqwest::{Client, ClientBuilder, redirect::Policy};
use std::{path::PathBuf, sync::Arc, time::Instant};
use thiserror::Error;
use tokio::{
    select,
    sync::oneshot::{self, error::RecvError},
    task::spawn_blocking,
};
use tracing::{Span, error, warn};

const LOG_TARGET: &str = "erm::record";

#[derive(Debug, Error)]
pub enum RecordingStopped {
    #[error("record client init error: {0}")]
    ClientInit(reqwest::Error),
    #[error("could not initialize the recording storage: {0}")]
    StorageInit(StorageRecorderError),
    #[error(transparent)]
    WriteFailed(StorageRecorderError),
    #[error("the writer thread stopped without reporting an error")]
    WriterVanished(#[source] RecvError),
    #[error(transparent)]
    WriterPanicked(#[from] WriterPanicked),
}

#[derive(Debug)]
pub struct RecordConfig {
    pub mock_dir: PathBuf,
    pub format: Format,
    pub destination: UrlIR,
    pub max_redirects: usize,
    pub redactions: Redactions,
}

/// Supervise the writer during `callback`, then flush all outstanding exchanges.
/// All state clones and response streams must be dropped for the flush to finish.
pub async fn run<F: Future<Output = ()>>(
    config: RecordConfig,
    callback: impl FnOnce(RecordingState) -> F,
) -> Result<(), RecordingStopped> {
    let max_redirects = config.max_redirects;
    let client = ClientBuilder::new()
        .use_rustls_tls()
        .user_agent("erm")
        .redirect(Policy::custom(move |attempt| {
            if attempt.previous().len() > max_redirects {
                attempt.stop()
            } else {
                attempt.follow()
            }
        }))
        .referer(false)
        .build()
        .map_err(RecordingStopped::ClientInit)?;
    let (stopped_tx, mut stopped) = oneshot::channel();
    let (storage, writer) = FSRecorder::new(
        &config.mock_dir,
        config.format,
        config.redactions,
        stopped_tx,
    )
    .map_err(RecordingStopped::StorageInit)?;
    // The callback can drop its last state before returning. Keep the writer alive until then.
    let storage = Arc::new(storage);
    let state = RecordingState {
        client,
        destination: config.destination,
        storage: storage.clone(),
    };
    select! {
        () = callback(state) => {}
        report = &mut stopped => {
            return Err(match report {
                Ok(failure) => RecordingStopped::WriteFailed(failure),
                Err(closed) => RecordingStopped::WriterVanished(closed),
            });
        }
    }

    drop(storage);

    // Connections can outlive `callback` while they drop their response bodies, whose
    // recorders keep the writer running until the last exchange is queued.
    let span = Span::current();
    spawn_blocking(move || span.in_scope(|| writer.wait()))
        .await
        .expect("the writer wait task panicked")?;
    match stopped.try_recv() {
        Ok(failure) => Err(RecordingStopped::WriteFailed(failure)),
        Err(_) => Ok(()),
    }
}

#[derive(Clone)]
pub struct RecordingState {
    client: Client,
    destination: UrlIR,
    storage: Arc<FSRecorder>,
}

/// Prefix an incoming origin-form path with the destination's base path.
fn upstream_url(destination: &UrlIR, uri: &UriIR) -> UrlIR {
    let mut upstream: UrlIR = destination.clone();
    let mut path: String = destination.path().trim_end_matches('/').to_owned();
    path.push_str(uri.path());
    upstream.set_path(&path);
    upstream.set_query(uri.query());
    upstream
}

async fn forward_request(
    req: &ERMRequest,
    client: &Client,
    destination: &UrlIR,
) -> Result<reqwest::Response, reqwest::Error> {
    let destination = upstream_url(destination, &req.uri);
    let mut headers: http::HeaderMap = req.headers.clone().into();
    sanitize_headers(&mut headers);
    client
        .request(req.method.clone().into(), destination.0)
        .headers(headers)
        .version(req.version.into())
        .body(req.body.clone())
        .send()
        .await
}

impl RecordingState {
    pub async fn handle(
        &self,
        erm_req: ERMRequest,
    ) -> Result<
        (
            ERMResponseParts,
            BodyStreamWithAcc<
                impl Stream<Item = Result<Bytes, reqwest::Error>> + Send + 'static + use<>,
            >,
        ),
        reqwest::Error,
    > {
        let storage = self.storage.clone();
        let id = erm_req.id.clone();
        let start = Instant::now();
        let rep = forward_request(&erm_req, &self.client, &self.destination).await?;
        let delay = start.elapsed();
        let parts = ERMResponseParts {
            url: rep.url().clone().into(),
            version: rep.version().into(),
            headers: rep.headers().clone().into(),
            status: rep.status().into(),
        };
        let captured_parts = parts.clone();
        let span = Span::current();
        let save_exchange = move |body: Vec<TimedFrame>, end: BodyEnd| {
            let _entered = span.enter();
            if end.is_abrupt() {
                warn!(target: LOG_TARGET,
                    "response body of exchange {id} ended abruptly ({end:?}); saving the {} frames received",
                    body.len()
                );
            }
            let response = FinalResponse {
                parts: captured_parts,
                body,
            };
            let exchange = Exchange::new((erm_req, delay).into(), response, id);
            if let Err(error) = storage.save(exchange) {
                error!(target: LOG_TARGET, "Error with exchange when saving: {error}");
            }
        };
        let body = BodyStreamWithAcc::new(rep.bytes_stream(), save_exchange);
        Ok((parts, body))
    }
}
