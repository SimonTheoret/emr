use super::{ERMResponseParts, TimedFrame};

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct FinalResponse {
    pub parts: ERMResponseParts,
    pub body: Vec<TimedFrame>,
}
