use std::fmt::Display;

use serde::{Deserialize, Serialize};

use super::TextOrBytes;
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Clone, Hash)]
pub struct Id(pub TextOrBytes);

impl Id {
    pub fn slice(&self) -> &[u8] {
        self.0.as_ref()
    }
}

impl Display for Id {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:#?}", self.0)
    }
}
