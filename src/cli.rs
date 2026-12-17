use clap::{Parser, Subcommand, ValueEnum};
use eyre::{Result, bail};
use std::path::PathBuf;
use url::Url;

use crate::{
    ir::{HeaderNameIR, UrlIR},
    storage::{HeaderNamePattern, QueryRule, RedactionError, Redactions},
};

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
    #[command(subcommand)]
    pub mode: Mode,
    #[command(flatten)]
    pub common: CommonArgs,
}

/// Options for every mode. Being global, they go before or after the mode.
#[derive(Debug, clap::Args)]
pub struct CommonArgs {
    /// Directory of recorded exchanges.
    #[arg(short = 'd', long, default_value = "mocks", global = true)]
    pub mock_dir: PathBuf,
    /// Port to listen on.
    #[arg(short, long, default_value_t = 4321u16, global = true)]
    pub port: u16,
    /// File format of recorded exchanges.
    #[arg(short, long, default_value_t = FormatArg::Ron, global = true)]
    pub format: FormatArg,
    /// Log output style.
    #[arg(short, long, default_value_t = TracingOutputStyleArgs::Pretty, global = true)]
    pub style: TracingOutputStyleArgs,
    /// Log at debug level (logs URIs and headers unredacted).
    #[arg(long, default_value_t = false, global = true)]
    pub debug: bool,
}

#[derive(Debug, Subcommand)]
pub enum Mode {
    /// Proxy to the destination and record each exchange.
    Record(Box<RecordArgs>),
    /// Serve the recorded exchanges.
    Replay,
}

#[derive(Debug, clap::Args)]
pub struct RecordArgs {
    #[arg(short = 'D', long, value_parser = parse_destination)]
    pub destination: UrlIR,
    /// Upstream redirects to follow before returning the 3xx to the client.
    #[arg(long, value_name = "HOPS", default_value_t = 10)]
    pub max_redirects: usize,
    #[command(flatten)]
    pub redaction: RedactionArgs,
}

/// What to leave out of, or mask in, the recorded files. Requests are still forwarded upstream
/// unchanged.
#[derive(Debug, clap::Args)]
#[command(next_help_heading = "Redaction")]
pub struct RedactionArgs {
    /// Drop this header from recordings.
    #[arg(
        short = 'i',
        long = "ignore-header",
        value_name = "NAME",
        value_delimiter = ','
    )]
    pub header_names: Vec<HeaderNameIR>,
    /// Drop headers whose name matches (case-insensitive).
    #[arg(short = 'I', long = "ignore-header-regex", value_name = "REGEX")]
    pub header_patterns: Vec<HeaderNamePattern>,
    /// Drop this query parameter from recordings.
    #[arg(
        short = 'q',
        long = "ignore-query",
        value_name = "NAME",
        value_delimiter = ',',
        value_parser = QueryRule::ignore_name
    )]
    pub query_names: Vec<QueryRule>,
    /// Drop query parameters whose name matches (case-sensitive).
    #[arg(
        short = 'Q',
        long = "ignore-query-regex",
        value_name = "REGEX",
        value_parser = QueryRule::ignore_pattern
    )]
    pub query_patterns: Vec<QueryRule>,
    /// Record this query parameter's value as VALUE.
    #[arg(
        short = 'r',
        long = "replace-query",
        value_name = "NAME=VALUE",
        value_parser = QueryRule::replace_name
    )]
    pub query_name_replacements: Vec<QueryRule>,
    /// Record matching query parameters' values as VALUE.
    #[arg(
        short = 'R',
        long = "replace-query-regex",
        value_name = "REGEX=VALUE",
        value_parser = QueryRule::replace_pattern
    )]
    pub query_pattern_replacements: Vec<QueryRule>,
}

impl RedactionArgs {
    pub fn into_redactions(self) -> Result<Redactions, RedactionError> {
        // When several replacements select one parameter, the first wins, so
        // exact names go before regexes.
        let query_rules = self
            .query_names
            .into_iter()
            .chain(self.query_patterns)
            .chain(self.query_name_replacements)
            .chain(self.query_pattern_replacements)
            .collect();
        Redactions::new(self.header_names, self.header_patterns, query_rules)
    }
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
    use crate::ir::HeaderNameError;
    use clap::{
        CommandFactory,
        error::{ContextKind, ContextValue, ErrorKind},
    };

    /// Asserts that parsing failed because `arg`'s value parser rejected `value` with an `E`.
    fn assert_rejected_by<E: std::error::Error + 'static>(
        error: clap::Error,
        arg: &str,
        value: &str,
    ) {
        assert_eq!(error.kind(), ErrorKind::ValueValidation, "{error}");
        let context = |kind| error.get(kind).cloned();
        assert_eq!(
            context(ContextKind::InvalidArg),
            Some(ContextValue::String(arg.to_owned()))
        );
        assert_eq!(
            context(ContextKind::InvalidValue),
            Some(ContextValue::String(value.to_owned()))
        );
        let source = std::error::Error::source(&error);
        assert!(source.is_some_and(|source| source.is::<E>()), "{source:?}");
    }

    fn record_args<'a>(
        extra: impl IntoIterator<Item = &'a str>,
    ) -> clap::error::Result<RecordArgs> {
        let argv = ["erm", "record", "-D", "http://example.test"]
            .into_iter()
            .chain(extra);
        match Args::try_parse_from(argv)?.mode {
            Mode::Record(args) => Ok(*args),
            Mode::Replay => panic!("parsed `record` as replay"),
        }
    }

    #[test]
    fn cli_definition_is_valid() {
        Args::command().debug_assert();
    }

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
        let args =
            record_args(["--ignore-header", "X-Api-Key", "-i", "authorization,cookie"]).unwrap();

        let names: Vec<_> = args
            .redaction
            .header_names
            .iter()
            .map(HeaderNameIR::as_str)
            .collect();
        assert_eq!(names, ["x-api-key", "authorization", "cookie"]);
    }

    #[test]
    fn rejects_invalid_ignored_header_names() {
        let error = record_args(["--ignore-header", "x api key"]).unwrap_err();
        assert_rejected_by::<HeaderNameError>(error, "--ignore-header <NAME>", "x api key");
    }

    #[test]
    fn collects_ignored_header_regexes_without_splitting_on_commas() {
        let args =
            record_args(["--ignore-header-regex", "^x-[a-z]{1,3}-key$", "-I", "token"]).unwrap();

        assert_eq!(args.redaction.header_patterns.len(), 2);
    }

    #[test]
    fn rejects_invalid_ignored_header_regexes() {
        let error = record_args(["--ignore-header-regex", "("]).unwrap_err();
        assert_rejected_by::<RedactionError>(error, "--ignore-header-regex <REGEX>", "(");
    }

    #[test]
    fn collects_query_redactions_from_every_flag() {
        let args = record_args([
            "--ignore-query",
            "api_key,token",
            "--ignore-query-regex",
            "secret,s",
            "--replace-query",
            "key=REDACTED,x",
            "--replace-query-regex",
            "(?i)sig=a=b",
        ])
        .unwrap();

        let redaction = args.redaction;
        assert_eq!(redaction.query_names.len(), 2);
        assert_eq!(redaction.query_patterns.len(), 1);
        assert_eq!(redaction.query_name_replacements.len(), 1);
        assert_eq!(redaction.query_pattern_replacements.len(), 1);
        redaction.into_redactions().unwrap();
    }

    #[test]
    fn query_flags_have_short_forms() {
        let args = record_args(["-q", "a,b", "-Q", "c", "-r", "d=x", "-R", "e=y"]).unwrap();

        let redaction = args.redaction;
        assert_eq!(redaction.query_names.len(), 2);
        assert_eq!(redaction.query_patterns.len(), 1);
        assert_eq!(redaction.query_name_replacements.len(), 1);
        assert_eq!(redaction.query_pattern_replacements.len(), 1);
    }

    #[test]
    fn rejects_query_replacements_without_a_value() {
        for flag in ["--replace-query", "--replace-query-regex"] {
            let error = record_args([flag, "api_key"]).unwrap_err();
            let arg = format!(
                "{flag} <{}=VALUE>",
                if flag.ends_with("regex") {
                    "REGEX"
                } else {
                    "NAME"
                }
            );
            assert_rejected_by::<RedactionError>(error, &arg, "api_key");
        }
    }

    #[test]
    fn rejects_invalid_query_regexes() {
        let error = record_args(["--ignore-query-regex", "("]).unwrap_err();
        assert_rejected_by::<RedactionError>(error, "--ignore-query-regex <REGEX>", "(");
    }

    #[test]
    fn parses_max_redirects_with_a_default_of_10() {
        assert_eq!(record_args([]).unwrap().max_redirects, 10);
        assert_eq!(
            record_args(["--max-redirects", "3"]).unwrap().max_redirects,
            3
        );
    }

    #[test]
    fn replay_rejects_record_only_options() {
        for extra in [
            ["--ignore-header", "x-api-key"],
            ["-i", "x-api-key"],
            ["--ignore-header-regex", "key"],
            ["-I", "key"],
            ["--ignore-query", "api_key"],
            ["--ignore-query-regex", "key"],
            ["--replace-query", "api_key=x"],
            ["--replace-query-regex", "key=x"],
            ["-q", "api_key"],
            ["-Q", "key"],
            ["-r", "api_key=x"],
            ["-R", "key=x"],
            ["--destination", "http://example.test"],
            ["--max-redirects", "1"],
        ] {
            let error =
                Args::try_parse_from(["erm", "replay"].into_iter().chain(extra)).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::UnknownArgument, "{extra:?}");
        }
    }

    #[test]
    fn common_options_go_before_or_after_the_mode() {
        for argv in [
            ["erm", "-p", "9000", "replay"],
            ["erm", "replay", "-p", "9000"],
        ] {
            let args = Args::try_parse_from(argv).unwrap();
            assert!(matches!(args.mode, Mode::Replay));
            assert_eq!(args.common.port, 9000);
        }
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
