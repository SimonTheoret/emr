use bytes::Bytes;
use http::{HeaderMap, HeaderName, HeaderValue};
use serde::{Deserialize, Serialize};

use super::{HeaderNameIR, HeaderValueIR};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct HeadersIR(pub Vec<(HeaderNameIR, HeaderValueIR)>);

impl From<HeaderMap> for HeadersIR {
    fn from(value: HeaderMap) -> Self {
        let mut headers = Vec::with_capacity(1 << 5);
        let mut last_name: Option<HeaderName> = None;

        for (name, value) in value {
            let name = if let Some(name) = name {
                last_name = Some(name.clone());
                name
            } else {
                last_name
                    .clone()
                    .expect("HeaderMap values after the first have a preceding name")
            };
            headers.push((name.into(), HeaderValueIR::from(Bytes::from_owner(value))));
        }

        Self(headers)
    }
}

impl From<HeadersIR> for HeaderMap {
    fn from(value: HeadersIR) -> Self {
        let mut map = Self::with_capacity(1 << 5);

        for (name, value) in value.0 {
            let name_bytes: Bytes = name.into();
            let name = HeaderName::from_bytes(&name_bytes).unwrap();
            let value = HeaderValue::from_bytes(&Bytes::from(value)).unwrap();
            map.append(name, value);
        }

        map
    }
}
