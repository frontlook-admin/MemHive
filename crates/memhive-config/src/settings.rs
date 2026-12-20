use crate::paths::config_file;
use memhive_core::{ChallengeMode, MemHiveError, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// User-selected MemHive settings. Knowledge root is never hardcoded.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Settings {
    pub knowledge_root: PathBuf,
    pub git_versioning: bool,
    pub automatic_capture: bool,
    pub index_sync: bool,
    pub compaction: bool,
    pub semantic_search: bool,
    pub fastsh: bool,
    pub mcp: bool,
    pub skill: bool,
    pub hooks: bool,
    #[serde(default)]
    pub challenge_mode: ChallengeMode,
}

impl Settings {
    pub fn new(knowledge_root: PathBuf) -> Self {
        Self {
            knowledge_root,
            git_versioning: true,
            automatic_capture: false,
            index_sync: true,
            compaction: false,
            semantic_search: false,
            fastsh: true,
            mcp: true,
            skill: true,
            hooks: false,
            challenge_mode: ChallengeMode::Balanced,
        }
    }

    pub fn load() -> Result<Self> {
        Self::load_from(&config_file()?)
    }

    pub fn load_from(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Err(MemHiveError::NotConfigured);
        }
        let text = fs::read_to_string(path)?;
        toml::from_str(&text)
            .map_err(|err| MemHiveError::msg(format!("invalid memhive.toml: {err}")))
    }

    pub fn save(&self) -> Result<()> {
        self.save_to(&config_file()?)
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let text = toml::to_string_pretty(self)
            .map_err(|err| MemHiveError::msg(format!("could not encode memhive.toml: {err}")))?;
        fs::write(path, text)?;
        Ok(())
    }
}
