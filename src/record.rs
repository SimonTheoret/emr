use http::StatusCode;
use ir::{
    ERMRequest, ERMResponseParts, Exchange, FinalResponse, HeadersIR, TimedFrame, UriIR, UrlIR,
    VersionIR, sanitize_headers,
};
use std::{sync::Arc, time::Instant};
use thiserror::Error;
use tracing::{Span, error, instrument, warn};

use axum::{extract::Request, response::IntoResponse};

use reqwest::{Client, ClientBuilder, redirect::Policy};
use tokio::{
    select,
    sync::oneshot::{self, error::RecvError},
    task::spawn_blocking,
};

use crate::{
    body_stream::{BodyEnd, BodyStreamWithAcc},
    cli::{CommonArgs, RecordArgs},
    response::ERMResponseWithAcc,
    serve::{RequestError, convert_request, serve},
    storage::{FSRecorder, Recorder, StorageRecorderError, WriterPanicked},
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
    #[error(transparent)]
    WriterPanicked(#[from] WriterPanicked),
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
    let (stopped_tx, mut stopped) = oneshot::channel();
    let (storage, writer) = FSRecorder::new(
        &common.mock_dir,
        common.format.into(),
        redaction,
        stopped_tx,
    )
    .map_err(RecordingStopped::StorageInit)?;
    let state = RecordingState {
        client,
        destination: args.destination,
        storage: Arc::new(storage),
    };
    select! {
        () = serve(common.port, state, record_request) => {}
        report = &mut stopped => {
            return Err(match report {
                Ok(failure) => RecordingStopped::WriteFailed(failure),
                Err(closed) => RecordingStopped::WriterVanished(closed),
            });
        }
    }

    // Connections can outlive `serve` while they drop their response bodies, whose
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
struct RecordingState {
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
    app_state: RecordingState,
    req: Request,
) -> Result<
    ERMResponseWithAcc<
        impl futures::Stream<Item = Result<bytes::Bytes, reqwest::Error>> + Send + 'static,
    >,
    RecordError,
> {
    let storage = app_state.storage.clone();
    let erm_req = convert_request(req).await?;
    let id = erm_req.id.clone();
    let start = Instant::now();
    let rep = forward_request(&erm_req, app_state.client.clone(), &app_state.destination).await?;
    let delay = Instant::now() - start;
    let url: UrlIR = rep.url().clone().into();
    let version: VersionIR = rep.version().into();
    let headers: HeadersIR = rep.headers().clone().into();
    let status: ir::StatusCodeIR = rep.status().into();
    let parts = ERMResponseParts {
        url: url.clone(),
        version,
        headers: headers.clone(),
        status,
    };
    let span = Span::current();
    let save_exchange = move |body: Vec<TimedFrame>, end: BodyEnd| {
        let _entered = span.enter();
        if end.is_abrupt() {
            warn!(
                "response body of exchange {id} ended abruptly ({end:?}); saving the {} frames received",
                body.len()
            );
        }
        let response = FinalResponse { parts, body };
        let exchange = Exchange::new((erm_req, delay).into(), response, id);
        if let Err(error) = storage.save(exchange) {
            error!("Error with exchange when saving: {error}");
        }
    };
    let body = BodyStreamWithAcc::new(rep.bytes_stream(), save_exchange);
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
        storage::{FSMatcher, Matcher, Redactions},
    };
    use axum::{
        Router,
        extract::Path,
        routing::{any, get},
    };
    use futures::{StreamExt, stream};
    use http::Method;
    use ir::Id;
    use std::{sync::Mutex, time::Duration};
    use tempfile::TempDir;
    use tokio::{net::TcpListener, spawn, time::sleep};
    use tracing::subscriber::{DefaultGuard, set_default};

    async fn serve_on_loopback(app: Router) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        spawn(async move { axum::serve(listener, app).await.unwrap() });
        format!("http://{addr}/")
    }

    /// Serves `record_request` in front of `upstream`; returns its URL and the mock dir.
    async fn record_in_front_of(upstream: Router) -> (String, TempDir) {
        let upstream = serve_on_loopback(upstream).await;
        let dir = TempDir::new().unwrap();
        let redactions = Redactions::new(vec![], vec![], vec![]).unwrap();
        let state = RecordingState {
            client: Client::new(),
            destination: upstream.parse().unwrap(),
            storage: Arc::new(
                FSRecorder::new(dir.path(), Format::Ron, redactions, oneshot::channel().0)
                    .unwrap()
                    .0,
            ),
        };
        let erm = serve_on_loopback(crate::serve::router(state, record_request)).await;
        (erm, dir)
    }

    /// Waits for the writer thread to save every id, then returns a matcher over the mock dir.
    async fn wait_for_exchanges(dir: &TempDir, ids: &[&str]) -> FSMatcher {
        for _ in 0..40 {
            let matcher = FSMatcher::new(dir.path(), Format::Ron).unwrap();
            if ids.iter().all(|id| matcher.matches(erm_id(id)).is_some()) {
                return matcher;
            }
            sleep(Duration::from_millis(50)).await;
        }
        panic!("{ids:?} were not all recorded");
    }

    /// Text logged by a subscriber writing into it.
    #[derive(Clone, Default)]
    struct Logs(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for Logs {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// Captures the events logged on this thread, which runs every task of a `tokio::test`.
    fn capture_logs() -> (Logs, DefaultGuard) {
        let logs = Logs::default();
        let writer = logs.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(move || writer.clone())
            .with_ansi(false)
            .finish();
        (logs, set_default(subscriber))
    }

    /// Returns the captured lines that warn about an abrupt body.
    fn abrupt_body_warnings(logs: &Logs) -> Vec<String> {
        String::from_utf8(logs.0.lock().unwrap().clone())
            .unwrap()
            .lines()
            .filter(|line| line.contains("ended abruptly"))
            .map(str::to_owned)
            .collect()
    }

    fn erm_id(id: &str) -> Id {
        Id::parse(id.as_bytes()).unwrap()
    }

    fn recorded_body(exchange: &Exchange) -> Vec<u8> {
        exchange
            .response
            .body
            .iter()
            .flat_map(|frame| frame.content.as_ref().to_vec())
            .collect()
    }

    #[tokio::test]
    async fn records_responses_without_content() {
        let (logs, _guard) = capture_logs();
        let (erm, dir) =
            record_in_front_of(Router::new().route("/empty", get(|| async { "" })).route(
                "/{status}",
                any(|Path(status): Path<u16>| async move {
                    (StatusCode::from_u16(status).unwrap(), "hello")
                }),
            ))
            .await;

        let cases = [
            ("get-200", Method::GET, "200", 200, "hello"),
            ("empty-200", Method::GET, "empty", 200, ""),
            ("head-200", Method::HEAD, "200", 200, ""),
            ("get-204", Method::GET, "204", 204, ""),
            ("get-304", Method::GET, "304", 304, ""),
        ];
        let client = Client::new();
        for (id, method, path, status, body) in &cases {
            let response = client
                .request(method.clone(), format!("{erm}{path}"))
                .header("x-erm-id", *id)
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), *status);
            if *method == Method::HEAD || matches!(*status, 204 | 304) {
                assert!(
                    response
                        .headers()
                        .get(http::header::CONTENT_LENGTH)
                        .is_none_or(|length| length != "0"),
                    "{id} claims a zero-length representation"
                );
            }
            assert_eq!(
                response.bytes().await.unwrap().as_ref(),
                body.as_bytes(),
                "{id}"
            );
        }

        let ids: Vec<&str> = cases.iter().map(|(id, ..)| *id).collect();
        let matcher = wait_for_exchanges(&dir, &ids).await;
        for (id, _, _, status, body) in cases {
            let exchange = matcher.matches(erm_id(id)).unwrap();
            assert_eq!(StatusCode::from(exchange.response.parts.status), status);
            assert_eq!(recorded_body(exchange), body.as_bytes(), "{id}");
        }
        assert_eq!(abrupt_body_warnings(&logs), Vec::<String>::new());
    }

    #[tokio::test]
    async fn records_the_received_part_of_an_aborted_body() {
        let (logs, _guard) = capture_logs();
        let (erm, dir) = record_in_front_of(Router::new().route(
            "/abort",
            get(|| async {
                let first = stream::once(async {
                    Ok::<_, std::io::Error>(bytes::Bytes::from_static(b"partial"))
                });
                let failure = stream::once(async {
                    sleep(Duration::from_millis(50)).await;
                    Err(std::io::Error::other("upstream died"))
                });
                axum::body::Body::from_stream(first.chain(failure))
            }),
        ))
        .await;

        let response = Client::new()
            .get(format!("{erm}abort"))
            .header("x-erm-id", "aborted")
            .send()
            .await
            .unwrap();
        assert!(response.bytes().await.is_err());

        let matcher = wait_for_exchanges(&dir, &["aborted"]).await;
        let exchange = matcher.matches(erm_id("aborted")).unwrap();
        assert_eq!(recorded_body(exchange), b"partial");
        let warnings = abrupt_body_warnings(&logs);
        assert!(
            matches!(&warnings[..], [line] if line.contains("WARN record_request:")
                && line.contains(r#"exchange "aborted" ended abruptly (Failed)"#)),
            "{warnings:?}"
        );
    }

    #[tokio::test]
    async fn records_the_received_part_when_the_client_disconnects() {
        const TICKS: usize = 40;
        let tick = |i: usize| bytes::Bytes::from(format!("tick{i} "));
        let (erm, dir) = record_in_front_of(Router::new().route(
            "/slow",
            get(move || async move {
                let ticks = stream::iter(0..TICKS).then(move |i| async move {
                    sleep(Duration::from_millis(50)).await;
                    Ok::<_, std::io::Error>(tick(i))
                });
                axum::body::Body::from_stream(ticks)
            }),
        ))
        .await;

        let mut response = Client::new()
            .get(format!("{erm}slow"))
            .header("x-erm-id", "disconnected")
            .send()
            .await
            .unwrap();
        let first = response.chunk().await.unwrap().unwrap();
        drop(response);

        let matcher = wait_for_exchanges(&dir, &["disconnected"]).await;
        let body = recorded_body(matcher.matches(erm_id("disconnected")).unwrap());
        let full: Vec<u8> = (0..TICKS).flat_map(|i| tick(i).to_vec()).collect();
        assert!(body.starts_with(&first), "{body:?}");
        assert!(
            body.len() < full.len(),
            "the client's disconnect went unnoticed"
        );
    }
}
