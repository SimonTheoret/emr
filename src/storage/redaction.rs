use std::str::FromStr;

use regex::{Regex, RegexBuilder};
use thiserror::Error;

use crate::ir::{ERM_HEADER_NAME, Exchange, HeaderNameIR};

/// What to leave out of an exchange before it is written to disk.
///
/// Everything here is chosen by the user: erm never guesses which parts of an
/// exchange are sensitive. Redaction only affects what is recorded; the request
/// is still forwarded upstream untouched.
///
/// [`ERM_HEADER_NAME`] can never be redacted: it is how erm links a replayed
/// request to its recording, so [`Redactions::new`] refuses any rule that would
/// drop it.
#[derive(Debug)]
pub struct Redactions {
    /// Header names dropped from both the request and the response.
    header_names: Vec<HeaderNameIR>,
    /// Headers whose name matches any of these are dropped too.
    header_patterns: Vec<HeaderNamePattern>,
}

impl Redactions {
    pub fn new(
        header_names: Vec<HeaderNameIR>,
        header_patterns: Vec<HeaderNamePattern>,
    ) -> Result<Self, RedactionError> {
        if header_names.iter().any(|name| *name == ERM_HEADER_NAME) {
            return Err(RedactionError::IgnoredHeader);
        }
        if let Some(pattern) = header_patterns
            .iter()
            .find(|pattern| pattern.0.is_match(ERM_HEADER_NAME))
        {
            return Err(RedactionError::MatchingRegex(pattern.0.as_str().to_owned()));
        }
        Ok(Self {
            header_names,
            header_patterns,
        })
    }

    pub fn apply(&self, exchange: &mut Exchange) {
        for headers in [
            &mut exchange.request.parts.headers,
            &mut exchange.response.parts.headers,
        ] {
            headers.0.retain(|name, _| !self.redacts_header(name));
        }
    }

    fn redacts_header(&self, name: &HeaderNameIR) -> bool {
        self.header_names.contains(name)
            || self
                .header_patterns
                .iter()
                .any(|pattern| pattern.0.is_match(name.as_str()))
    }
}

/// Why [`Redactions::new`] refused a set of redaction rules.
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
    #[error("invalid header regex: {0}")]
    InvalidRegex(#[from] regex::Error),
}

/// A regex matched against header names. Header names are case-insensitive, so
/// the regex is too.
#[derive(Debug, Clone)]
pub struct HeaderNamePattern(Regex);

impl FromStr for HeaderNamePattern {
    type Err = RedactionError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let regex = RegexBuilder::new(s).case_insensitive(true).build()?;
        Ok(Self(regex))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::HeadersIR;
    use http::{HeaderMap, HeaderValue};

    fn headers(pairs: &[(&'static str, &'static str)]) -> HeadersIR {
        let mut map = HeaderMap::new();
        for (name, value) in pairs {
            map.append(*name, HeaderValue::from_static(value));
        }
        map.into()
    }

    #[test]
    fn drops_listed_headers_from_request_and_response() {
        let mut exchange = Exchange::with_headers(
            "id",
            headers(&[("x-api-key", "secret"), ("accept", "*/*")]),
            headers(&[
                ("set-cookie", "a=1"),
                ("set-cookie", "b=2"),
                ("content-type", "text/plain"),
            ]),
        );
        let redactions = Redactions::new(
            vec!["X-Api-Key".parse().unwrap(), "set-cookie".parse().unwrap()],
            vec![],
        )
        .unwrap();

        redactions.apply(&mut exchange);

        assert_eq!(
            exchange.request.parts.headers,
            headers(&[("accept", "*/*")])
        );
        assert_eq!(
            exchange.response.parts.headers,
            headers(&[("content-type", "text/plain")])
        );
    }

    #[test]
    fn drops_headers_matching_any_pattern_case_insensitively() {
        let mut exchange = Exchange::with_headers(
            "id",
            headers(&[
                ("x-secret-a", "1"),
                ("x-secret-b", "2"),
                ("x-not-secret", "3"),
                ("authorization", "Bearer t"),
            ]),
            headers(&[("x-secret-c", "4"), ("content-type", "text/plain")]),
        );
        let redactions = Redactions::new(
            vec![],
            vec!["^X-SECRET-".parse().unwrap(), "^auth".parse().unwrap()],
        )
        .unwrap();

        redactions.apply(&mut exchange);

        assert_eq!(
            exchange.request.parts.headers,
            headers(&[("x-not-secret", "3")])
        );
        assert_eq!(
            exchange.response.parts.headers,
            headers(&[("content-type", "text/plain")])
        );
    }

    #[test]
    fn rejects_ignoring_the_erm_id_header() {
        let result = Redactions::new(
            vec!["x-other".parse().unwrap(), "X-ERM-ID".parse().unwrap()],
            vec![],
        );

        assert_eq!(result.unwrap_err(), RedactionError::IgnoredHeader);
    }

    #[test]
    fn rejects_patterns_matching_the_erm_id_header() {
        let result = Redactions::new(
            vec![],
            vec!["^auth".parse().unwrap(), "ERM".parse().unwrap()],
        );

        let error = result.unwrap_err();
        assert_eq!(error, RedactionError::MatchingRegex("ERM".to_owned()));
    }

    #[test]
    fn patterns_are_unanchored() {
        let pattern: HeaderNamePattern = "token".parse().unwrap();

        assert!(pattern.0.is_match("x-token-id"));
    }

    #[test]
    fn rejects_invalid_patterns() {
        let result = "(".parse::<HeaderNamePattern>();

        assert!(
            matches!(result, Err(RedactionError::InvalidRegex(_))),
            "{result:?}"
        );
    }
}
