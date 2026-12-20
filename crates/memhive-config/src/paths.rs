use memhive_core::{MemHiveError, Result};
use std::path::PathBuf;

/// Machine-specific MemHive configuration directory.
///
/// `MEMHIVE_CONFIG` overrides the file path for tests and isolated setups.
pub fn config_dir() -> Result<PathBuf> {
    if let Ok(path) = std::env::var("MEMHIVE_CONFIG") {
        let file = PathBuf::from(path);
        return file
            .parent()
            .map(PathBuf::from)
            .ok_or_else(|| MemHiveError::msg("MEMHIVE_CONFIG must include a parent directory"));
    }
    dirs::config_dir()
        .map(|dir| dir.join("memhive"))
        .ok_or_else(|| MemHiveError::msg("could not resolve the user configuration directory"))
}

pub fn config_file() -> Result<PathBuf> {
    if let Ok(path) = std::env::var("MEMHIVE_CONFIG") {
        return Ok(PathBuf::from(path));
    }
    Ok(config_dir()?.join("memhive.toml"))
}

pub fn default_registry_path(knowledge_root: &std::path::Path) -> PathBuf {
    knowledge_root.join(".memhive").join("registry.json")
}
