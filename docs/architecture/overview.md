# Architecture

## Crate dependencies

```text
memhive-cli
  -> memhive-config, memhive-storage, memhive-parser, memhive-validator
  -> memhive-search, memhive-capture, memhive-compactor
  -> memhive-git, memhive-executor, memhive-mcp, memhive-hooks, memhive-core
  -> memhive-decisions, memhive-planning, memhive-document

memhive-mcp -> memhive-config, memhive-search, memhive-validator, memhive-decisions, memhive-planning, memhive-document, memhive-core
memhive-git -> memhive-executor, memhive-core
memhive-search -> memhive-parser, memhive-storage, memhive-graph, memhive-core
memhive-validator -> memhive-parser, memhive-storage, memhive-core
memhive-hooks -> memhive-capture, memhive-config, memhive-planning, memhive-decisions, memhive-storage, memhive-core
memhive-compactor -> memhive-storage, memhive-core
memhive-graph -> memhive-parser, memhive-core
memhive-decisions -> memhive-parser, memhive-storage, memhive-core
memhive-planning -> memhive-decisions, memhive-search, memhive-parser, memhive-storage, memhive-core
memhive-document -> memhive-decisions, memhive-search, memhive-storage, memhive-core
memhive-config, memhive-storage, memhive-parser, memhive-executor, memhive-capture -> memhive-core
```

No crate depends on `memhive-cli`.

## Data ownership

Authoritative knowledge is Markdown under the user-selected knowledge root:

```text
<knowledge-root>/
  projects/<project-id>/CURRENT.md
  projects/<project-id>/HANDBOOK.md
  shared/
```

Machine-specific state lives outside Git:

- user config: `memhive.toml`
- `<knowledge-root>/.memhive/registry.json`
- `<knowledge-root>/.memhive/index.db`
- locks, logs, recovery, cache

The project registry maps workspace paths and Git identities to stable project IDs. Display names are not unique.

## Filesystem boundaries

Writes stay inside the knowledge root. Relative paths with `..` are rejected. Project search is scoped to one project ID. A link from one project into another project's folder is a validation issue.

## Git commit workflow

`memhive git commit` stages only exact knowledge paths from `git status --porcelain`. It refuses to commit when unrelated files are already staged. It never runs `git add .`, `git add -A`, or `git push`.

## fastsh fallback

Approved external commands go through `CommandExecutor`. `FastshExecutor` calls the documented `fastsh run <cmd> --cwd <dir> --timeout-ms <ms> -q` interface. If `fastsh` is missing or fails to start, `NativeExecutor` runs the same allowlisted executable and argument array. Markdown parsing, SQLite, and ordinary filesystem work stay in Rust.

## MCP boundary

The `miv` MCP server exposes knowledge tools over newline-delimited stdio JSON-RPC. It also accepts legacy Content-Length framing. Tools include `knowledge_resume`, `knowledge_why`, `knowledge_challenge`, `knowledge_progress`, `knowledge_handover`, and `knowledge_document_ingest`. The [client setup guide](../../integrations/mcp/README.md) covers configuration and workspace selection.

## Knowledge authority

CURRENT governing records outrank keyword hits. Accepted status requires an explicit human decision. Agent capture and hook output remain proposals or drafts.

## Compaction safeguards

`audit` and `compact --dry-run` do not rewrite Markdown. Deterministic compaction only proposes removal of repeated long paragraphs. Apply-without-review is rejected.
