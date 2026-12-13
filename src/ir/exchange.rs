use super::{FinalRequest, FinalResponse};
use crate::ir::Id;
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct Exchange {
    pub request: FinalRequest,
    pub response: FinalResponse,
    id: Id,
}
impl Exchange {
    pub fn new(request: FinalRequest, response: FinalResponse, id: Id) -> Self {
        Self {
            request,
            response,
            id,
        }
    }
}

impl Exchange {
    pub fn give_id(&self) -> &Id {
        &self.id
    }
}

#[cfg(test)]
impl Exchange {
    /// A minimal GET exchange with empty bodies, carrying the given headers.
    pub(crate) fn with_headers(
        id: &str,
        request_headers: super::HeadersIR,
        response_headers: super::HeadersIR,
    ) -> Self {
        use super::{
            ERMRequestParts, ERMResponseParts, MethodIR, TextOrBytes, UriIR, UrlIR, VersionIR,
        };

        let request = FinalRequest {
            parts: ERMRequestParts {
                method: MethodIR::Get,
                version: VersionIR::Http11,
                headers: request_headers,
                uri: UriIR::parse("/path").unwrap(),
            },
            body: TextOrBytes::Text(String::new()),
            delay: std::time::Duration::ZERO,
        };
        let response = FinalResponse {
            parts: ERMResponseParts {
                url: "http://upstream.test/path".parse::<UrlIR>().unwrap(),
                version: VersionIR::Http11,
                headers: response_headers,
                status: http::StatusCode::OK.into(),
            },
            body: vec![],
        };
        Self::new(request, response, Id(TextOrBytes::Text(id.to_owned())))
    }
}
