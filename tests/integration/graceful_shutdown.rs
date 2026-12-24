use std::fs;

use rustix::process::Signal;

use crate::harness::{
    erm::{Erm, Mode},
    scenario::Run,
};

const SIGNALS: [Signal; 2] = [Signal::INT, Signal::TERM];
/// Never contacted: an idle recorder forwards nothing.
const UNUSED_DESTINATION: &str = "http://127.0.0.1:9";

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
