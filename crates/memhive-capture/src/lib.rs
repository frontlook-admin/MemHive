//! Knowledge candidate identification. Suggestions never become accepted decisions.

use memhive_core::RecordStatus;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CandidateKind {
    Observation,
    Proposal,
    Question,
    Discovery,
    Rejected,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureCandidate {
    pub kind: CandidateKind,
    pub status: RecordStatus,
    pub text: String,
}

/// Classify candidate text. The result is never `Accepted`.
pub fn classify(text: &str) -> CaptureCandidate {
    let lowered = text.to_ascii_lowercase();
    let kind = if lowered.contains("reject") {
        CandidateKind::Rejected
    } else if lowered.contains('?') || lowered.contains("unresolved") {
        CandidateKind::Question
    } else if lowered.contains("decid") || lowered.contains("propos") {
        CandidateKind::Proposal
    } else if lowered.contains("found") || lowered.contains("discover") {
        CandidateKind::Discovery
    } else {
        CandidateKind::Observation
    };
    let status = match kind {
        CandidateKind::Proposal => RecordStatus::Proposed,
        CandidateKind::Rejected => RecordStatus::Rejected,
        _ => RecordStatus::Draft,
    };
    CaptureCandidate {
        kind,
        status,
        text: text.trim().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_suggestion_is_not_accepted() {
        let candidate = classify("I propose using Redis for sessions.");
        assert_eq!(candidate.status, RecordStatus::Proposed);
        assert_ne!(candidate.status, RecordStatus::Accepted);
    }
}
