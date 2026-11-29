use bytes::Bytes;
use serde::{Deserialize, Serialize};
use thiserror::Error;
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Clone, Hash)]
pub struct Id(Bytes);

#[derive(Debug, Error)]
pub enum IdParsingError {}

impl Id {
    fn parse(b: Bytes) -> Result<Self, IdParsingError> {
        todo!()
    }
}
