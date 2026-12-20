# Lifecycle hooks

Hooks are optional. CLI and MCP remain available when hooks are not installed.

```powershell
memhive hooks handle --event SessionStart
memhive hooks handle --event TaskCompleted --text "Found the lock timeout is 30s."
```

`SessionStart` asks the agent to retrieve compact current context. `TaskCompleted` and `SessionEnd` classify candidate text as a proposal. Hooks do not write accepted decisions.
