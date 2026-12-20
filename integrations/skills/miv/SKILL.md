---
name: miv
description: Retrieve and update MemHive project knowledge without reading every record.
---

# miv

Use MemHive when project decisions, requirements, or prior discoveries must survive the current session.

1. Resolve the current project with `memhive projects` or the `miv` MCP tool `knowledge.resolve_project`.
2. Read `CURRENT.md` before searching the rest of the project.
3. Prefer governing and accepted records. Ranking does not grant acceptance.
4. Search with `memhive search` or `knowledge.search`. Do not read every Markdown file.
5. Capture new material with `memhive capture`. Treat the result as a proposal or draft.
6. Propose updates to existing records instead of duplicating them.
7. Keep project boundaries. Do not copy one project's records into another.
8. Run `memhive validate` before saving.
9. Use `miv` MCP tools when the client has the server configured.
10. Never store credentials in knowledge files.
