![MemHive — Persistent Engineering Memory](assets/branding/memhive-banner.png)

# MemHive

One Hive. Every Project. Persistent Memory.

MemHive is open-source software licensed under the [MIT License](LICENSE).

MemHive stores authoritative project knowledge as Markdown in a user-selected directory, versions that knowledge with Git, and retrieves a small relevant subset through a disposable SQLite FTS5 index.

## Names

| Interface | Name |
| --- | --- |
| Product | MemHive |
| CLI | `memhive` |
| MCP server | `miv` |
| Agent skill | `miv` |
| Config | `memhive.toml` |

## Requirements

- Rust stable
- Git
- Windows for the first supported platform

`fastsh` is optional. MemHive uses the native executor when `fastsh` is unavailable.

## Build

```powershell
cargo build --workspace
```

The executable is `target\debug\memhive.exe`.

## Setup

```powershell
memhive setup --root "D:\Knowledge Root" --non-interactive
memhive register "D:\Projects\Example"
memhive projects
memhive doctor
```

Machine-specific settings are stored in the user configuration directory, not in the knowledge Git repository. `MEMHIVE_CONFIG` can override the settings file path.

Setup is safe to rerun. Existing Markdown is not overwritten.

## Implemented commands

```text
memhive setup
memhive register <workspace>
memhive projects
memhive current
memhive search <query>
memhive capture <text>
memhive audit
memhive compact --dry-run
memhive compact --apply --review
memhive validate --all
memhive index rebuild
memhive git status
memhive git commit
memhive doctor
memhive mcp serve
memhive hooks handle --event SessionStart
memhive uninstall
memhive resume
memhive why <query>
memhive challenge <proposal>
memhive progress
memhive handover
memhive document ingest <path>
memhive document inspect <path>
memhive document analyse <path>
memhive document compare <left> <right>
memhive document status
memhive decision transition <id> <status>
memhive decision successor <previous> <successor> --file <path>
memhive task transition <id> <status>
memhive lessons [query]
memhive preferences
```

`memhive compact` without `--dry-run` or `--apply --review` returns an explicit error.

`memhive uninstall` removes machine configuration only. It does not delete the knowledge root.

## Authority

Markdown is the source of truth. SQLite indexes, graphs, extraction caches, and search results are disposable. Retrieval ranking does not grant acceptance. Capture, challenge, and document ingest create proposals or drafts, never accepted decisions.

## Documentation

- [Architecture](docs/architecture/overview.md)
- [Development](docs/development/README.md)
- [Security](docs/security/README.md)
- [Deployment](docs/deployment/README.md)

## License

MIT. See [LICENSE](LICENSE).
