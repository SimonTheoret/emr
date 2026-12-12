use bytes::Bytes;
use http::HeaderName;
use serde::{Deserialize, Serialize};

use super::TextOrBytes;

/// A lowercase representation of an HTTP header name.
#[derive(Clone, Debug, Serialize, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(from = "TextOrBytes")]
#[serde(into = "TextOrBytes")]
pub struct HeaderNameIR(TextOrBytes);

impl HeaderNameIR {
    pub fn new(bytes: Bytes) -> Self {
        Self(TextOrBytes::from(Bytes::copy_from_slice(
            &bytes.to_ascii_lowercase(),
        )))
    }
}

impl From<TextOrBytes> for HeaderNameIR {
    fn from(value: TextOrBytes) -> Self {
        match value {
            TextOrBytes::Bytes(b) => Self::new(b),
            TextOrBytes::Text(mut t) => {
                t.make_ascii_lowercase();
                Self(TextOrBytes::Text(t))
            }
        }
    }
}

impl From<HeaderNameIR> for TextOrBytes {
    fn from(val: HeaderNameIR) -> Self {
        val.0
    }
}

impl From<HeaderName> for HeaderNameIR {
    fn from(value: HeaderName) -> Self {
        Self(TextOrBytes::from(Bytes::from_owner(value)))
    }
}

impl From<Bytes> for HeaderNameIR {
    fn from(value: Bytes) -> Self {
        Self::new(value)
    }
}

impl From<HeaderNameIR> for Bytes {
    fn from(value: HeaderNameIR) -> Self {
        match value.0 {
            TextOrBytes::Bytes(b) => b,
            TextOrBytes::Text(t) => Bytes::from_owner(t),
        }
    }
}

impl PartialEq<Vec<u8>> for HeaderNameIR {
    fn eq(&self, other: &Vec<u8>) -> bool {
        self.0.as_ref() == other
    }
}

impl PartialEq<Bytes> for HeaderNameIR {
    fn eq(&self, other: &Bytes) -> bool {
        self.0.as_ref() == other
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use proptest::prelude::*;

    use super::*;

    pub(crate) fn header_name_strategy() -> impl Strategy<Value = HeaderNameIR> {
        prop::collection::vec(0_u8..=127, 0..64)
            .prop_map(Bytes::from)
            .prop_map(HeaderNameIR::new)
    }

    #[test]
    fn new_lowercases_ascii_letters() {
        let name = HeaderNameIR::new(Bytes::from_static(b"X-CuStOm-HeAdEr"));

        assert_eq!(name, Bytes::from_static(b"x-custom-header"));
    }

    #[test]
    fn new_accepts_an_empty_name() {
        let name = HeaderNameIR::new(Bytes::new());

        assert_eq!(name, Bytes::new());
    }

    #[test]
    fn new_leaves_non_ascii_bytes_unchanged() {
        let name = HeaderNameIR::new(Bytes::from_static(b"X-\x80\xff"));

        assert_eq!(name, Bytes::from_static(b"x-\x80\xff"));
    }

    #[test]
    fn converts_from_http_header_name() {
        let http_name = HeaderName::from_bytes(b"X-Custom").unwrap();

        let name = HeaderNameIR::from(http_name);

        assert_eq!(name, Bytes::from_static(b"x-custom"));
    }

    #[test]
    fn converts_from_bytes_and_normalizes_case() {
        let name = HeaderNameIR::from(Bytes::from_static(b"Content-TYPE"));

        assert_eq!(name, Bytes::from_static(b"content-type"));
    }

    #[test]
    fn converts_into_bytes_without_changing_content() {
        let name = HeaderNameIR::new(Bytes::from_static(b"X-Test"));

        let bytes = Bytes::from(name);

        assert_eq!(bytes, Bytes::from_static(b"x-test"));
    }

    #[test]
    fn compares_with_byte_vectors() {
        let name = HeaderNameIR::new(Bytes::from_static(b"X-Test"));

        assert_eq!(name, b"x-test".to_vec());
        assert_ne!(name, b"x-other".to_vec());
    }

    #[test]
    fn compares_with_bytes() {
        let name = HeaderNameIR::new(Bytes::from_static(b"X-Test"));

        assert_eq!(name, Bytes::from_static(b"x-test"));
        assert_ne!(name, Bytes::from_static(b"x-other"));
    }

    #[test]
    fn serialization_uses_the_normalized_text() {
        let name = HeaderNameIR::new(Bytes::from_static(b"X-Test"));

        let serialized = ron::to_string(&name).unwrap();
        let repr: TextOrBytes = ron::from_str(&serialized).unwrap();

        assert_eq!(repr, TextOrBytes::Text("x-test".to_owned()));
    }

    #[test]
    fn deserialization_normalizes_ascii_case() {
        for repr in [
            TextOrBytes::Text("X-TEST".to_owned()),
            TextOrBytes::Bytes(Bytes::from_static(b"X-TEST")),
        ] {
            let serialized = ron::to_string(&repr).unwrap();

            let name: HeaderNameIR = ron::from_str(&serialized).unwrap();

            assert_eq!(name, Bytes::from_static(b"x-test"));
        }
    }

    proptest! {
        #[test]
        fn normalized_ascii_name_round_trips_through_ron(name in header_name_strategy()) {
            let serialized = ron::to_string(&name).unwrap();
            let deserialized: HeaderNameIR = ron::from_str(&serialized).unwrap();

            prop_assert_eq!(deserialized, name);
        }
    }
}
