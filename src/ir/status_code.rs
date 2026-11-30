use std::num::NonZeroU16;

use http::StatusCode;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct StatusCodeIR(pub NonZeroU16);

impl From<StatusCode> for StatusCodeIR {
    fn from(value: StatusCode) -> Self {
        StatusCodeIR(NonZeroU16::new(value.as_u16()).unwrap())
    }
}

impl From<StatusCodeIR> for StatusCode {
    fn from(value: StatusCodeIR) -> Self {
        StatusCode::from_u16(u16::from(value.0)).unwrap()
    }
}
