use http::StatusCode;
use std::{sync::Arc, time::Instant};
use thiserror::Error;
use tracing::{Instrument, error, instrument};

use axum::{
    extract::{Request, State},
    response::IntoResponse,
};

use reqwest::{Client, ClientBuilder, redirect::Policy};
use tokio::{
    select,
    sync::oneshot::{self, channel, error::RecvError},
    task::spawn,
};

use crate::{
    cli::{CommonArgs, RecordArgs},
    ir::{
        self, BodyStreamWithAcc, ERMRequest, ERMResponseParts, ERMResponseWithAcc, Exchange,
        FinalResponse, HeadersIR, RequestError, UrlIR, VersionIR,
    },
    proxy::{sanitize_headers, upstream_url},
    serve::serve,
    storage::{FSRecorder, Recorder, StorageRecorderError},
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

#[derive(Debug, Error)]
pub enum RecordingStopped {
    #[error("could not initialize the recording storage: {0}")]
    StorageInit(StorageRecorderError),
    #[error(transparent)]
    WriteFailed(StorageRecorderError),
    #[error("the writer thread stopped without reporting an error")]
    WriterVanished(#[source] RecvError),
}

#[instrument(skip_all)]
pub async fn record(common: CommonArgs, args: RecordArgs) -> Result<(), RecordingStopped> {
    let max_redirects = args.max_redirects;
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
        .expect("record client init error");
    let redaction = args.redaction.into_redactions().expect("invalid redaction");
    let (stopped_tx, stopped) = oneshot::channel();
    let storage = Arc::new(
        FSRecorder::new(
            &common.mock_dir,
            common.format.into(),
            redaction,
            stopped_tx,
        )
        .map_err(RecordingStopped::StorageInit)?,
    );
    let state = RecordingState {
        client,
        destination: args.destination,
        storage,
    };
    select! {
        () = serve(common.port, state.clone(), record_request) => {}
        report = stopped => {
            return Err(match report {
                Ok(failure) => RecordingStopped::WriteFailed(failure),
                Err(closed) => RecordingStopped::WriterVanished(closed),
            });
        }
    }

    if let Some(store) = Arc::into_inner(state.storage) {
        store.close()
    }
    Ok(())
}

#[derive(Clone)]
struct RecordingState {
    client: Client,
    destination: UrlIR,
    storage: Arc<FSRecorder>,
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
        .request(req.method.clone().into(), destination.0)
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
    let storage = app_state.storage.clone();
    let erm_req = ERMRequest::from_request(req).await?;
    let id = erm_req.id.clone();
    let start = Instant::now();
    let rep = forward_request(&erm_req, app_state.client.clone(), &app_state.destination).await?;
    let delay = Instant::now() - start;
    let (tx, rx) = channel::<FinalResponse>();
    let save_exchange = async move {
        let req = erm_req;
        let rep_r = rx.await;
        match rep_r {
            Ok(rep) => {
                let ex = Exchange::new((req, delay).into(), rep, id);
                if let Err(e) = storage.save(ex) {
                    error!("Error with exchange when saving: {e}");
                }
            }
            Err(e) => {
                error!("Error with exchange: {e}");
                panic!("{:?}", e);
            }
        }
    };
    spawn(save_exchange.in_current_span());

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
