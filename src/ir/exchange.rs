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
