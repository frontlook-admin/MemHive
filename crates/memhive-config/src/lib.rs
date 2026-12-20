//! Global settings, project registry, and path configuration.

mod paths;
mod registry;
mod settings;

pub use paths::{config_dir, config_file, default_registry_path};
pub use registry::{ProjectRecord, ProjectRegistry, ResolveQuery};
pub use settings::Settings;
