# A2/A3 gap analysis

Date: 2026-12-20
Baseline: `main` at `bdca0f2` (A1 foundation plus isolation, Windows write, MCP, and Git identity fixes).
Sources: `crates/`, `integrations/skills/miv/SKILL.md`, `.ai-local/prompts/plan-a2.md`, `.ai-local/prompts/plan-a3.md`.

## Implemented (A1)

- Workspace of 14 crates, CLI `memhive`, MCP `miv`, skill `miv`.
- Markdown parser reads `#` titles, `##` headings, `Status:` / `**Status:**`, and Markdown links (`crates/memhive-parser/src/lib.rs`).
- Record statuses: Draft, Proposed, Accepted, Partially accepted, Rejected, Superseded, Recorded (`crates/memhive-core/src/status.rs`).
- Graph edges are `RELATES_TO` from links (`crates/memhive-graph/src/lib.rs`).
- MCP tools: `knowledge.search`, `knowledge.get_current`, `knowledge.validate`, `knowledge.resolve_project` (`crates/memhive-mcp/src/lib.rs`).
- Capture is keyword classification and never Accepted (`crates/memhive-capture/src/lib.rs`).
- Project folders already include `decisions/`, `planning/`, `requirements/`, `lessons/` (`crates/memhive-storage/src/lib.rs`).
- FTS5 search is project-scoped. Empty FTS returns insufficient evidence.

## Implemented (A2/A3)

- YAML front matter, decision IDs, and task IDs.
- `DecisionStatus` and `TaskStatus`. `RecordStatus` stays for ordinary records.
- Decision lifecycle, supersession, silent-rewrite refusal, and CURRENT updates after a valid governance transition.
- Planning records, task transitions, evidence, progress, requirement-gap detection, lessons, and personal preferences.
- Challenge modes, intent-aware retrieval, derived handover.
- MCP tools `knowledge.resume`, `knowledge.why`, `knowledge.challenge`, `knowledge.progress`, `knowledge.handover`, `knowledge.lessons`, `knowledge.decision_transition`, `knowledge.task_transition`.
- Challenge mode in machine config. Default Balanced.
- Crate `memhive-document`.
- Extractors for md, txt, json, yaml, xml, csv, html, digital pdf, docx, xlsx.
- Scanned PDF rejection. OCR is excluded.
- Document proposals, provenance cache under `.memhive/`, CLI `memhive document`.
- Search labels AuthoritativeKnowledge and UnverifiedExtraction. Incremental index sync.
- `memhive setup` and `memhive install` copy the `miv` skill to `~/.agents/skills/miv` and `~/.claude/skills/miv`, then merge MCP and optional hooks into detected agents.

## Still excluded

- OCR and image recognition
- Semantic embeddings

## Implementation audit

The supplied A1 and combined plan copies end mid-section. The audit used their available text and the A2 and A3 plans.

| Plan | Fixed and checked | Remaining |
| --- | --- | --- |
| A1 | Search refreshes the selected project, ranks governing hits before the result limit, and commits index updates in SQLite transactions. Rebuild recovers a corrupted index from Markdown and cached documents. Setup and `memhive install` write the shared skill roots and merge detected client MCP configs. | Automatic capture remains keyword-based. |
| A2 | Approved decisions update related plans and mark affected verification for review. Workspace fingerprints detect changed inputs and task evidence. Progress, requirement gaps, and handover surface stale verification. | Structured timeline and impact views. Challenge uses deterministic text and relationship checks. |
| A3 | A bounded byte snapshot supplies both extraction and its hash. Reingesting a changed source replaces its derived entry. Recursive ingest, dry-run, hash comparison, and source status are available from the CLI. XLSX extraction preserves sparse cell locations and formulas. PDF workers enforce a deadline and memory limit on Windows and Linux. | Automatic document-change monitoring and review propagation. Knowledge comparison uses the first candidate for lookup. Some text formats keep whole-file provenance. |
