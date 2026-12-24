//! Record/replay HTTP proxy. The `erm` binary is a thin CLI over this library.
//!
//! Modules stay private so `dead_code` keeps covering them: re-export an item
//! here once the binary or a `tests/` file needs it.

use std::fmt::Display;

mod body_stream;
mod cli;
mod ir;
mod proxy;
mod record;
mod replay;
mod response;
mod serve;
mod storage;
mod tracing;
use crate::cli::FormatArg;
pub use crate::{
    cli::{Args, Mode},
    record::record,
    replay::replay,
    tracing::init_tracing,
};

/// File format of recorded exchanges.
#[derive(Debug, Default, Clone, Copy)]
pub enum Format {
    #[default]
    Ron,
    #[cfg(feature = "json")]
    Json,
}

impl Display for Format {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Format::Ron => "ron".fmt(f),
            #[cfg(feature = "json")]
            Format::Json => "json".fmt(f),
        }
    }
}

impl From<FormatArg> for Format {
    fn from(value: FormatArg) -> Self {
        match value {
            FormatArg::Ron => Format::Ron,
            #[cfg(feature = "json")]
            FormatArg::Json => Format::Json,
        }
    }
}
