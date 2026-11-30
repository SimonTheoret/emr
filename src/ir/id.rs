use bytes::Bytes;
use serde::{Deserialize, Serialize};
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Clone, Hash)]
pub struct Id(pub Bytes);

impl Id {
    pub fn slice(&self) -> &[u8] {
        &self.0.as_ref()
    }
}
