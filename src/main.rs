use clap::Parser;
use std::{fmt::Display, path::PathBuf};
use tracing::info;

mod cli;
mod ir;
mod proxy;
mod record;
mod replay;
mod serve;
mod storage;
use crate::{
    cli::{
        AppMode::{Recording, Replaying},
        Args, FormatArg,
    },
    ir::UrlIR,
    record::record,
    replay::replay,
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

#[derive(Clone)]
struct Config {
    destination: UrlIR,
    mock_dir: PathBuf,
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt().init();
    let args = Args::parse();
    info!("Tracing subscriber initialized");
    let config = Config {
        destination: args.destination.clone(),
        mock_dir: args.mock_dir.clone(),
    };

    match args.mode {
        Replaying => replay(args, config).await,
        Recording => record(args, config).await,
    };
}
