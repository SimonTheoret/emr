use std::sync::Arc;
use tracing::{debug, info, instrument};
use uuid::Uuid;

use axum::{Router, extract::Request, extract::State, routing::any};
use eyre::{Result, eyre};

use reqwest::{Client, ClientBuilder};
use tokio::{sync::mpsc::unbounded_channel, task::spawn};

use crate::{
    Config,
    cli::Args,
    ir::{ERMRequest, ERMRequestParts, ERMResponse, TimedFrame},
    storage::FSRecorder,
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
        .route("/", any(handle_request))
        .route("/{*wildcard}", any(handle_request))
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

#[instrument(skip(app_state, req))]
async fn handle_request(State(app_state): State<RecordingState>, req: Request) -> ERMResponse {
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
