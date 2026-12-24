use http::{HeaderMap, HeaderName};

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

pub fn sanitize_headers(headers: &mut HeaderMap) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removes_connection_specific_headers_and_preserves_repeated_values() {
        let mut headers = HeaderMap::new();
        for (name, value) in [
            ("connection", "X-First ,  x-second"),
            ("connection", "x-third"),
            ("x-first", "1"),
            ("x-second", "2"),
            ("x-third", "3"),
            ("host", "upstream"),
            ("transfer-encoding", "chunked"),
            ("content-length", "0"),
            ("set-cookie", "a=1"),
            ("set-cookie", "b=2"),
        ] {
            headers.append(name, value.parse().unwrap());
        }

        sanitize_headers(&mut headers);
        assert_eq!(headers.len(), 2);
        let cookies: Vec<_> = headers.get_all("set-cookie").iter().collect();
        assert_eq!(cookies, ["a=1", "b=2"]);
    }
}
