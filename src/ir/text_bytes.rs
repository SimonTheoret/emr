use bytes::Bytes;
use serde::{Deserialize, Serialize};

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Clone)]
pub enum TextOrBytes {
    Text(String),
    Bytes(Bytes),
}

impl From<Bytes> for TextOrBytes {
    fn from(value: Bytes) -> Self {
        if let Ok(s) = str::from_utf8(&value) {
            Self::Text(s.to_owned())
        } else {
            Self::Bytes(value)
        }
    }
}
impl From<String> for TextOrBytes {
    fn from(value: String) -> Self {
        Self::Text(value)
    }
}

impl From<TextOrBytes> for Bytes {
    fn from(value: TextOrBytes) -> Self {
        match value {
            TextOrBytes::Bytes(b) => b,
            TextOrBytes::Text(t) => Bytes::from(t),
        }
    }
}
