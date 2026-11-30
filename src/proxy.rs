use http::{HeaderMap, HeaderName};

use crate::ir::{UriIR, UrlIR};

const HOP_BY_HOP_HEADERS: &[&str] = &[
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "proxy-connection",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
];

/// Prefix an incoming origin-form path with the destination's base path.
pub(crate) fn upstream_url(destination: &UrlIR, uri: &UriIR) -> UrlIR {
    dbg!(uri);
    let mut upstream: UrlIR = destination.clone();
    let mut path: String = destination.path().trim_end_matches('/').to_owned();
    path.push_str(uri.path());
    upstream.set_path(&path);
    upstream.set_query(uri.query());
    upstream
}

pub(crate) fn sanitize_headers(headers: &mut HeaderMap) {
    let connection_headers: Vec<HeaderName> = headers
        .get_all("connection")
        .iter()
        .flat_map(|value| value.as_bytes().split(|byte| *byte == b','))
        .filter_map(|name| {
            let name = trim_ascii_whitespace(name);
            HeaderName::from_bytes(name).ok()
        })
        .collect();

    for name in connection_headers {
        headers.remove(name);
    }
    for name in HOP_BY_HOP_HEADERS {
        headers.remove(*name);
    }

    headers.remove("host");
    headers.remove("content-length");
}

fn trim_ascii_whitespace(mut value: &[u8]) -> &[u8] {
    while value.first().is_some_and(u8::is_ascii_whitespace) {
        value = &value[1..];
    }
    while value.last().is_some_and(u8::is_ascii_whitespace) {
        value = &value[..value.len() - 1];
    }
    value
}
