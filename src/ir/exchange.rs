use super::{FinalRequest, FinalResponse};
use crate::ir::Id;
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct Exchange {
    pub req: FinalRequest,
    pub rep: FinalResponse,
    id: Id,
}
impl Exchange {
    pub fn new(req: FinalRequest, rep: FinalResponse, id: Id) -> Self {
        Self { req, rep, id }
    }
}

impl Exchange {
    pub fn give_id(&self) -> &Id {
        &self.id
    }
}
