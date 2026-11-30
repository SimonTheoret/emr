use futures::{StreamExt, TryStreamExt};
use std::{sync::Arc, time::Instant};
use tracing::{debug, error, info, instrument};
use uuid::Uuid;

use axum::{
    Router,
    body::BodyDataStream,
    extract::{Request, State},
    routing::any,
};
use eyre::{Result, eyre};

use reqwest::{Client, ClientBuilder};
use tokio::{sync::mpsc::unbounded_channel, sync::oneshot::channel, task::spawn};

use crate::{
    Config,
    cli::Args,
    ir::{
        self, BodyStreamWithAcc, ERMRequest, ERMResponse, ERMResponseParts, Exchange,
        FinalResponse, HeadersIR, UrlIR, VersionIR,
    },
    proxy::{sanitize_headers, upstream_url},
    storage::{FSRecorder, Recorder},
};

pub async fn record(args: Args, config: Config) -> Result<()> {
    let client = ClientBuilder::new()
        .use_rustls_tls()
        .user_agent("erm")
        .build()
        .expect("could not build the Reqwest client");
    let storage = Arc::new(
        FSRecorder::new(&config.mock_dir, args.format.into())
            .map_err(|err| eyre!("Could not initialize the recording storage: {err}"))?,
    );
    let state = RecordingState {
        client,
        config,
        storage,
    };

    let app = Router::new()
        .route("/", any(record_request))
        .route("/{*wildcard}", any(record_request))
        .with_state(state);

    let listener = tokio::net::TcpListener::bind(format!("0.0.0.0:{}", args.port)).await?;
    match axum::serve(listener, app).await {
        Ok(_) => {
            state.storage.close();
        }
        Err(e) => {
            state.storage.close();
            Err(e)?
        }
    }
    Ok(())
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
) -> Result<reqwest::Response> {
    let destination = upstream_url(destination, &req.uri);
    let mut headers: http::HeaderMap = req.headers.clone().into();
    sanitize_headers(&mut headers);
    client
        .request(req.method.into(), destination.0)
        .headers(headers)
        .version(req.version.into())
        .body(req.body.clone())
        .send()
        .await
        .map_err(|err| eyre!("Could not send the request. Underlying issue: {err}"))
}

#[instrument(skip(app_state, req))]
async fn record_request(
    State(app_state): State<RecordingState>,
    req: Request,
) -> Result<ERMResponse> {
    let storage = app_state.storage.clone();
    let (res_sender, res_recv) = channel::<ERMResponse>();
    let erm_req = ERMRequest::from_request(req).await?;
    let id = erm_req.id;
    let start = Instant::now();
    let rep = forward_request(
        &erm_req,
        app_state.client.clone(),
        &app_state.config.destination,
    )
    .await?;
    let delay = Instant::now() - start;
    let (tx, rx) = channel::<FinalResponse>();
    let bg_t = spawn(async move {
        let req = erm_req;
        let rep_r = rx.await;
        match rep_r {
            Ok(rep) => {
                let ex = Exchange::new((req, delay).into(), rep, id.clone());
                if let Err(e) = storage.save(ex) {
                    error!("Error with exchange when saving {:#?}: {}", id.clone(), e);
                }
            }
            Err(e) => {
                error!("Error with exchange {:#?}: {}", id.clone(), e);
            }
        }
    });
    let mut last_frame_time: Option<Instant> = None;
    let parts_final = ERMResponseParts {
        url: rep.url().clone().into(),
        version: rep.version().into(),
        headers: rep.headers().clone().into(),
        status: rep.status().into(),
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

    // let s = rep.bytes_stream().map_ok(|b| {
    //     let now = Instant::now();
    //         TimedFrame {
    //             content: bytes.clone(),
    //             tslf: now - last_frame_time.unwrap_or(now),
    //         }
    //     last_frame_time = Some(now);
    //     Ok(bytes)
    // });

    // let (request, request_capture) = record_request(req, id);

    // // Wait for upstream response headers, while streaming the upload.
    // let response = forward(&app_state.client, request).await?;

    // let (response, response_capture) = record_response(response, id);

    // spawn(async move {
    //     // These futures resolve only when their bodies finish.
    //     match tokio::try_join!(request_capture, response_capture) {
    //         Ok((request, response)) => {
    //             // Build an Exchange and enqueue it through FSRecorder.
    //         }
    //         Err(error) => {
    //             // Log an incomplete recording.
    //         }
    //     }
    // });

    // Ok(response)

    // let id = Uuid::now_v7();
    // let mock_dir = app_state.config.mock_dir.clone();
    // let storage = app_state.storage.clone();
    // let (req_sender, req_recv) = unbounded_channel::<TimedFrame>();
    // let (res_sender, res_recv) = unbounded_channel::<TimedFrame>();

    // spawn(serialize_request(
    //     ERMRequestParts::clone_from_request(&req, id),
    //     req_recv,
    //     mock_dir.clone(),
    // // ));
    // let raw_req = ERMRequest::from_request(req, req_sender)
    //     .await
    //     .expect("Error when extracting the request");
    // let res = send_request(raw_req, app_state, id, res_sender)
    //     .await
    //     .expect("Error when sending the request");
    // spawn(serialize_response(res.clone_parts(), res_recv, mock_dir));
    // let mut guard = storage.lock().unwrap();
    // let files = guard
    //     .mocks()
    //     .expect("Error when reading the files from the storage");
    // debug!(mock_count = files.len(), "refreshed mock storage");
    // res
}
