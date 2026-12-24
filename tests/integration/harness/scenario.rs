//! A scenario is a chain of phases. Each state's steps consume it and return the next state, so
//! a step in the wrong phase does not compile. A test that needs a step of its own uses a
//! state's fields. Fields drop in order, so states list ERM first: it stops before its upstream
//! and workdir go.

use std::path::PathBuf;

use axum::Router;
use tempfile::TempDir;

use super::{
    erm::{Erm, Mode},
    upstream::Upstream,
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
