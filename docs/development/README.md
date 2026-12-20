# Development

```powershell
cargo fmt --all -- --check
cargo check --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Use a temporary knowledge root and `MEMHIVE_CONFIG` when exercising the CLI so the developer machine configuration stays unchanged.

Unimplemented apply paths must return an explicit error. Do not report success for a failed Git, validation, or setup operation.
