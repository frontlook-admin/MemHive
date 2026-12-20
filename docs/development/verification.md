# Verification

Date: 2026-12-20

Commands run from `G:\Repos\frontlook-admin\MemHive`:

```text
cargo fmt --all -- --check
cargo check --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Results:

- `cargo fmt --all -- --check`: exit 0
- `cargo check --workspace`: exit 0
- `cargo clippy --workspace --all-targets -- -D warnings`: no issues
- `cargo test --workspace`: 65 passed

The Windows CLI smoke test exercised recursive dry-run ingest, proposal-only ingest, and source status before and after a file change. On the same machine, nine warm debug CLI searches had a median of 94.5 ms with 100 active-project records and 93.7 ms after adding 2,000 unrelated records. Timings include process startup.

The follow-up Windows tests verified changed and deleted inputs, ignored Git output, approval-triggered plan updates, digital PDF extraction through the CLI, rejection of an over-limit worker allocation, and worker termination on timeout.

The official TypeScript MCP SDK 1.32.3 connected to `miv` over stdio, listed its 14 tools, and resumed a registered workspace. Local Codex CLI, Gemini CLI, Claude Code, and Copilot CLI recognized their `miv` configurations in isolated checks. Automated tests cover modern discovery, legacy initialization, Content-Length framing, and client config shapes. Desktop GUI sessions were outside these checks.

## Implemented

- Configurable knowledge root
- Project registration with stable IDs
- Markdown storage that does not overwrite existing files
- Validation, audit, dry-run compaction, and reviewed compaction apply
- Disposable SQLite FTS5 index, incremental sync, and project-scoped search
- Git status and exact-file commit
- Native executor and optional fastsh adapter
- MCP server `miv`
- Skill `miv`
- Lifecycle hook handler
- YAML front matter plus existing heading records
- Decision schema, lifecycle, supersession, and challenge
- Planning records, task states, progress, and requirement-gap detection
- Derived session handover
- Lessons retrieval and personal preferences that never override project requirements
- Digital document extraction for Markdown, text, JSON, YAML, XML, CSV, HTML, PDF, DOCX, and XLSX
- Document analyse proposals with provenance

## Remaining

- Local semantic embeddings
- Automatic MCP client and skill installation during setup
- Semantic capture against existing records
- OCR and image recognition

## Known limitations

- Empty FTS search returns insufficient evidence. `CURRENT.md` is printed separately and is not treated as a search hit.
- `fastsh` is used only for allowlisted `git` commands.
- Setup does not rewrite existing MCP client configuration files.
- Scanned or image-only PDFs return an explicit unsupported result. OCR is excluded.
- Document ingest writes proposals and a `.memhive` cache. It does not create accepted records.
- `memhive compact --apply` requires `--review`.
