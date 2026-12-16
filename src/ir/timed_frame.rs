use std::time::Duration;

use super::TextOrBytes;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct TimedFrame {
    /// The content of the frame.
    pub content: TextOrBytes,
    /// Time since the previous frame or, for the first frame, the response headers.
    pub tslf: Duration,
}
