use std::future::Future;

use axum::Router;
use bytes::Bytes;
use erm::Format;
use http::{
    HeaderMap, HeaderName, HeaderValue, Method, StatusCode,
    header::{CONTENT_TYPE, SET_COOKIE},
};
use ir::Id;
use proptest::{
    prelude::*,
    sample::select,
    test_runner::{FileFailurePersistence, RngAlgorithm, TestRng, TestRunner},
};
use rustix::process::Signal;

use crate::harness::{
    http::{Exchange, Request},
    scenario::Run,
};

const STATUS: StatusCode = StatusCode::CREATED;
const MAX_BODY_SIZE: usize = 65_537;
const CHUNK_EDGE_BODY_SIZES: [usize; 4] = [1, 257, 4097, MAX_BODY_SIZE];
// Each case runs two ERM processes.
const CASES: u32 = 16;
const MAX_SHRINK_ITERS: u32 = 64;
const REGRESSIONS: &str = "proptest-regressions/record_replay.txt";

/// What the upstream answers: headers, some repeated, and a binary body drawn from a seed, so
/// that a failing case prints small and shrinks by size.
#[derive(Debug, Clone)]
struct GeneratedResponse {
    body_size: usize,
    headers: HeaderMap,
    body_seed: [u8; 32],
}

impl GeneratedResponse {
    fn give_body(&self) -> Bytes {
        let mut body = vec![0; self.body_size];
        TestRng::from_seed(RngAlgorithm::ChaCha, &self.body_seed).fill_bytes(&mut body);
        body.into()
    }

    fn assert_answered(&self, phase: &str, exchanges: &[Exchange]) {
        let body = self.give_body();
        for Exchange { response, .. } in exchanges {
            assert_eq!(response.status, STATUS, "{phase} status");
            for name in self.headers.keys() {
                let expected: Vec<_> = self.headers.get_all(name).iter().collect();
                let actual: Vec<_> = response.headers.get_all(name).iter().collect();
                assert_eq!(actual, expected, "{phase} header {name}");
            }
            assert!(
                response.body == body,
                "{phase} gave a {}-byte body instead of the {}-byte one sent",
                response.body.len(),
                body.len(),
            );
        }
    }
}

fn generate_response() -> impl Strategy<Value = GeneratedResponse> {
    // Each edge size comes up as often as all the other sizes together.
    let edge_size = select(CHUNK_EDGE_BODY_SIZES.to_vec());
    let body_size = prop_oneof![4 => edge_size, 1 => 1..=MAX_BODY_SIZE];
    let values = prop::collection::vec("[A-Za-z0-9]{1,32}", 1..=5);
    let extra_headers = prop::collection::vec(("[a-z0-9]{8}", values), 2..=5);
    let cookies = prop::array::uniform2("[A-Za-z0-9]{16}").no_shrink();
    let body_seed = any::<[u8; 32]>().no_shrink();
    // A tuple shrinks in order, so the body size shrinks first.
    let parts = (body_size, extra_headers, cookies, body_seed);
    parts.prop_map(|(body_size, extra_headers, cookies, body_seed)| {
        let content_type = HeaderValue::from_static("application/octet-stream");
        let mut headers = HeaderMap::from_iter([(CONTENT_TYPE, content_type)]);
        for (index, token) in cookies.iter().enumerate() {
            headers.append(
                SET_COOKIE,
                parse_value(format!("session-{index}={token}; Path=/")),
            );
        }
        for (index, (suffix, values)) in extra_headers.into_iter().enumerate() {
            let name = HeaderName::try_from(format!("x-replay-{index}-{suffix}"))
                .expect("generated a valid header name");
            for (value_index, token) in values.iter().enumerate() {
                headers.append(&name, parse_value(format!("{value_index}-{token}")));
            }
        }
        GeneratedResponse {
            body_size,
            headers,
            body_seed,
        }
    })
}

fn parse_value(value: String) -> HeaderValue {
    HeaderValue::try_from(value).expect("generated a valid header value")
}

fn answer_with(response: GeneratedResponse) -> Router {
    let body = response.give_body();
    Router::new().fallback(async move || (STATUS, response.headers, body))
}

async fn check_offline_replay(format: Format, expected: GeneratedResponse) {
    let format_arg = format.to_string();
    let format_args = ["--format", &format_arg];
    let id = Id::parse(b"binary-response").expect("a valid x-erm-id");
    let request = Request {
        method: Method::GET,
        path: "/binary".to_owned(),
        id: id.clone(),
    };
    let recorded = Run::new()
        .serve_upstream(answer_with(expected.clone()))
        .await
        .launch_recorder(&format_args)
        .await
        .record_requests([request])
        .await;
    expected.assert_answered("recording", &recorded.recorded);
    let replayed = recorded
        .wait_for_mocks(format, &[id])
        .await
        .stop_recorder(Signal::TERM)
        .await
        .stop_upstream()
        .await
        .launch_replayer(&format_args)
        .await
        .replay_recorded_requests()
        .await;
    expected.assert_answered("replay", &replayed.replayed);
    replayed.stop_replayer(Signal::TERM).await;
}

/// Runs `CASES` cases. Unlike `proptest!`, it ignores `PROPTEST_CASES`, which would multiply the
/// ERM processes.
fn check_offline_replays(format: Format) {
    let config = ProptestConfig {
        cases: CASES,
        max_shrink_iters: MAX_SHRINK_ITERS,
        failure_persistence: Some(Box::new(FileFailurePersistence::Direct(REGRESSIONS))),
        ..ProptestConfig::default()
    };
    let outcome = TestRunner::new(config).run(&generate_response(), |expected| {
        block_on(check_offline_replay(format, expected));
        Ok(())
    });
    outcome.unwrap_or_else(|error| panic!("{error}"));
}

fn block_on(test: impl Future<Output = ()>) {
    tokio::runtime::Runtime::new()
        .expect("start a Tokio runtime")
        .block_on(test);
}

#[test]
fn replays_a_ron_exchange_after_the_upstream_stops() {
    check_offline_replays(Format::Ron);
}

#[cfg(feature = "json")]
#[test]
fn replays_a_json_exchange_after_the_upstream_stops() {
    check_offline_replays(Format::Json);
}
