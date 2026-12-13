use clap::{Parser, ValueEnum};
use eyre::{Result, bail};
use std::path::PathBuf;
use url::Url;

use crate::ir::{HeaderNameIR, UrlIR};

#[derive(Debug, Clone, ValueEnum, Copy)]
pub enum AppMode {
    Record,
    Replay,
}

#[derive(Debug, Clone, ValueEnum, Default, Copy)]
pub enum FormatArg {
    #[default]
    Ron,
    #[cfg(feature = "json")]
    Json,
}

impl std::fmt::Display for FormatArg {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let repr = format!("{:?}", self).to_lowercase();
        f.write_str(&repr)
    }
}

#[derive(Debug, Clone, ValueEnum, Default, Copy)]
pub enum TracingOutputStyleArgs {
    #[default]
    Pretty,
    Compact,
}
impl std::fmt::Display for TracingOutputStyleArgs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let repr = format!("{:?}", self).to_lowercase();
        f.write_str(&repr)
    }
}

#[derive(Debug, Parser)]
#[command(version, about = "Record and replay proxy", long_about = None)]
pub struct Args {
    #[arg( short='D', long, value_parser = parse_destination)]
    pub destination: UrlIR,
    #[arg(short = 'd', long, default_value = "mocks")]
    pub mock_dir: PathBuf,
    #[arg(short, long, default_value_t = 4321u16)]
    pub port: u16,
    #[arg(short, long)]
    pub mode: AppMode,
    #[arg(short, long, default_value_t = FormatArg::Ron)]
    pub format: FormatArg,
    #[arg(short, long, default_value_t = TracingOutputStyleArgs::Pretty)]
    pub style: TracingOutputStyleArgs,
    #[arg(long, default_value_t = false)]
    pub debug: bool,
    /// Header to leave out of recorded request and response files (e.g. an API key). It is still
    /// forwarded upstream. Case-insensitive; repeat the flag or separate names with commas.
    #[arg(
        short = 'i',
        long = "ignore-header",
        value_name = "NAME",
        value_delimiter = ','
    )]
    pub ignore_headers: Vec<HeaderNameIR>,
}

/// Parse and validate the HTTP(S) base URL used for upstream requests.
fn parse_destination(value: &str) -> Result<UrlIR> {
    let destination = Url::parse(value)?;

    if !matches!(destination.scheme(), "http" | "https") {
        bail!("destination must use the http or https scheme");
    }
    if destination.cannot_be_a_base() {
        bail!("destination cannot be a base");
    }
    if !destination.has_host() {
        bail!("destination must be an absolute URL with a host");
    }
    if destination.query().is_some() {
        bail!("destination must not contain a query");
    }
    if destination.fragment().is_some() {
        bail!("destination must not contain a fragment");
    }

    Ok(UrlIR(destination))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_cargo_package_version() {
        let error = Args::try_parse_from(["erm", "--version"]).unwrap_err();
        assert_eq!(error.kind(), clap::error::ErrorKind::DisplayVersion);
        assert_eq!(
            error.to_string(),
            concat!(env!("CARGO_PKG_NAME"), " ", env!("CARGO_PKG_VERSION"), "\n")
        );
    }

    #[test]
    fn parses_http_and_https_destinations_with_base_paths() {
        assert_eq!(
            parse_destination("http://example.test/api")
                .unwrap()
                .as_str(),
            "http://example.test/api"
        );
        assert_eq!(
            parse_destination("https://example.test:8443/api/")
                .unwrap()
                .as_str(),
            "https://example.test:8443/api/"
        );
    }

    #[test]
    fn collects_ignored_headers_from_repeats_and_commas() {
        let args = Args::try_parse_from([
            "erm",
            "-D",
            "http://example.test",
            "-m",
            "record",
            "--ignore-header",
            "X-Api-Key",
            "--ignore-header",
            "authorization,cookie",
        ])
        .unwrap();

        let names: Vec<_> = args
            .ignore_headers
            .iter()
            .map(HeaderNameIR::as_str)
            .collect();
        assert_eq!(names, ["x-api-key", "authorization", "cookie"]);
    }

    #[test]
    fn rejects_invalid_ignored_header_names() {
        let result = Args::try_parse_from([
            "erm",
            "-D",
            "http://example.test",
            "-m",
            "record",
            "--ignore-header",
            "x api key",
        ]);

        assert!(result.is_err());
    }

    #[test]
    fn rejects_invalid_destination_shapes() {
        for destination in [
            "ftp://example.test/api",
            "https://example.test/api?q=value",
            "https://example.test/api#fragment",
            "/relative/path",
        ] {
            assert!(parse_destination(destination).is_err(), "{destination}");
        }
    }
}
