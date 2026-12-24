//! A scenario is a chain of phases. Each state's steps consume it and return the next state, so
//! a step in the wrong phase does not compile. A test that needs a step of its own uses a
//! state's fields. Fields drop in order, so states list ERM first: it stops before its upstream
//! and workdir go.

use std::path::PathBuf;

use axum::Router;
use erm::Format;
use ir::{Id, MockFileName};
use rustix::process::Signal;
use tempfile::TempDir;

use super::{
    erm::{Erm, Mode, Port},
    http::{Exchange, Request},
    upstream::Upstream,
    wait::wait_until,
};

/// What every phase of a scenario shares: a private workdir holding the mock dir.
pub struct Run {
    workdir: TempDir,
}

/// The upstream is up.
pub struct Ready {
    pub upstream: Upstream,
    pub run: Run,
}

/// ERM is recording.
pub struct Recording {
    pub erm: Erm,
    pub upstream: Upstream,
    pub run: Run,
}

/// The recording ERM has answered every request and still runs.
pub struct Recorded {
    pub erm: Erm,
    pub upstream: Upstream,
    pub run: Run,
    pub recorded: Vec<Exchange>,
}

/// The recording ERM has exited.
pub struct RecordingStopped {
    pub upstream: Upstream,
    pub run: Run,
    pub recorded: Vec<Exchange>,
}

/// ERM is replaying.
pub struct Replaying {
    pub erm: Erm,
    pub upstream: Upstream,
    pub run: Run,
    pub recorded: Vec<Exchange>,
}

/// The replaying ERM has answered every request and still runs.
pub struct Replayed {
    pub erm: Erm,
    pub upstream: Upstream,
    pub run: Run,
    pub recorded: Vec<Exchange>,
    pub replayed: Vec<Exchange>,
}

impl Run {
    pub fn new() -> Run {
        let workdir = tempfile::Builder::new()
            .prefix("erm-")
            .tempdir()
            .expect("create the workdir");
        Run { workdir }
    }

    pub fn mock_dir(&self) -> PathBuf {
        self.workdir.path().join("mocks")
    }

    /// Serves `app` on loopback as the upstream.
    pub async fn serve_upstream(self, app: Router) -> Ready {
        let upstream = Upstream::serve(app).await;
        Ready {
            upstream,
            run: self,
        }
    }
}

impl Ready {
    /// Starts ERM recording from the upstream, with extra CLI `args`.
    pub async fn launch_recorder(self, args: &[&str]) -> Recording {
        let Ready { upstream, run } = self;
        let destination = ["--destination", upstream.url.as_str()];
        let args = [destination.as_slice(), args].concat();
        let erm = Erm::launch(Mode::Record, &run.mock_dir(), &args).await;
        Recording { erm, upstream, run }
    }
}

impl Recording {
    /// Sends `requests` in order to the recording ERM.
    pub async fn record_requests(self, requests: impl IntoIterator<Item = Request>) -> Recorded {
        let Recording { erm, upstream, run } = self;
        let recorded = send_all(erm.port, requests).await;
        Recorded {
            erm,
            upstream,
            run,
            recorded,
        }
    }
}

impl Recorded {
    /// Waits until the mock dir holds the `format` mock of each of `ids`.
    pub async fn wait_for_mocks(self, format: Format, ids: &[Id]) -> Recorded {
        for id in ids {
            let mock = self.run.mock_dir().join(MockFileName::new(id, format));
            let statuses: Vec<_> = self
                .recorded
                .iter()
                .filter(|exchange| exchange.request.id == *id)
                .map(|exchange| exchange.response.status)
                .collect();
            let what = format!("{} is recorded; ERM answered {statuses:?}", mock.display());
            wait_until(&what, async || mock.is_file()).await;
        }
        self
    }

    /// Sends `signal` to the recording ERM and requires a zero exit status.
    pub async fn stop_recorder(self, signal: Signal) -> RecordingStopped {
        let Recorded {
            erm,
            upstream,
            run,
            recorded,
        } = self;
        erm.stop(signal).await;
        RecordingStopped {
            upstream,
            run,
            recorded,
        }
    }
}

impl RecordingStopped {
    /// Stops the upstream, so that nothing answers on its port.
    pub async fn stop_upstream(mut self) -> RecordingStopped {
        self.upstream.stop().await;
        self
    }

    /// Starts ERM replaying the recorded mocks, with extra CLI `args`.
    pub async fn launch_replayer(self, args: &[&str]) -> Replaying {
        let RecordingStopped {
            upstream,
            run,
            recorded,
        } = self;
        let erm = Erm::launch(Mode::Replay, &run.mock_dir(), args).await;
        Replaying {
            erm,
            upstream,
            run,
            recorded,
        }
    }
}

impl Replaying {
    /// Sends the recorded requests again, in order, to the replaying ERM.
    pub async fn replay_recorded_requests(self) -> Replayed {
        let Replaying {
            erm,
            upstream,
            run,
            recorded,
        } = self;
        let requests = recorded.iter().map(|exchange| exchange.request.clone());
        let replayed = send_all(erm.port, requests).await;
        Replayed {
            erm,
            upstream,
            run,
            recorded,
            replayed,
        }
    }
}

impl Replayed {
    /// Requires replay to answer as recording did, header names in any order. Failures show the
    /// replayed value on the left and the recorded one on the right.
    pub fn assert_matches_recording(self) -> Replayed {
        assert!(!self.recorded.is_empty(), "no response was recorded");
        let counts = (self.replayed.len(), self.recorded.len());
        assert_eq!(counts.0, counts.1, "response count, replayed vs recorded");
        for (index, (replayed, recorded)) in self.replayed.iter().zip(&self.recorded).enumerate() {
            let (actual, expected) = (&replayed.response, &recorded.response);
            let what = format!("of response {index}, replayed vs recorded");
            assert_eq!(actual.status, expected.status, "status {what}");
            // Each name keeps its values' order; the order across names is ignored.
            assert_eq!(actual.headers, expected.headers, "headers {what}");
            let (actual, expected) = (&actual.body, &expected.body);
            assert!(
                actual == expected,
                "body {what}: {} vs {} bytes, first differing at byte {}",
                actual.len(),
                expected.len(),
                (actual.iter().zip(expected.iter()))
                    .position(|(replayed, recorded)| replayed != recorded)
                    .unwrap_or(actual.len().min(expected.len())),
            );
        }
        self
    }

    /// Sends `signal` to the replaying ERM and requires a zero exit status, ending the scenario.
    pub async fn stop_replayer(self, signal: Signal) {
        self.erm.stop(signal).await;
        drop((self.upstream, self.run));
    }
}

async fn send_all(port: Port, requests: impl IntoIterator<Item = Request>) -> Vec<Exchange> {
    let mut exchanges = Vec::new();
    for request in requests {
        let response = request.send(port).await;
        exchanges.push(Exchange { request, response });
    }
    exchanges
}
