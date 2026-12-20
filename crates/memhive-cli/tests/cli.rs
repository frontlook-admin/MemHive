use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn memhive() -> Command {
    Command::new(env!("CARGO_BIN_EXE_memhive"))
}

#[test]
fn setup_register_search_and_validate() {
    let temp = tempfile::tempdir().unwrap();
    let config = temp.path().join("memhive.toml");
    let root = temp.path().join("Knowledge Root");
    let workspace = temp.path().join("Example Project");
    fs::create_dir_all(&workspace).unwrap();

    let setup = memhive()
        .env("MEMHIVE_CONFIG", &config)
        .args([
            "setup",
            "--root",
            root.to_str().unwrap(),
            "--non-interactive",
        ])
        .output()
        .unwrap();
    assert!(
        setup.status.success(),
        "{}",
        String::from_utf8_lossy(&setup.stderr)
    );
    assert!(root.join("projects").exists());
    assert!(root.join(".memhive").join("index.db").exists());

    let register = memhive()
        .env("MEMHIVE_CONFIG", &config)
        .args(["register", workspace.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        register.status.success(),
        "{}",
        String::from_utf8_lossy(&register.stderr)
    );

    let projects = memhive()
        .env("MEMHIVE_CONFIG", &config)
        .arg("projects")
        .output()
        .unwrap();
    let listing = String::from_utf8_lossy(&projects.stdout);
    assert!(listing.contains("Example Project"));

    let project_id = listing.split_whitespace().next().unwrap().to_string();
    let record = root
        .join("projects")
        .join(&project_id)
        .join("decisions")
        .join("auth.md");
    fs::write(
        &record,
        "# Auth\n\nStatus: Accepted\n\nUse isolated sessions.\n",
    )
    .unwrap();

    let rebuild = memhive()
        .env("MEMHIVE_CONFIG", &config)
        .args(["index", "rebuild"])
        .output()
        .unwrap();
    assert!(rebuild.status.success());

    let search = memhive()
        .env("MEMHIVE_CONFIG", &config)
        .current_dir(&workspace)
        .args(["search", "isolated"])
        .output()
        .unwrap();
    assert!(
        search.status.success(),
        "{}",
        String::from_utf8_lossy(&search.stderr)
    );
    let hits = String::from_utf8_lossy(&search.stdout);
    assert!(hits.contains("auth.md"));

    let validate = memhive()
        .env("MEMHIVE_CONFIG", &config)
        .args(["validate", "--all"])
        .output()
        .unwrap();
    assert!(
        validate.status.success(),
        "{}",
        String::from_utf8_lossy(&validate.stderr)
    );
}

#[test]
fn compact_without_dry_run_is_rejected() {
    let output = memhive().args(["compact"]).output().unwrap();
    assert!(!output.status.success());
}

#[test]
fn unknown_project_is_not_inferred_from_name() {
    let temp = tempfile::tempdir().unwrap();
    let config = temp.path().join("memhive.toml");
    let root = temp.path().join("root");
    memhive()
        .env("MEMHIVE_CONFIG", &config)
        .args([
            "setup",
            "--root",
            root.to_str().unwrap(),
            "--non-interactive",
        ])
        .output()
        .unwrap();
    let search = memhive()
        .env("MEMHIVE_CONFIG", &config)
        .current_dir(temp.path())
        .args(["search", "anything"])
        .output()
        .unwrap();
    assert!(!search.status.success());
    let stderr = String::from_utf8_lossy(&search.stderr);
    assert!(stderr.contains("unknown project"));
}

#[allow(dead_code)]
fn _paths() -> PathBuf {
    PathBuf::from(".")
}
