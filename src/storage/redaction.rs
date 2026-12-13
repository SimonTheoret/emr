use crate::ir::{Exchange, HeaderNameIR};

/// What to leave out of an exchange before it is written to disk.
///
/// Everything here is chosen by the user: erm never guesses which parts of an
/// exchange are sensitive. Redaction only affects what is recorded; the request
/// is still forwarded upstream untouched.
#[derive(Debug)]
pub struct Redactions {
    /// Header names dropped from both the request and the response.
    headers: Vec<HeaderNameIR>,
}

impl Redactions {
    pub fn new(headers: Vec<HeaderNameIR>) -> Self {
        Self { headers }
    }

    pub fn apply(&self, exchange: &mut Exchange) {
        for headers in [
            &mut exchange.request.parts.headers,
            &mut exchange.response.parts.headers,
        ] {
            for name in &self.headers {
                headers.0.remove(name);
            }
        }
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
        let redactions = Redactions::new(vec![
            "X-Api-Key".parse().unwrap(),
            "set-cookie".parse().unwrap(),
        ]);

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
}
