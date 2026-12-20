//! Lifecycle event processing. Hooks never persist accepted decisions on their own.

use memhive_capture::{classify, CaptureCandidate};
use memhive_core::Result;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub enum LifecycleEvent {
    SessionStart,
    TaskStart,
    TaskCompleted,
    SessionEnd,
    FilesChanged,
    KnowledgeUpdated,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HookRequest {
    pub event: LifecycleEvent,
    pub text: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HookResponse {
    pub event: LifecycleEvent,
    pub action: String,
    pub candidate: Option<String>,
}

pub fn handle(request: HookRequest) -> Result<HookResponse> {
    let (action, candidate) = match request.event {
        LifecycleEvent::SessionStart | LifecycleEvent::TaskStart => {
            ("retrieve-current-context".to_string(), None)
        }
        LifecycleEvent::TaskCompleted | LifecycleEvent::SessionEnd => {
            let classified = request.text.as_deref().map(classify);
            (
                "propose-knowledge-update".to_string(),
                classified.map(render_candidate),
            )
        }
        LifecycleEvent::FilesChanged | LifecycleEvent::KnowledgeUpdated => {
            ("validate-and-refresh-index".to_string(), None)
        }
    };
    Ok(HookResponse {
        event: request.event,
        action,
        candidate,
    })
}

fn render_candidate(candidate: CaptureCandidate) -> String {
    format!("{:?}: {}", candidate.kind, candidate.text)
}
