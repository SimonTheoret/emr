use axum::Router;
use erm::Format;
use ir::Id;
use rustix::process::Signal;

use super::{
    http::Request,
    scenario::{Recorded, Run},
};

/// Records `requests` against `upstream`, stops it, then replays them and requires the recorded
/// answers. `check_recording` runs once the mocks are written, while ERM still records.
pub async fn run_offline_round_trip(
    upstream: Router,
    format: Format,
    requests: Vec<Request>,
    check_recording: impl FnOnce(&Recorded),
) {
    assert!(!requests.is_empty(), "a round trip needs a request");
    let format_arg = format.to_string();
    let format_args = ["--format", &format_arg];
    let ids: Vec<Id> = requests.iter().map(|request| request.id.clone()).collect();
    let recorded = Run::new()
        .serve_upstream(upstream)
        .await
        .launch_recorder(&format_args)
        .await
        .record_requests(requests)
        .await
        .wait_for_mocks(format, &ids)
        .await;
    check_recording(&recorded);
    recorded
        .stop_recorder(Signal::TERM)
        .await
        .stop_upstream()
        .await
        .launch_replayer(&format_args)
        .await
        .replay_recorded_requests()
        .await
        .assert_matches_recording()
        .stop_replayer(Signal::TERM)
        .await;
}
