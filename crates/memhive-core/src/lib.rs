//! Shared MemHive domain types.

mod error;
mod identity;
mod status;

pub use error::{MemHiveError, Result};
pub use identity::ProjectId;
pub use status::{ChallengeMode, DecisionStatus, RecordStatus, TaskStatus};

/// Product and interface names. Do not rename these independently.
pub const PRODUCT_NAME: &str = "MemHive";
pub const CLI_NAME: &str = "memhive";
pub const MCP_SERVER_NAME: &str = "miv";
pub const SKILL_NAME: &str = "miv";
