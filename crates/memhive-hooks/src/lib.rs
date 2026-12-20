//! Lifecycle event processing. Hooks never persist accepted decisions on their own.

use memhive_capture::{classify, CaptureCandidate};
use memhive_config::{default_registry_path, ProjectRegistry, ResolveQuery, Settings};
use memhive_core::Result;
use memhive_storage::authorised_join;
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
            let context = resume_context().ok();
            let mut action = "retrieve-current-context".to_string();
            if let Some(text) = request.text.as_deref() {
                if let Ok(challenge) = challenge_context(text) {
                    action = format!("{action}; {challenge}");
                }
            }
            (action, context)
        }
        LifecycleEvent::TaskCompleted | LifecycleEvent::SessionEnd => {
            let classified = request.text.as_deref().map(classify);
            let handover = handover_context().ok();
            (
                "propose-knowledge-update".to_string(),
                classified.map(render_candidate).or(handover),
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

fn resolve_active() -> Result<(Settings, memhive_config::ProjectRecord, std::path::PathBuf)> {
    let settings = Settings::load()?;
    let registry = ProjectRegistry::load(&default_registry_path(&settings.knowledge_root))?;
    let cwd = std::env::current_dir()?;
    let project = registry
        .resolve(&ResolveQuery {
            project_id: None,
            workspace: Some(cwd),
            git_identity: None,
            alias: None,
        })?
        .clone();
    let dir = authorised_join(&settings.knowledge_root, &project.knowledge_path)?;
    Ok((settings, project, dir))
}

fn resume_context() -> Result<String> {
    let (settings, project, dir) = resolve_active()?;
    memhive_planning::resume(
        &settings.knowledge_root,
        project.id.as_str(),
        &dir,
        &project.workspace,
    )
}

fn handover_context() -> Result<String> {
    let (_, project, dir) = resolve_active()?;
    memhive_planning::handover(&dir, &project.workspace)
}

fn challenge_context(text: &str) -> Result<String> {
    let (settings, _, dir) = resolve_active()?;
    let result = memhive_decisions::challenge(&dir, text, settings.challenge_mode, false)?;
    Ok(format!("{:?}: {}", result.class, result.summary))
}
