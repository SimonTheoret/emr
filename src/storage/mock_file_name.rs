use std::{ffi::OsString, path::Path};
use tracing::{Level, instrument};

use crate::{Format, ir::Id};

pub(super) struct MockFileName(OsString);

impl MockFileName {
    #[instrument(level = Level::INFO)]
    pub(super) fn new(id: &Id, format: Format) -> Self {
        Self(format!("{}.{}", id.as_str(), format).into())
    }

    pub(super) fn into_os_string(self) -> OsString {
        self.0
    }
}

impl AsRef<Path> for MockFileName {
    fn as_ref(&self) -> &Path {
        self.0.as_ref()
    }
}
