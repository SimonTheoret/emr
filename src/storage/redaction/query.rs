use std::borrow::Cow;

use http::Uri;
use regex::Regex;
use url::form_urlencoded;

use super::RedactionError;
use crate::ir::{Exchange, UriIR, UrlIR};

/// Rules applied to the query of the request URI and of the upstream URL.
#[derive(Debug)]
pub(super) struct QueryModifier {
    rules: Vec<QueryRule>,
}

impl QueryModifier {
    pub(super) fn new(rules: Vec<QueryRule>) -> Self {
        Self { rules }
    }

    pub(super) fn apply(&self, exchange: &mut Exchange) {
        if !self.rules.is_empty() {
            self.modify_uri(&mut exchange.request.parts.uri);
            self.modify_url(&mut exchange.response.parts.url);
        }
    }

    fn modify_uri(&self, uri: &mut UriIR) {
        let Some(path_and_query) = uri.path_and_query() else {
            return;
        };
        let Some(query) = path_and_query.query() else {
            return;
        };
        let redacted = self.apply_rules_on_query(query);
        if redacted.as_deref() == Some(query) {
            return;
        }
        let path = path_and_query.path();
        let path_and_query = match redacted {
            Some(query) => format!("{path}?{query}"),
            None => path.to_owned(),
        };
        let mut parts = std::mem::take(&mut uri.0).into_parts();
        parts.path_and_query =
            Some(path_and_query.parse().expect(
                "a redacted query only drops parameters or sets their values to encoded ones",
            ));
        uri.0 = Uri::from_parts(parts).expect("only the query of a valid URI changed");
    }

    fn modify_url(&self, url: &mut UrlIR) {
        let Some(query) = url.query() else {
            return;
        };
        let redacted = self.apply_rules_on_query(query);
        if redacted.as_deref() != Some(query) {
            url.set_query(redacted.as_deref());
        }
    }

    /// The query with every rule applied, or `None` once no parameter is left.
    fn apply_rules_on_query(&self, query: &str) -> Option<String> {
        let params: Vec<_> = query
            .split('&')
            .filter_map(|param| self.apply_rule_on_param(param))
            .collect();
        (!params.is_empty()).then(|| params.join("&"))
    }

    /// `param` (`name=value`) as it should be recorded, or `None` to drop it.
    fn apply_rule_on_param<'a>(&self, param: &'a str) -> Option<Cow<'a, str>> {
        let Some((name, _)) = form_urlencoded::parse(param.as_bytes()).next() else {
            return Some(Cow::Borrowed(param)); // empty, as in `a=1&&b=2`
        };
        let mut replacement = None;
        for rule in self.rules.iter().filter(|rule| rule.selects(&name)) {
            match &rule.action {
                QueryAction::Remove => return None,
                QueryAction::Replace(value) => {
                    replacement.get_or_insert(value);
                }
            }
        }
        let Some(value) = replacement else {
            return Some(Cow::Borrowed(param));
        };
        //as in `a=1&b&c=2`
        let raw_name = param.split_once('=').map_or(param, |(name, _)| name);
        Some(Cow::Owned(format!("{raw_name}={value}")))
    }
}

/// What to do with the query parameters a [`QueryRule`] selects.
///
/// When several rules select one parameter, removing wins over replacing, and
/// among replacements the first rule given wins.
#[derive(Debug, Clone)]
pub struct QueryRule {
    selector: QuerySelector,
    action: QueryAction,
}

/// Selects query parameters by decoded name. Query parameter names are
/// case-sensitive, so both forms are too; a regex can opt out with `(?i)`.
#[derive(Debug, Clone)]
enum QuerySelector {
    Name(String),
    /// Unanchored.
    Pattern(Regex),
}

#[derive(Debug, Clone)]
enum QueryAction {
    Remove,
    /// Holds the value already form-urlencoded, ready to follow `name=`.
    Replace(String),
}

impl QueryRule {
    /// Remove every parameter named `name`.
    pub fn ignore_name(name: &str) -> Result<Self, RedactionError> {
        Ok(Self {
            selector: QuerySelector::Name(name.to_owned()),
            action: QueryAction::Remove,
        })
    }

    /// Remove every parameter whose name `regex` matches.
    pub fn ignore_pattern(regex: &str) -> Result<Self, RedactionError> {
        Ok(Self {
            selector: QuerySelector::Pattern(Regex::new(regex)?),
            action: QueryAction::Remove,
        })
    }

    /// From `NAME=VALUE`: set the value of every parameter named `NAME` to
    /// `VALUE`.
    pub fn replace_name(spec: &str) -> Result<Self, RedactionError> {
        let (name, value) = split_replacement(spec)?;
        Ok(Self {
            selector: QuerySelector::Name(name.to_owned()),
            action: value,
        })
    }

    /// From `REGEX=VALUE`: set the value of every parameter whose name `REGEX`
    /// matches to `VALUE`. The first `=` ends the regex.
    pub fn replace_pattern(spec: &str) -> Result<Self, RedactionError> {
        let (regex, value) = split_replacement(spec)?;
        Ok(Self {
            selector: QuerySelector::Pattern(Regex::new(regex)?),
            action: value,
        })
    }

    fn selects(&self, name: &str) -> bool {
        match &self.selector {
            QuerySelector::Name(selected) => selected == name,
            QuerySelector::Pattern(regex) => regex.is_match(name),
        }
    }
}

fn split_replacement(spec: &str) -> Result<(&str, QueryAction), RedactionError> {
    let (selector, value) = spec
        .split_once('=')
        .ok_or_else(|| RedactionError::MissingReplacement(spec.to_owned()))?;
    let value = form_urlencoded::byte_serialize(value.as_bytes()).collect();
    Ok((selector, QueryAction::Replace(value)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use http::HeaderMap;

    /// Records an exchange whose request URI and upstream URL both carry
    /// `query`, and returns the request URI after redaction. The upstream URL
    /// must end up with the same path and query.
    fn redacted_uri(rules: Vec<QueryRule>, query: &str) -> String {
        let mut exchange =
            Exchange::with_headers("id", HeaderMap::new().into(), HeaderMap::new().into());
        exchange.request.parts.uri = UriIR::parse(&format!("/path?{query}")).unwrap();
        exchange.response.parts.url = format!("http://upstream.test/path?{query}")
            .parse()
            .unwrap();

        QueryModifier::new(rules).apply(&mut exchange);

        let uri = exchange.request.parts.uri.to_string();
        assert_eq!(
            exchange.response.parts.url.as_str(),
            format!("http://upstream.test{uri}")
        );
        uri
    }

    #[test]
    fn drops_listed_params_and_keeps_the_rest_verbatim() {
        let rules = vec![QueryRule::ignore_name("api_key").unwrap()];

        assert_eq!(
            redacted_uri(rules, "q=a%20b&api_key=secret&flag&api_key=again&x=1+2"),
            "/path?q=a%20b&flag&x=1+2"
        );
    }

    #[test]
    fn dropping_every_param_drops_the_question_mark() {
        let rules = vec![QueryRule::ignore_name("api_key").unwrap()];

        assert_eq!(redacted_uri(rules, "api_key=secret"), "/path");
    }

    #[test]
    fn matches_param_names_after_decoding() {
        let rules = vec![QueryRule::ignore_name("api key").unwrap()];

        assert_eq!(
            redacted_uri(rules, "api%20key=1&api+key=2&keep=3"),
            "/path?keep=3"
        );
    }

    #[test]
    fn replaces_param_values_with_encoded_replacement() {
        let rules = vec![QueryRule::replace_name("api_key=<redacted value>").unwrap()];

        assert_eq!(
            redacted_uri(rules, "api_key=secret&q=1&api_key"),
            "/path?api_key=%3Credacted+value%3E&q=1&api_key=%3Credacted+value%3E"
        );
    }

    #[test]
    fn patterns_are_unanchored_and_case_sensitive() {
        let rules = vec![
            QueryRule::ignore_pattern("token").unwrap(),
            QueryRule::replace_pattern("(?i)^api.?key$=REDACTED").unwrap(),
        ];

        assert_eq!(
            redacted_uri(rules, "access_token=1&TOKEN=2&apiKey=3&API_KEY=4&key=5"),
            "/path?TOKEN=2&apiKey=REDACTED&API_KEY=REDACTED&key=5"
        );
    }

    #[test]
    fn removing_a_param_wins_over_replacing_it() {
        let rules = vec![
            QueryRule::replace_name("api_key=REDACTED").unwrap(),
            QueryRule::ignore_pattern("key").unwrap(),
        ];

        assert_eq!(redacted_uri(rules, "api_key=secret&q=1"), "/path?q=1");
    }

    #[test]
    fn first_replacement_wins() {
        let rules = vec![
            QueryRule::replace_name("api_key=first").unwrap(),
            QueryRule::replace_pattern("key=second").unwrap(),
        ];

        assert_eq!(
            redacted_uri(rules, "api_key=secret&other_key=secret"),
            "/path?api_key=first&other_key=second"
        );
    }

    #[test]
    fn replacement_regex_ends_at_the_first_equals_sign() {
        let rules = vec![QueryRule::replace_pattern("^sig$=a=b").unwrap()];

        assert_eq!(redacted_uri(rules, "sig=secret"), "/path?sig=a%3Db");
    }

    #[test]
    fn leaves_queries_without_a_matching_param_untouched() {
        let rules = vec![QueryRule::ignore_name("api_key").unwrap()];

        assert_eq!(redacted_uri(rules.clone(), "a=1&&b"), "/path?a=1&&b");
        assert_eq!(redacted_uri(rules, ""), "/path?");
    }

    #[test]
    fn rejects_replacements_without_a_value() {
        for parse in [QueryRule::replace_name, QueryRule::replace_pattern] {
            let error = parse("api_key").unwrap_err();
            assert_eq!(
                error,
                RedactionError::MissingReplacement("api_key".to_owned())
            );
        }
    }

    #[test]
    fn rejects_invalid_patterns() {
        for result in [
            QueryRule::ignore_pattern("("),
            QueryRule::replace_pattern("(=x"),
        ] {
            assert!(
                matches!(result, Err(RedactionError::InvalidRegex(_))),
                "{result:?}"
            );
        }
    }
}
