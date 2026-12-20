---
name: miv
description: Retrieve and update MemHive project knowledge without reading every record.
---

# miv

Use MemHive when project decisions, requirements, or prior discoveries must survive the current session.

1. Resolve the current project with `memhive projects` or the `miv` MCP tool `knowledge_resolve_project`. Pass the current absolute `workspace` or registered `project_id` when calling MCP tools from a desktop client.
2. Resume with `memhive resume` or `knowledge_resume`. Read `CURRENT.md` before searching the rest of the project.
3. Prefer governing and accepted records. Ranking does not grant acceptance.
4. Search with `memhive search` or `knowledge_search`. Do not read every Markdown file.
5. Ask why with `memhive why` or `knowledge_why` before reversing a decision.
6. Challenge proposals with `memhive challenge` or `knowledge_challenge`. Do not block an explicit authorised revision.
7. Report progress with `memhive progress` or `knowledge_progress`. Implemented is not verified.
8. End a session with `memhive handover` or `knowledge_handover`. The handover is derived, not authoritative.
9. Capture new material with `memhive capture`. Treat the result as a proposal or draft.
10. Ingest documents with `memhive document ingest`. Analyse with `memhive document analyse`. Extracted text is unverified and never accepted automatically.
11. Retrieve lessons with `memhive lessons`. Personal preferences never override project requirements.
12. Apply decision or task transitions only through `memhive decision transition` or `memhive task transition`.
13. Propose updates to existing records instead of duplicating them.
14. Keep project boundaries. Do not copy one project's records into another.
15. Run `memhive validate` before saving.
16. Use `miv` MCP tools when the client has the server configured.
17. Never store credentials in knowledge files.
18. CLI and MCP remain available if hooks are absent.
