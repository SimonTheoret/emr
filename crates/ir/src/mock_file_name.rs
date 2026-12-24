use std::{ffi::OsString, path::Path};
use tracing::{Level, instrument};

use crate::{Format, Id};

pub const STAGING_DIR: &str = ".erm-staging";

pub struct MockFileName(OsString);

impl MockFileName {
    #[instrument(target = "erm::storage::mock_file_name", level = Level::INFO)]
    pub fn new(id: &Id, format: Format) -> Self {
        Self(format!("{}.{}", id.as_str(), format).into())
    }

    pub fn into_os_string(self) -> OsString {
        self.0
    }
}

impl AsRef<Path> for MockFileName {
    fn as_ref(&self) -> &Path {
        self.0.as_ref()
    }
}
