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

## Still excluded

- OCR and image recognition
- Semantic embeddings
- Automatic MCP client rewriting
