# Deployment

Build on Windows:

```powershell
cargo build --release --workspace
```

Install by placing `memhive.exe` on `PATH`, then run:

```powershell
memhive setup
```

Non-interactive:

```powershell
memhive setup --root "D:\Knowledge Root" --non-interactive
```

The knowledge root is user-selected. Paths may contain spaces or Unicode. Administrator rights are not required.

To register `miv` with an MCP client, point the client at:

```text
memhive mcp serve
```

Copy `integrations/skills/miv/SKILL.md` into the client's skill directory when skill installation is requested.
