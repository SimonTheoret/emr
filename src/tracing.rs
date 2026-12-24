use super::cli::TracingOutputStyleArgs;
use std::env;
use tracing::level_filters::LevelFilter;
use tracing_subscriber::{
    EnvFilter,
    filter::Directive,
    fmt::{self, format::FmtSpan},
};

/// Targets of this binary and of the erm-* library crates. Each gets its own directive, since a
/// directive for `erm` alone would also match the others by prefix.
const WORKSPACE_TARGETS: [&str; 4] = ["erm", "erm_ir", "erm_record", "erm_replay"];
const DEFAULT_LEVEL: LevelFilter = LevelFilter::INFO;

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

fn init_tracing_pretty(env_filter: EnvFilter) {
    let format = fmt::format().pretty().with_source_location(false);
    tracing_subscriber::fmt()
        .event_format(format)
        .with_span_events(FmtSpan::NEW | FmtSpan::CLOSE)
        .with_env_filter(env_filter)
        .init();
}

fn init_tracing_compact(env_filter: EnvFilter) {
    tracing_subscriber::fmt()
        .compact()
        .with_span_events(FmtSpan::NEW | FmtSpan::CLOSE)
        .with_env_filter(env_filter)
        .init();
}

/// Filter for `rust_log` (`RUST_LOG` syntax) where the workspace crates share the global level
/// (`--debug`, else `rust_log`'s, else info) unless a directive names them, e.g. `erm=debug`.
/// Like `EnvFilter`, falls back to info for every target when `rust_log` has no valid directive.
fn give_env_filter(rust_log: &str, debug: bool) -> EnvFilter {
    // Parsed as EnvFilter parses them, so the directives it ignores are ignored here too.
    let directives: Vec<Directive> = rust_log
        .split(',')
        .filter_map(|directive| directive.parse().ok())
        .collect();
    let global = if debug {
        Some(LevelFilter::DEBUG)
    } else if directives.is_empty() {
        Some(DEFAULT_LEVEL)
    } else {
        // A directive without target, span or field displays as its bare level.
        directives
            .iter()
            .rev()
            .find_map(|directive| directive.to_string().parse::<LevelFilter>().ok())
    };
    let workspace = global.unwrap_or(DEFAULT_LEVEL);
    let workspace_directives = WORKSPACE_TARGETS.map(|target| format!("{target}={workspace}"));
    let global_directive = global.map(|level| level.to_string()).unwrap_or_default();
    // A later directive for the same target replaces an earlier one, and a longer target wins.
    EnvFilter::builder().parse_lossy(format!(
        "{},{rust_log},{global_directive}",
        workspace_directives.join(",")
    ))
}

pub fn init_tracing(style: TracingOutputStyle, debug: bool) {
    let rust_log = env::var(EnvFilter::DEFAULT_ENV).unwrap_or_default();
    let env_filter = give_env_filter(&rust_log, debug);
    match style {
        TracingOutputStyle::Pretty => init_tracing_pretty(env_filter),
        TracingOutputStyle::Compact => init_tracing_compact(env_filter),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::{prelude::*, sample::select};
    use std::{fs, path::Path};
    use toml_edit::{DocumentMut, Item};
    use tracing::{
        Level, Metadata, Subscriber,
        callsite::{Callsite, Identifier},
        field::FieldSet,
        metadata::Kind,
        subscriber::Interest,
    };
    use tracing_subscriber::layer::SubscriberExt;

    const LEVELS: [LevelFilter; 6] = [
        LevelFilter::OFF,
        LevelFilter::ERROR,
        LevelFilter::WARN,
        LevelFilter::INFO,
        LevelFilter::DEBUG,
        LevelFilter::TRACE,
    ];
    const DEPENDENCY: &str = "hyper";

    /// Lets the tests build event metadata without registering it, so tracing's global interest
    /// cache, shared with tests that run in parallel, never decides for the filter.
    struct UnregisteredCallsite;
    impl Callsite for UnregisteredCallsite {
        fn set_interest(&self, _: Interest) {}
        fn metadata(&self) -> &Metadata<'_> {
            unreachable!("EnvFilter only compares callsite identifiers")
        }
    }
    static CALLSITE: UnregisteredCallsite = UnregisteredCallsite;

    /// The most verbose level the filter enables for each of `targets`.
    fn give_levels<const N: usize>(
        rust_log: &str,
        debug: bool,
        targets: [&str; N],
    ) -> [LevelFilter; N] {
        let subscriber = tracing_subscriber::registry().with(give_env_filter(rust_log, debug));
        targets.map(|target| {
            [
                Level::TRACE,
                Level::DEBUG,
                Level::INFO,
                Level::WARN,
                Level::ERROR,
            ]
            .into_iter()
            .find(|&level| {
                let fields = FieldSet::new(&[], Identifier(&CALLSITE));
                let event = Metadata::new(
                    "event",
                    target,
                    level,
                    None,
                    None,
                    None,
                    fields,
                    Kind::EVENT,
                );
                subscriber.enabled(&event)
            })
            .map_or(LevelFilter::OFF, LevelFilter::from_level)
        })
    }

    #[test]
    fn levels_for_sample_rust_log_values() {
        use LevelFilter as L;
        // Targets: erm, erm_ir, erm_record::storage, erm_replay, hyper.
        for (rust_log, debug, expected) in [
            ("", false, [L::INFO; 5]),
            ("", true, [L::DEBUG; 5]),
            (
                "hyper=debug",
                false,
                [L::INFO, L::INFO, L::INFO, L::INFO, L::DEBUG],
            ),
            ("hyper=debug", true, [L::DEBUG; 5]),
            ("erm=verbose", false, [L::INFO; 5]),
            (",", false, [L::INFO; 5]),
            (
                "+1,hyper=debug",
                false,
                [L::INFO, L::INFO, L::INFO, L::INFO, L::DEBUG],
            ),
            (
                "warn,hyper=trace,",
                false,
                [L::WARN, L::WARN, L::WARN, L::WARN, L::TRACE],
            ),
            (
                "error,hyper=debug,warn",
                false,
                [L::WARN, L::WARN, L::WARN, L::WARN, L::DEBUG],
            ),
            (
                "erm::serve=trace",
                false,
                [L::INFO, L::INFO, L::INFO, L::INFO, L::OFF],
            ),
            (
                "erm=info",
                true,
                [L::INFO, L::DEBUG, L::DEBUG, L::DEBUG, L::DEBUG],
            ),
        ] {
            let targets = [
                "erm",
                "erm_ir",
                "erm_record::storage",
                "erm_replay",
                DEPENDENCY,
            ];
            assert_eq!(
                give_levels(rust_log, debug, targets),
                expected,
                "RUST_LOG={rust_log:?} debug={debug}"
            );
        }
    }

    fn read_manifest(dir: &Path) -> DocumentMut {
        fs::read_to_string(dir.join("Cargo.toml"))
            .unwrap()
            .parse()
            .unwrap()
    }

    /// The name the manifest's library compiles to, which prefixes its log targets.
    fn give_library_crate_name(manifest: &DocumentMut) -> String {
        let library_name = manifest.get("lib").and_then(|library| library.get("name"));
        let name = library_name.or_else(|| manifest["package"].get("name"));
        name.and_then(Item::as_str).unwrap().replace('-', "_")
    }

    #[test]
    fn workspace_targets_name_every_workspace_crate() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let workspace = read_manifest(root);
        let members = workspace["workspace"]["members"].as_array().unwrap();
        let mut crates: Vec<String> = members
            .iter()
            .map(|member| {
                give_library_crate_name(&read_manifest(&root.join(member.as_str().unwrap())))
            })
            .chain([give_library_crate_name(&workspace)])
            .collect();
        crates.sort();
        let mut targets = WORKSPACE_TARGETS.to_vec();
        targets.sort();
        assert_eq!(crates, targets);
    }

    proptest! {
        #[test]
        fn workspace_follows_global_level(global in select(&LEVELS[..]), debug: bool) {
            let shared = if debug { LevelFilter::DEBUG } else { global };
            let [erm, ir, record, replay, dependency] = give_levels(
                &global.to_string(),
                debug,
                ["erm", "erm_ir", "erm_record::storage", "erm_replay", DEPENDENCY],
            );
            prop_assert_eq!([erm, ir, record, replay, dependency], [shared; 5]);
        }

        #[test]
        fn crate_directive_overrides_only_that_crate(
            global in select(&LEVELS[..]),
            workspace_crate in select(&WORKSPACE_TARGETS[..]),
            level in select(&LEVELS[..]),
            debug: bool,
        ) {
            let shared = if debug { LevelFilter::DEBUG } else { global };
            let rust_log = format!("{global},{workspace_crate}={level}");
            let levels = give_levels(&rust_log, debug, WORKSPACE_TARGETS);
            for (target, actual) in WORKSPACE_TARGETS.into_iter().zip(levels) {
                let expected = if target == workspace_crate { level } else { shared };
                prop_assert_eq!(actual, expected, "target {} for RUST_LOG={:?}", target, rust_log);
            }
        }
    }
}
