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

/// A2 decision lifecycle. Separate from ordinary record status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecisionStatus {
    Proposed,
    UnderReview,
    Accepted,
    Rejected,
    Deprecated,
    Superseded,
}

impl DecisionStatus {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim() {
            "Proposed" | "proposed" => Some(Self::Proposed),
            "UnderReview" | "under_review" | "Under review" => Some(Self::UnderReview),
            "Accepted" | "accepted" => Some(Self::Accepted),
            "Rejected" | "rejected" => Some(Self::Rejected),
            "Deprecated" | "deprecated" => Some(Self::Deprecated),
            "Superseded" | "superseded" => Some(Self::Superseded),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Proposed => "Proposed",
            Self::UnderReview => "UnderReview",
            Self::Accepted => "Accepted",
            Self::Rejected => "Rejected",
            Self::Deprecated => "Deprecated",
            Self::Superseded => "Superseded",
        }
    }

    pub fn can_transition(self, to: Self) -> bool {
        matches!(
            (self, to),
            (Self::Proposed, Self::UnderReview)
                | (Self::UnderReview, Self::Accepted)
                | (Self::UnderReview, Self::Rejected)
                | (Self::Accepted, Self::Superseded)
                | (Self::Accepted, Self::Deprecated)
        )
    }
}

/// A2 task lifecycle. Implemented is not Verified.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Proposed,
    Planned,
    Ready,
    InProgress,
    Blocked,
    Implemented,
    Verified,
    Completed,
    Cancelled,
}

impl TaskStatus {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim() {
            "Proposed" | "proposed" => Some(Self::Proposed),
            "Planned" | "planned" => Some(Self::Planned),
            "Ready" | "ready" => Some(Self::Ready),
            "InProgress" | "in_progress" | "In progress" => Some(Self::InProgress),
            "Blocked" | "blocked" => Some(Self::Blocked),
            "Implemented" | "implemented" => Some(Self::Implemented),
            "Verified" | "verified" => Some(Self::Verified),
            "Completed" | "completed" => Some(Self::Completed),
            "Cancelled" | "cancelled" | "Canceled" => Some(Self::Cancelled),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Proposed => "Proposed",
            Self::Planned => "Planned",
            Self::Ready => "Ready",
            Self::InProgress => "InProgress",
            Self::Blocked => "Blocked",
            Self::Implemented => "Implemented",
            Self::Verified => "Verified",
            Self::Completed => "Completed",
            Self::Cancelled => "Cancelled",
        }
    }

    pub fn can_transition(self, to: Self) -> bool {
        if self == to {
            return true;
        }
        matches!(
            (self, to),
            (Self::Proposed, Self::Planned)
                | (Self::Proposed, Self::Cancelled)
                | (Self::Planned, Self::Ready)
                | (Self::Planned, Self::Cancelled)
                | (Self::Ready, Self::InProgress)
                | (Self::Ready, Self::Blocked)
                | (Self::Ready, Self::Cancelled)
                | (Self::InProgress, Self::Blocked)
                | (Self::InProgress, Self::Implemented)
                | (Self::InProgress, Self::Cancelled)
                | (Self::Blocked, Self::Ready)
                | (Self::Blocked, Self::InProgress)
                | (Self::Blocked, Self::Cancelled)
                | (Self::Implemented, Self::Verified)
                | (Self::Implemented, Self::InProgress)
                | (Self::Verified, Self::Completed)
                | (Self::Verified, Self::InProgress)
                | (Self::Completed, Self::InProgress)
        )
    }
}

/// Challenge intensity. Stored in machine config, not project Markdown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "PascalCase")]
pub enum ChallengeMode {
    Passive,
    #[default]
    Balanced,
    Architect,
}

impl ChallengeMode {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim() {
            "Passive" | "passive" => Some(Self::Passive),
            "Balanced" | "balanced" => Some(Self::Balanced),
            "Architect" | "architect" => Some(Self::Architect),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decision_lifecycle_allows_only_listed_transitions() {
        assert!(DecisionStatus::Proposed.can_transition(DecisionStatus::UnderReview));
        assert!(DecisionStatus::UnderReview.can_transition(DecisionStatus::Accepted));
        assert!(!DecisionStatus::Proposed.can_transition(DecisionStatus::Accepted));
        assert!(!DecisionStatus::Rejected.can_transition(DecisionStatus::Accepted));
    }

    #[test]
    fn implemented_is_not_verified() {
        assert!(TaskStatus::Implemented.can_transition(TaskStatus::Verified));
        assert!(!TaskStatus::Ready.can_transition(TaskStatus::Verified));
        assert!(!TaskStatus::Implemented.can_transition(TaskStatus::Completed));
    }
}
