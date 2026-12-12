use bytes::Bytes;
use serde::{Deserialize, Serialize};

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Clone, Hash)]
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

impl From<Vec<u8>> for TextOrBytes {
    fn from(value: Vec<u8>) -> Self {
        if let Ok(s) = str::from_utf8(&value) {
            Self::Text(s.to_owned())
        } else {
            Self::Bytes(Bytes::from_owner(value))
        }
    }
}

impl AsRef<[u8]> for TextOrBytes {
    fn as_ref(&self) -> &[u8] {
        match self {
            TextOrBytes::Text(t) => t.as_bytes(),
            TextOrBytes::Bytes(b) => b,
        }
    }
}
