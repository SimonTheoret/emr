use std::{convert::Infallible, fs, path::Path, time::Duration};

use axum::{Router, body::Body, extract::DefaultBodyLimit};
use bytes::Bytes;
use erm::Format;
use futures::{StreamExt, stream};
use ir::{ERM_HEADER_NAME, Id, MockFileName, STAGING_DIR};
use rustix::process::Signal;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    time::{sleep, timeout},
};

use crate::harness::{
    erm::{Erm, Mode, Port},
    http::LOOPBACK,
    scenario::{Recording, Run},
    wait::{TIMEOUT, wait_until},
};

const TICKS: usize = 50;
const TICK_INTERVAL: Duration = Duration::from_millis(50);
// Saving copies the request body while ERM stops serving, which widens the window in which an
// exchange can be lost at shutdown.
const REQUEST_BODY_SIZE: usize = 8 * 1024 * 1024;
// A debug build under load takes seconds to write the large exchange.
const EXIT_TIMEOUT: Duration = Duration::from_secs(60);
const READ_SIZE: usize = 4096;
const SIGNALS: [Signal; 2] = [Signal::INT, Signal::TERM];
/// Never contacted: an idle recorder forwards nothing.
const UNUSED_DESTINATION: &str = "http://127.0.0.1:9";

fn give_tick(index: usize) -> String {
    format!("tick{index} ")
}

/// Reads the whole request body, then answers with `TICKS` chunks `TICK_INTERVAL` apart.
fn answer_with_slow_ticks() -> Router {
    let answer = async |_body: Bytes| {
        let ticks = stream::iter(0..TICKS).then(async |index| {
            if index > 0 {
                sleep(TICK_INTERVAL).await;
            }
            Ok::<_, Infallible>(give_tick(index))
        });
        Body::from_stream(ticks)
    };
    Router::new()
        .fallback(answer)
        .layer(DefaultBodyLimit::disable())
}

async fn launch_recorder() -> Recording {
    Run::new()
        .serve_upstream(answer_with_slow_ticks())
        .await
        .launch_recorder(&[])
        .await
}

/// Sends a POST through ERM and returns its connection once the first tick arrives.
async fn stream_through(port: Port, id: &Id) -> TcpStream {
    let exchange = async {
        let mut client = TcpStream::connect((LOOPBACK, port))
            .await
            .expect("connect to ERM");
        let head = format!(
            "POST /ticks HTTP/1.1\r\nHost: {LOOPBACK}\r\n{ERM_HEADER_NAME}: {}\r\n\
             Content-Length: {REQUEST_BODY_SIZE}\r\n\r\n",
            id.as_str()
        );
        client
            .write_all(head.as_bytes())
            .await
            .expect("send the head");
        let body = vec![b'a'; REQUEST_BODY_SIZE];
        client.write_all(&body).await.expect("send the body");
        let first_tick = give_tick(0);
        let mut received = Vec::new();
        while !received
            .windows(first_tick.len())
            .any(|window| window == first_tick.as_bytes())
        {
            let mut buffer = [0; READ_SIZE];
            let read = client.read(&mut buffer).await.expect("read from ERM");
            let received_text = String::from_utf8_lossy(&received);
            assert_ne!(
                read, 0,
                "ERM closed before {first_tick:?}: {received_text:?}"
            );
            received.extend_from_slice(&buffer[..read]);
        }
        client
    };
    timeout(TIMEOUT, exchange)
        .await
        .expect("timed out streaming through ERM")
}

/// The response body recorded for `id` in the RON mocks of `mock_dir`.
fn read_recorded_body(mock_dir: &Path, id: &Id) -> String {
    let mock = fs::read(mock_dir.join(MockFileName::new(id, Format::Ron)));
    let mock = mock.expect("ERM exited without writing the exchange");
    let exchange = ir::deserialize(&mock, Format::Ron).expect("parse the recorded exchange");
    let mut body = Vec::new();
    for frame in exchange.response.body {
        body.extend_from_slice(frame.content.as_ref());
    }
    String::from_utf8(body).expect("the ticks are text")
}

async fn start_shutdown(erm: &Erm, signal: Signal) {
    erm.signal(signal);
    wait_until("ERM starts shutting down", async || {
        erm.logs().contains("Shutting down")
    })
    .await;
}

async fn check_stream_left_during_shutdown(signal: Signal) {
    let Recording {
        run,
        upstream: _serving,
        mut erm,
    } = launch_recorder().await;
    let id = Id::parse(b"left").expect("a valid x-erm-id");
    let client = stream_through(erm.port, &id).await;
    start_shutdown(&erm, signal).await;
    drop(client);

    let status = erm.wait_for_exit(EXIT_TIMEOUT).await;
    assert!(status.success(), "ERM exited with {status}");
    assert!(erm.logs().contains("ended abruptly (Partial)"));
    let mock_dir = run.mock_dir();
    let body = read_recorded_body(&mock_dir, &id);
    assert!(body.starts_with(&give_tick(0)), "recorded {body:?}");
    assert!(!body.contains(&give_tick(TICKS - 1)), "recorded {body:?}");
    assert!(!mock_dir.join(STAGING_DIR).exists());
}

#[tokio::test]
async fn an_idle_recorder_exits_cleanly_on_a_signal() {
    for signal in SIGNALS {
        let run = Run::new();
        let args = ["--destination", UNUSED_DESTINATION];
        let recorder = Erm::launch(Mode::Record, &run.mock_dir(), &args).await;
        recorder.stop(signal).await;
    }
}

#[tokio::test]
async fn an_idle_replayer_exits_cleanly_on_a_signal() {
    for signal in SIGNALS {
        let run = Run::new();
        // Unlike `erm record`, `erm replay` fails on a missing mock dir.
        fs::create_dir(run.mock_dir()).expect("create the mock dir");
        let replayer = Erm::launch(Mode::Replay, &run.mock_dir(), &[]).await;
        replayer.stop(signal).await;
    }
}

#[tokio::test]
async fn saves_a_stream_the_client_leaves_during_a_sigint_shutdown() {
    check_stream_left_during_shutdown(Signal::INT).await;
}

#[tokio::test]
async fn saves_a_stream_the_client_leaves_during_a_sigterm_shutdown() {
    check_stream_left_during_shutdown(Signal::TERM).await;
}

#[tokio::test]
async fn fails_when_a_write_fails_during_shutdown() {
    let Recording {
        run,
        upstream: _serving,
        mut erm,
    } = launch_recorder().await;
    let mock_dir = run.mock_dir();
    let id = Id::parse(b"lost").expect("a valid x-erm-id");
    let client = stream_through(erm.port, &id).await;
    start_shutdown(&erm, Signal::INT).await;
    fs::rename(&mock_dir, mock_dir.with_file_name("moved")).expect("move the mock dir");
    fs::write(&mock_dir, "").expect("put a file in place of the mock dir");
    drop(client);

    let status = erm.wait_for_exit(EXIT_TIMEOUT).await;
    assert!(!status.success(), "ERM exited with {status}");
    assert!(erm.logs().contains("Error with exchange"));
}
