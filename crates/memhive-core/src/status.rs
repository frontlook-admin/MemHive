use serde::{Deserialize, Serialize};

/// Record status. Ranking never grants acceptance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordStatus {
    Draft,
    Proposed,
    Accepted,
    PartiallyAccepted,
    Rejected,
    Superseded,
    Recorded,
}
