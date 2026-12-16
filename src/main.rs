use ::tracing::{error, info};
use clap::Parser;
use std::{fmt::Display, process::ExitCode};

mod cli;
mod ir;
mod proxy;
mod record;
mod replay;
mod serve;
mod storage;
mod tracing;
use crate::{
    cli::{Args, FormatArg, Mode},
    record::record,
    replay::replay,
    tracing::init_tracing,
};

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

#[tokio::main]
async fn main() -> ExitCode {
    let Args { mode, common } = Args::parse();
    init_tracing(common.style.into(), common.debug);
    info!("Tracing subscriber initialized");

    match mode {
        Mode::Replay => replay(common).await,
        Mode::Record(args) => {
            if let Err(err) = record(common, *args).await {
                error!("Stopped recording: {err}");
                return ExitCode::FAILURE;
            }
        }
    };
    ExitCode::SUCCESS
}
