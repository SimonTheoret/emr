use super::cli::TracingOutputStyleArgs;
use tracing::level_filters::LevelFilter;
use tracing_subscriber::{
    EnvFilter,
    fmt::{self, format::FmtSpan},
};

pub enum TracingOutputStyle {
    Pretty,
    Compact,
}
impl From<TracingOutputStyleArgs> for TracingOutputStyle {
    fn from(value: TracingOutputStyleArgs) -> Self {
        match value {
            TracingOutputStyleArgs::Pretty => TracingOutputStyle::Pretty,
            TracingOutputStyleArgs::Compact => TracingOutputStyle::Compact,
        }
    }
}

fn init_tracing_pretty(debug: bool) {
    let mut env_filter = EnvFilter::builder()
        .with_default_directive(LevelFilter::INFO.into())
        .from_env_lossy();
    if debug {
        env_filter = env_filter.add_directive(LevelFilter::DEBUG.into())
    }
    let format = fmt::format().pretty().with_source_location(false);
    tracing_subscriber::fmt()
        .event_format(format)
        .with_span_events(FmtSpan::NEW | FmtSpan::CLOSE)
        .with_env_filter(env_filter)
        .init();
}

fn init_tracing_compact(debug: bool) {
    let mut env_filter = EnvFilter::builder()
        .with_default_directive(LevelFilter::INFO.into())
        .from_env_lossy();
    if debug {
        env_filter = env_filter.add_directive(LevelFilter::DEBUG.into())
    }
    tracing_subscriber::fmt()
        .compact()
        .with_span_events(FmtSpan::NEW | FmtSpan::CLOSE)
        .with_env_filter(env_filter)
        .init();
}

pub fn init_tracing(style: TracingOutputStyle, debug: bool) {
    match style {
        TracingOutputStyle::Pretty => init_tracing_pretty(debug),
        TracingOutputStyle::Compact => init_tracing_compact(debug),
    }
}
