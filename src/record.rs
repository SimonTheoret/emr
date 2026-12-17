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
        FinalResponse, HeadersIR, MethodIR, RequestError, UrlIR, VersionIR,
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

/// RFC 9110 §6.4.1: responses to HEAD, and 1xx, 204 and 304 responses, have no content.
fn response_has_content(method: MethodIR, status: StatusCode) -> bool {
    method != MethodIR::Head
        && !status.is_informational()
        && !matches!(status, StatusCode::NO_CONTENT | StatusCode::NOT_MODIFIED)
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
    let method = erm_req.method.clone();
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
    let body = if response_has_content(method, rep.status()) {
        Some(BodyStreamWithAcc {
            stream: Box::pin(rep.bytes_stream()),
            acc: partial_final,
            chan: tx,
            last_frame: None,
        })
    } else {
        let _ = tx.send(partial_final);
        None
    };
    Ok(ERMResponseWithAcc {
        body,
        url,
        version,
        headers,
        status,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Format,
        ir::Id,
        storage::{FSMatcher, Matcher, Redactions},
    };
    use axum::{Router, extract::Path, routing::any};
    use http::Method;
    use std::time::Duration;
    use tempfile::TempDir;
    use tokio::{net::TcpListener, time::sleep};

    async fn serve_on_loopback(app: Router) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        spawn(async move { axum::serve(listener, app).await.unwrap() });
        format!("http://{addr}/")
    }

    fn erm_id(id: &str) -> Id {
        Id::parse(id.as_bytes()).unwrap()
    }

    #[tokio::test]
    async fn records_responses_without_content() {
        let upstream = serve_on_loopback(Router::new().route(
            "/{status}",
            any(|Path(status): Path<u16>| async move {
                (StatusCode::from_u16(status).unwrap(), "hello")
            }),
        ))
        .await;
        let dir = TempDir::new().unwrap();
        let redactions = Redactions::new(vec![], vec![], vec![]).unwrap();
        let state = RecordingState {
            client: Client::new(),
            destination: upstream.parse().unwrap(),
            storage: Arc::new(
                FSRecorder::new(dir.path(), Format::Ron, redactions, oneshot::channel().0).unwrap(),
            ),
        };
        let erm = serve_on_loopback(
            Router::new()
                .route("/{*path}", any(record_request))
                .with_state(state),
        )
        .await;

        let cases = [
            ("get-200", Method::GET, 200, "hello"),
            ("head-200", Method::HEAD, 200, ""),
            ("get-204", Method::GET, 204, ""),
            ("get-304", Method::GET, 304, ""),
        ];
        let client = Client::new();
        for (id, method, status, _) in &cases {
            let response = client
                .request(method.clone(), format!("{erm}{status}"))
                .header("x-erm-id", *id)
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), *status);
            assert!(
                response
                    .headers()
                    .get(http::header::CONTENT_LENGTH)
                    .is_none_or(|length| length != "0"),
                "{id} claims a zero-length representation"
            );
        }

        let mut matcher = FSMatcher::new(dir.path(), Format::Ron).unwrap();
        for _ in 0..40 {
            if cases
                .iter()
                .all(|(id, ..)| matcher.matches(erm_id(id)).is_some())
            {
                break;
            }
            sleep(Duration::from_millis(50)).await;
            matcher = FSMatcher::new(dir.path(), Format::Ron).unwrap();
        }
        for (id, _, status, body) in cases {
            let exchange = matcher
                .matches(erm_id(id))
                .unwrap_or_else(|| panic!("{id} was not recorded"));
            assert_eq!(StatusCode::from(exchange.response.parts.status), status);
            let recorded_body: Vec<u8> = exchange
                .response
                .body
                .iter()
                .flat_map(|frame| frame.content.as_ref().to_vec())
                .collect();
            assert_eq!(recorded_body, body.as_bytes());
        }
    }
}
