use clap::Parser;
use erm::{Args, Mode, init_tracing, record, replay};
use std::process::ExitCode;
use tracing::{error, info};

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
