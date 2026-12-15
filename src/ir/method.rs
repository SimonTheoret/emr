use http::Method;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
pub enum MethodIR {
    Options,
    #[default]
    Get,
    Post,
    Put,
    Delete,
    Head,
    Trace,
    Connect,
    Patch,
    Query,
}

impl From<Method> for MethodIR {
    fn from(value: Method) -> Self {
        if value == Method::GET {
            Self::Get
        } else if value == Method::OPTIONS {
            Self::Options
        } else if value == Method::POST {
            Self::Post
        } else if value == Method::PUT {
            Self::Put
        } else if value == Method::DELETE {
            Self::Delete
        } else if value == Method::HEAD {
            Self::Head
        } else if value == Method::TRACE {
            Self::Trace
        } else if value == Method::CONNECT {
            Self::Connect
        } else if value == Method::PATCH {
            Self::Patch
        } else if value == Method::QUERY {
            Self::Query
        } else {
            Self::default()
        }
    }
}

impl From<MethodIR> for Method {
    fn from(value: MethodIR) -> Self {
        match value {
            MethodIR::Options => Method::OPTIONS,
            MethodIR::Get => Method::GET,
            MethodIR::Post => Method::POST,
            MethodIR::Put => Method::PUT,
            MethodIR::Delete => Method::DELETE,
            MethodIR::Head => Method::HEAD,
            MethodIR::Trace => Method::TRACE,
            MethodIR::Connect => Method::CONNECT,
            MethodIR::Patch => Method::PATCH,
            MethodIR::Query => Method::QUERY,
        }
    }
}

#[cfg(test)]
mod tests {
    use http::Method;

    use super::MethodIR;
    use crate::ir::Exchange;

    fn round_trip_through_ron(token: &str) -> Result<(), String> {
        let method = Method::from_bytes(token.as_bytes()).unwrap();
        let stored = ron::to_string(&MethodIR::from(method.clone())).unwrap();
        let back = Method::from(ron::from_str::<MethodIR>(&stored).unwrap());
        if back == method {
            Ok(())
        } else {
            Err(format!("{token} -> {back}"))
        }
    }

    fn assert_round_trips(tokens: &[&str]) {
        let changed: Vec<String> = tokens
            .iter()
            .filter_map(|token| round_trip_through_ron(token).err())
            .collect();
        assert!(changed.is_empty(), "methods changed: {changed:?}");
    }

    #[test]
    fn standard_methods_round_trip_through_ron() {
        assert_round_trips(&[
            "OPTIONS", "GET", "POST", "PUT", "DELETE", "HEAD", "TRACE", "CONNECT", "PATCH", "QUERY",
        ]);
    }

    #[test]
    fn extension_methods_round_trip_through_ron() {
        assert_round_trips(&["PROPFIND", "MKCOL", "PURGE", "get"]);
    }

    #[test]
    fn extension_methods_are_stored_with_their_exact_token() {
        let method = Method::from_bytes(b"get").unwrap();

        let stored = ron::to_string(&MethodIR::from(method)).unwrap();

        assert_eq!(stored, r#"Extension("get")"#);
    }

    #[test]
    fn mock_recorded_with_a_unit_method_variant_still_parses() {
        let mock = r#"(
            request: (
                parts: (
                    method: Get,
                    version: Http11,
                    headers: ({}),
                    uri: "/x",
                ),
                body: Text(""),
                delay: (secs: 0, nanos: 0),
            ),
            response: (
                parts: (
                    url: ("http://127.0.0.1:5620/x"),
                    version: Http11,
                    headers: ({}),
                    status: (200),
                ),
                body: [],
            ),
            id: (Text("id-get")),
        )"#;

        let exchange: Exchange = ron::from_str(mock).unwrap();

        assert_eq!(Method::from(exchange.request.parts.method), Method::GET);
    }
}
