use std::{fmt, str::FromStr};

use http::{HeaderName, header::InvalidHeaderName};
use serde::de::{self, Unexpected};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum HeaderNameError {
    #[error("invalid header name. Underlying error: {0}")]
    InvalidName(#[from] InvalidHeaderName),
}

/// A lowercase representation of an HTTP header name.
///
/// RFC 9110 restricts field names to `token` characters, a subset of visible
/// ASCII, so a header name is always valid UTF-8 and is stored as a `String`.
/// Every constructor validates the name with [`HeaderName`], so converting back
/// into an [`http::HeaderName`] cannot fail.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct HeaderNameIR(String);

impl HeaderNameIR {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for HeaderNameIR {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for HeaderNameIR {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl From<HeaderName> for HeaderNameIR {
    fn from(value: HeaderName) -> Self {
        // `HeaderName` is already validated and lowercase.
        Self(value.as_str().to_lowercase())
    }
}

/// Parses and lowercases a header name, rejecting anything outside the RFC 9110
/// `token` grammar (including an empty name).
impl FromStr for HeaderNameIR {
    type Err = HeaderNameError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        HeaderName::from_bytes(s.as_bytes())
            .map(Self::from)
            .map_err(|e| e.into())
    }
}

impl From<HeaderNameIR> for HeaderName {
    fn from(value: HeaderNameIR) -> Self {
        HeaderName::from_bytes(value.0.as_bytes())
            .expect("HeaderNameIR only holds names validated by http::HeaderName")
    }
}

impl Serialize for HeaderNameIR {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for HeaderNameIR {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = String::deserialize(deserializer)?;
        name.parse().map_err(|_| {
            de::Error::invalid_value(Unexpected::Str(&name), &"an RFC 9110 header field name")
        })
    }
}

impl PartialEq<str> for HeaderNameIR {
    fn eq(&self, other: &str) -> bool {
        self.0 == other
    }
}

impl PartialEq<&str> for HeaderNameIR {
    fn eq(&self, other: &&str) -> bool {
        self.0 == *other
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use proptest::prelude::*;

    use super::*;

    pub(crate) fn header_name_strategy() -> impl Strategy<Value = HeaderNameIR> {
        "[A-Za-z0-9!#$%&'*+.^_`|~-]{1,64}"
            .prop_map(|s| HeaderNameIR::from(HeaderName::from_bytes(s.as_bytes()).unwrap()))
    }

    #[test]
    fn lowercases_ascii_letters() {
        let name =
            HeaderNameIR::from(HeaderName::from_bytes("X-CuStOm-HeAdEr".as_bytes()).unwrap());

        assert_eq!(name, "x-custom-header");
    }

    #[test]
    fn converts_from_http_header_name() {
        let http_name = HeaderName::from_bytes(b"X-Custom").unwrap();

        let name = HeaderNameIR::from(http_name);

        assert_eq!(name, "x-custom");
    }

    #[test]
    fn converts_into_http_header_name() {
        let name = HeaderNameIR::from(HeaderName::from_bytes("X-Test".as_bytes()).unwrap());

        let http_name = HeaderName::from(name);

        assert_eq!(http_name, HeaderName::from_static("x-test"));
    }

    #[test]
    fn serializes_as_a_plain_string() {
        let name = HeaderNameIR::from(HeaderName::from_bytes("X-Test".as_bytes()).unwrap());

        assert_eq!(ron::to_string(&name).unwrap(), r#""x-test""#);
    }

    #[test]
    fn deserialization_normalizes_ascii_case() {
        let name: HeaderNameIR = ron::from_str(r#""X-TEST""#).unwrap();

        assert_eq!(name, "x-test");
    }

    #[test]
    fn deserialization_rejects_invalid_names() {
        assert!(ron::from_str::<HeaderNameIR>(r#""""#).is_err());
        assert!(ron::from_str::<HeaderNameIR>(r#""x test""#).is_err());
    }

    proptest! {
        #[test]
        fn name_round_trips_through_ron(name in header_name_strategy()) {
            let serialized = ron::to_string(&name).unwrap();
            let deserialized: HeaderNameIR = ron::from_str(&serialized).unwrap();

            prop_assert_eq!(deserialized, name);
        }
    }
}
