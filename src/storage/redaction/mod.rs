mod body;
mod header;
mod query;

use thiserror::Error;

use crate::ir::{ERM_HEADER_NAME, Exchange, HeaderNameIR};
pub use header::HeaderNamePattern;
use header::HeaderRedactions;
use query::QueryModifier;
pub use query::QueryRule;

/// What to leave out of, or mask in, an exchange before it is written to disk.
///
/// Everything here is chosen by the user: erm never guesses which parts of an
/// exchange are sensitive. Redaction only affects what is recorded; the request
/// is still forwarded upstream untouched.
#[derive(Debug)]
pub struct Redactions {
    headers: HeaderRedactions,
    query: QueryModifier,
}

impl Redactions {
    pub fn new(
        header_names: Vec<HeaderNameIR>,
        header_patterns: Vec<HeaderNamePattern>,
        query_rules: Vec<QueryRule>,
    ) -> Result<Self, RedactionError> {
        Ok(Self {
            headers: HeaderRedactions::new(header_names, header_patterns)?,
            query: QueryModifier::new(query_rules),
        })
    }

    pub fn apply(&self, exchange: &mut Exchange) {
        self.headers.apply(exchange);
        self.query.apply(exchange);
    }
}

/// Why a redaction rule was refused.
#[derive(Debug, Error, PartialEq)]
pub enum RedactionError {
    #[error(
        "'{erm}' cannot be ignored in the header",
        erm = ERM_HEADER_NAME
    )]
    IgnoredHeader,
    #[error(
        "header regex '{0}' matches '{erm}', cannot ignore '{erm}'",
        erm = ERM_HEADER_NAME
    )]
    MatchingRegex(String),
    #[error("invalid regex: {0}")]
    InvalidRegex(#[from] regex::Error),
    #[error("'{0}' has no replacement value: expected '<NAME>=<VALUE>'")]
    MissingReplacement(String),
}
