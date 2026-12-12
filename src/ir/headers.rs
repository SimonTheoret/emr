use std::collections::BTreeMap;

use bytes::Bytes;
use http::{HeaderMap, HeaderName, HeaderValue};
use serde::{Deserialize, Serialize};

use super::{HeaderNameIR, HeaderValueIR};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct HeadersIR(pub BTreeMap<HeaderNameIR, Vec<HeaderValueIR>>);

impl From<HeaderMap> for HeadersIR {
    fn from(value: HeaderMap) -> Self {
        let headers = value
            .keys()
            .map(|name| {
                let values = value
                    .get_all(name)
                    .iter()
                    .map(|v| HeaderValueIR::from(Bytes::from_owner(v.clone())))
                    .collect();
                (HeaderNameIR::from(name.clone()), values)
            })
            .collect();

        Self(headers)
    }
}

impl From<HeadersIR> for HeaderMap {
    fn from(value: HeadersIR) -> Self {
        let mut map = Self::with_capacity(value.0.len());

        for (name, values) in value.0 {
            let name_bytes: Bytes = name.into();
            let name = HeaderName::from_bytes(&name_bytes)
                .expect("could not convert convert HeaderName form bytes");
            for value in values {
                let value = HeaderValue::from_bytes(&Bytes::from(value)).unwrap();
                map.append(name.clone(), value);
            }
        }

        map
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_headers_round_trip_in_order() {
        let mut original = HeaderMap::new();
        original.append("set-cookie", HeaderValue::from_static("a=1"));
        original.append("set-cookie", HeaderValue::from_static("b=2"));
        original.append("content-type", HeaderValue::from_static("text/plain"));

        let ir = HeadersIR::from(original.clone());
        let set_cookie = &ir.0[&HeaderNameIR::from(Bytes::from_static(b"set-cookie"))];
        assert_eq!(set_cookie.len(), 2);

        let restored = HeaderMap::from(ir);
        let cookies: Vec<_> = restored.get_all("set-cookie").iter().collect();
        assert_eq!(cookies, ["a=1", "b=2"]);
        assert_eq!(restored, original);
    }
}
