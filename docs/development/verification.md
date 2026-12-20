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
- `cargo test --workspace`: 50 passed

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
