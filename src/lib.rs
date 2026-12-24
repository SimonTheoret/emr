//! Record/replay HTTP proxy. The `erm` binary is a thin CLI over this library.
//!
//! Modules stay private so `dead_code` keeps covering them: re-export an item
//! here once the binary or a `tests/` file needs it.

pub use ir::Format;

mod body_stream;
mod cli;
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

impl From<FormatArg> for Format {
    fn from(value: FormatArg) -> Self {
        match value {
            FormatArg::Ron => Format::Ron,
            #[cfg(feature = "json")]
            FormatArg::Json => Format::Json,
        }
    }
}
