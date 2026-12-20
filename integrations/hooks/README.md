# Lifecycle hooks

Hooks are optional. CLI and MCP remain available when hooks are not installed.

```powershell
memhive hooks handle --event SessionStart
memhive hooks handle --event TaskCompleted --text "Found the lock timeout is 30s."
memhive install --hooks
```

Setup leaves hooks off unless you enable them. `memhive install --hooks` appends MemHive `SessionStart` and `SessionEnd` commands to Cursor, Codex, Gemini, and Claude Code without replacing existing hook arrays.

`SessionStart` asks the agent to retrieve compact current context. `TaskCompleted` and `SessionEnd` classify candidate text as a proposal. Hooks do not write accepted decisions.
