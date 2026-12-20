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

Setup installs the `miv` skill into `~/.agents/skills/miv` and `~/.claude/skills/miv`, then merges the `miv` MCP server into detected local agents. Re-run `memhive install` after moving the binary. `memhive mcp config <client>` still prints a snippet for a manual merge. The [agent setup guide](integrations/mcp/README.md) covers Cursor, Codex, Gemini, Claude, GitHub Copilot, and Caveman.

## Implemented commands

```text
memhive setup
memhive install [--only <client>] [--dry-run] [--mcp] [--skill] [--hooks]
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
memhive mcp config <client> [--workspace <path>]
memhive hooks handle --event SessionStart
memhive uninstall
memhive resume
memhive why <query>
memhive challenge <proposal>
memhive progress
memhive handover
memhive document ingest <path> [--dry-run] [--recursive]
memhive document inspect <path>
memhive document analyse <path>
memhive document compare <left> [right]
memhive document status [document-id]
memhive decision transition <id> <status>
memhive decision successor <previous> <successor> --file <path>
memhive task transition <id> <status>
memhive lessons [query]
memhive preferences
```

`memhive compact` without `--dry-run` or `--apply --review` returns an explicit error.

`memhive uninstall` removes machine configuration and MemHive-owned skill, MCP, and hook entries. It does not delete the knowledge root.

## Authority

Markdown is the source of truth. SQLite indexes, graphs, extraction caches, and search results are disposable. Retrieval ranking does not grant acceptance. Capture, challenge, and document ingest create proposals or drafts, never accepted decisions.

A successor starts as Proposed. Move it to UnderReview and record `accepted_by`, `accepted_at` (YYYY-MM-DD), and `approval_evidence` before accepting it. Acceptance updates `CURRENT.md` and supersedes the predecessor.

Acceptance and deprecation update decision links in related planning records and add `pending_decision_reviews`. Review the affected plan or task, update its Markdown, and clear the resolved review entries. Existing task statuses preserve their history.

When a task moves to Verified, MemHive fingerprints its workspace inputs and evidence. Set `verification_inputs: [path/to/source, path/to/test]` to limit verification to specific workspace files. The default covers tracked and nonignored files in Git workspaces and regular files in other workspaces. Progress, requirement gaps, and handover flag changed or unrecorded verification. Reverify a Verified task after checking its evidence. Reopen a Completed task through InProgress before verifying it again.

Document ingest returns an ID used by `document status` to check the current source hash. Reingest a changed source to refresh its search entry. Pass one file to `document compare` to preview related project knowledge or two files to compare source hashes.

PDF extraction runs in a worker with a 15-second deadline and a 512 MiB memory limit on Windows and Linux.

## Documentation

- [Architecture](docs/architecture/overview.md)
- [Development](docs/development/README.md)
- [Security](docs/security/README.md)
- [Deployment](docs/deployment/README.md)

## License

MIT. See [LICENSE](LICENSE).
