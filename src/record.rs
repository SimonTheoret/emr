use http::StatusCode;
use std::{sync::Arc, time::Instant};
use thiserror::Error;
use tracing::{error, instrument};

use axum::{
    Router,
    extract::{Request, State},
    response::IntoResponse,
    routing::any,
};
use eyre::{Result, eyre};

use reqwest::{Client, ClientBuilder};
use tokio::{sync::oneshot::channel, task::spawn};

use crate::{
    Config,
    cli::Args,
    ir::{
        self, BodyStreamWithAcc, ERMRequest, ERMResponseParts, ERMResponseWithAcc, Exchange,
        FinalResponse, HeadersIR, RequestError, UrlIR, VersionIR,
    },
    proxy::{sanitize_headers, upstream_url},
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

pub async fn record(args: Args, config: Config) {
    let client = ClientBuilder::new()
        .use_rustls_tls()
        .user_agent("erm")
        .build()
        .expect("record client init error");
    let storage = Arc::new(
        FSRecorder::new(&config.mock_dir, args.format.into())
            .map_err(|err| eyre!("Could not initialize the recording storage: {err}"))
            .expect("record storage init error"),
    );
    let state = RecordingState {
        client,
        config,
        storage,
    };

    let app = Router::new()
        .route("/", any(record_request))
        .route("/{*wildcard}", any(record_request))
        .with_state(state.clone());

    let listener = tokio::net::TcpListener::bind(format!("0.0.0.0:{}", args.port))
        .await
        .expect("record listener init error");
    axum::serve(listener, app)
        .await
        .expect("record serving init error");
}

#[derive(Clone)]
struct RecordingState {
    client: Client,
    config: Config,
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
        .request(req.method.into(), destination.0)
        .headers(headers)
        .version(req.version.into())
        .body(req.body.clone())
        .send()
        .await?)
}

#[instrument(skip(app_state, req))]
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
    let rep = forward_request(
        &erm_req,
        app_state.client.clone(),
        &app_state.config.destination,
    )
    .await?;
    let delay = Instant::now() - start;
    let (tx, rx) = channel::<FinalResponse>();
    spawn(async move {
        let req = erm_req;
        let rep_r = rx.await;
        match rep_r {
            Ok(rep) => {
                let ex = Exchange::new((req, delay).into(), rep, id.clone());
                if let Err(e) = storage.save(ex) {
                    error!("Error with exchange when saving {:#?}: {}", id.clone(), e);
                    panic!("{:?}", e);
                }
            }
            Err(e) => {
                error!("Error with exchange {:#?}: {}", id.clone(), e);
                panic!("{:?}", e);
            }
        }
    });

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
