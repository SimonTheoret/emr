use http::StatusCode;
use std::{sync::Arc, time::Instant};
use thiserror::Error;
use tokio_util::sync::CancellationToken;
use tracing::{Instrument, error, instrument};

use axum::{
    extract::{Request, State},
    response::IntoResponse,
};
use eyre::{Result, eyre};

use reqwest::{Client, ClientBuilder};
use tokio::{sync::oneshot::channel, task::spawn};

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
    let state = RecordingState {
        client,
        destination: args.destination,
        storage,
        cancel: CancellationToken::new(),
    };
    serve(common.port, state.clone(), record_request).await;

    if let Some(store) = Arc::into_inner(state.storage) {
        store.close()
    }
}

#[derive(Clone)]
struct RecordingState {
    client: Client,
    destination: UrlIR,
    storage: Arc<FSRecorder>,
    cancel: CancellationToken,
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
    let storage = app_state.storage.clone();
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Format, storage::Redactions};
    use axum::{
        Router,
        body::{Body, to_bytes},
    };
    use std::{
        sync::atomic::{AtomicUsize, Ordering},
        time::Duration,
    };
    use tempfile::TempDir;
    use tokio::{net::TcpListener, time::timeout};

    async fn counting_upstream(hits: Arc<AtomicUsize>) -> UrlIR {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let app = Router::new().fallback(move || {
            hits.fetch_add(1, Ordering::SeqCst);
            async { "upstream" }
        });
        spawn(async move { axum::serve(listener, app).await.unwrap() });
        url.parse().unwrap()
    }

    async fn send(state: &RecordingState, id: &str) -> (StatusCode, String) {
        let req = Request::builder()
            .uri("/")
            .header(ir::ERM_HEADER_NAME, id)
            .body(Body::empty())
            .unwrap();
        let response = record_request(State(state.clone()), req)
            .await
            .into_response();
        let status = response.status();
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        (status, String::from_utf8_lossy(&body).into_owned())
    }

    async fn sole_owner(mut storage: Arc<FSRecorder>) -> FSRecorder {
        loop {
            match Arc::try_unwrap(storage) {
                Ok(owned) => return owned,
                Err(shared) => storage = shared,
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    #[tokio::test]
    async fn invalid_id_gets_400_and_is_neither_forwarded_nor_recorded() {
        let hits = Arc::new(AtomicUsize::new(0));
        let dir = TempDir::new().unwrap();
        let storage = Arc::new(
            FSRecorder::new(
                dir.path(),
                Format::Ron,
                Redactions::new(vec![], vec![], vec![]).unwrap(),
            )
            .unwrap(),
        );
        let state = RecordingState {
            client: Client::new(),
            destination: counting_upstream(hits.clone()).await,
            storage: storage.clone(),
            cancel: CancellationToken::new(),
        };

        let (status, body) = send(&state, "a/b").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(body.contains("1 to 200 characters"), "{body}");
        assert_eq!(send(&state, "after").await.0, StatusCode::OK);

        drop(state);
        timeout(Duration::from_secs(5), sole_owner(storage))
            .await
            .unwrap()
            .close();
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        let files: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(files, ["after.ron"]);
    }
}
