use http::StatusCode;
use std::{
    sync::{Arc, Weak},
    time::Instant,
};
use thiserror::Error;
use tokio_util::{sync::CancellationToken, task::TaskTracker};
use tracing::{Instrument, error, instrument};

use axum::{
    extract::{Request, State},
    response::IntoResponse,
};
use eyre::{Result, eyre};

use reqwest::{Client, ClientBuilder};
use tokio::sync::oneshot::channel;

use crate::{
    cli::{CommonArgs, RecordArgs},
    ir::{
        self, BodyStreamWithAcc, ERMRequest, ERMResponseParts, ERMResponseWithAcc, Exchange,
        FinalResponse, HeadersIR, RequestError, UrlIR, VersionIR,
    },
    proxy::{sanitize_headers, upstream_url},
    serve::serve,
    storage::{FSRecorder, Recorder},
};

#[derive(Debug, Error)]
enum RecordError {
    #[error("error during forwarding: {}", 0)]
    Forwarding(#[from] reqwest::Error),
    #[error("{}", 0)]
    BadRequest(#[from] RequestError),
}

impl IntoResponse for RecordError {
    fn into_response(self) -> axum::response::Response {
        match self {
            Self::Forwarding(f) => (StatusCode::BAD_GATEWAY, f.to_string()).into_response(),
            Self::BadRequest(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        }
    }
}

#[instrument(skip_all)]
pub async fn record(common: CommonArgs, args: RecordArgs) {
    let client = ClientBuilder::new()
        .use_rustls_tls()
        .user_agent("erm")
        .build()
        .expect("record client init error");
    let redaction = args.redaction.into_redactions().expect("invalid redaction");
    let storage = Arc::new(
        FSRecorder::new(&common.mock_dir, common.format.into(), redaction)
            .map_err(|err| eyre!("Could not initialize the recording storage: {err}"))
            .expect("record storage init error"),
    );
    let save_tasks = TaskTracker::new();
    let state = RecordingState {
        client,
        destination: args.destination,
        storage: Arc::downgrade(&storage),
        cancel: CancellationToken::new(),
        save_tasks: save_tasks.clone(),
    };
    serve(common.port, state, record_request).await;

    save_tasks.close();
    save_tasks.wait().await;
    Arc::into_inner(storage)
        .expect("recorder still shared after serving and saving requests")
        .close();
}

#[derive(Clone)]
struct RecordingState {
    client: Client,
    destination: UrlIR,
    // Axum can retain router clones after graceful serving returns.
    storage: Weak<FSRecorder>,
    cancel: CancellationToken,
    save_tasks: TaskTracker,
}

async fn forward_request(
    req: &ERMRequest,
    client: Client,
    destination: &UrlIR,
) -> Result<reqwest::Response, RecordError> {
    let destination = upstream_url(destination, &req.uri);
    let mut headers: http::HeaderMap = req.headers.clone().into();
    sanitize_headers(&mut headers);
    Ok(client
        .request(req.method.into(), destination.0)
        .headers(headers)
        .version(req.version.into())
        .body(req.body.clone())
        .send()
        .await?)
}

#[instrument(skip_all)]
async fn record_request(
    State(app_state): State<RecordingState>,
    req: Request,
) -> Result<
    ERMResponseWithAcc<
        impl futures::Stream<Item = Result<bytes::Bytes, reqwest::Error>> + Send + 'static,
    >,
    RecordError,
> {
    let erm_req = ERMRequest::from_request(req).await?;
    let id = erm_req.id.clone();
    let start = Instant::now();
    let rep = forward_request(&erm_req, app_state.client.clone(), &app_state.destination).await?;
    let delay = Instant::now() - start;
    let (tx, rx) = channel::<FinalResponse>();
    let save_exchange = async move {
        let cancel = app_state.cancel.clone();
        let req = erm_req;
        let rep_r = rx.await;
        match rep_r {
            Ok(rep) => {
                let ex = Exchange::new((req, delay).into(), rep, id);
                let storage = app_state
                    .storage
                    .upgrade()
                    .expect("recorder dropped while a save task was active");
                if let Err(e) = storage.save(ex) {
                    error!("Error with exchange when saving: {e}");
                    cancel.cancel();
                    panic!("{:?}", e);
                }
            }
            Err(e) => {
                error!("Error with exchange: {e}");
                cancel.cancel();
                panic!("{:?}", e);
            }
        }
    };
    app_state.save_tasks.spawn(save_exchange.in_current_span());

    let url: UrlIR = rep.url().clone().into();
    let version: VersionIR = rep.version().into();
    let headers: HeadersIR = rep.headers().clone().into();
    let status: ir::StatusCodeIR = rep.status().into();

    let parts_final = ERMResponseParts {
        url: url.clone(),
        version,
        headers: headers.clone(),
        status,
    };
    let partial_final = FinalResponse {
        parts: parts_final,
        body: vec![],
    };
    let s = BodyStreamWithAcc {
        stream: Box::pin(rep.bytes_stream()),
        acc: partial_final,
        chan: tx,
        last_frame: None,
    };
    Ok(ERMResponseWithAcc {
        body: s,
        url,
        version,
        headers,
        status,
    })
}
