# Windows setup

```powershell
cargo build --release --workspace
.\target\release\memhive.exe setup
```

The setup command creates the knowledge root, optional Git repository, disposable index, and user configuration. It does not require administrator rights.
