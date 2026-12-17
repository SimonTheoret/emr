use http::Method;
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
pub enum MethodIR {
    Options,
    Get,
    Post,
    Put,
    Delete,
    Head,
    Trace,
    Connect,
    Patch,
    Query,
    Extension(ExtensionMethodIR),
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ExtensionMethodIR(String);

#[derive(Debug, Error, PartialEq, Eq)]
pub enum InvalidExtensionMethod {
    #[error("{0:?} is not a valid HTTP method token")]
    NotAToken(String),
    #[error(
        "{0:?} is not an extension method: OPTIONS, GET, POST, PUT, DELETE, HEAD, TRACE, CONNECT, PATCH and QUERY have their own variants"
    )]
    NamedMethod(String),
}

impl TryFrom<String> for ExtensionMethodIR {
    type Error = InvalidExtensionMethod;

    fn try_from(token: String) -> Result<Self, Self::Error> {
        match Method::from_bytes(token.as_bytes()).map(MethodIR::from) {
            Ok(MethodIR::Extension(method)) => Ok(method),
            Ok(_) => Err(InvalidExtensionMethod::NamedMethod(token)),
            Err(_) => Err(InvalidExtensionMethod::NotAToken(token)),
        }
    }
}

impl From<ExtensionMethodIR> for String {
    fn from(method: ExtensionMethodIR) -> Self {
        method.0
    }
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
            Self::Extension(ExtensionMethodIR(value.as_str().to_owned()))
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
            MethodIR::Extension(ExtensionMethodIR(token)) => Method::from_bytes(token.as_bytes())
                .expect("ExtensionMethodIR holds a token that Method::from_bytes accepted"),
        }
    }
}

#[cfg(test)]
mod tests {
    use http::Method;

    use super::{ExtensionMethodIR, InvalidExtensionMethod, MethodIR};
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
    fn deserialization_accepts_only_valid_method_tokens() {
        let parsed: MethodIR = ron::from_str(r#"Extension("PROPFIND")"#).unwrap();

        assert_eq!(Method::from(parsed).as_str(), "PROPFIND");
        assert!(ron::from_str::<MethodIR>(r#"Extension("")"#).is_err());
        assert!(ron::from_str::<MethodIR>(r#"Extension("PROP FIND")"#).is_err());
        assert_eq!(
            ExtensionMethodIR::try_from("PROP FIND".to_owned()),
            Err(InvalidExtensionMethod::NotAToken("PROP FIND".to_owned()))
        );
    }

    #[test]
    fn deserialization_rejects_a_named_method_spelled_as_an_extension() {
        assert!(ron::from_str::<MethodIR>(r#"Extension("GET")"#).is_err());
        assert!(ron::from_str::<MethodIR>(r#"Extension("QUERY")"#).is_err());
        assert_eq!(
            ExtensionMethodIR::try_from("GET".to_owned()),
            Err(InvalidExtensionMethod::NamedMethod("GET".to_owned()))
        );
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
