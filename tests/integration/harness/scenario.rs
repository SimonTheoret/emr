//! A scenario runs ERM against an upstream, in phases that share a `Run`.

use std::path::PathBuf;

use tempfile::TempDir;

/// What every phase of a scenario shares: a private workdir holding the mock dir.
pub struct Run {
    workdir: TempDir,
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
}
