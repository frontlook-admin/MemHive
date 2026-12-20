# Security

- Project knowledge is isolated by stable project ID.
- Filesystem helpers reject parent-directory escape.
- Automated command execution allowlists `git` only.
- Commands run as executable plus argument arrays. Knowledge text is never executed.
- `git push`, unrestricted `git add`, and destructive `git reset` are blocked.
- Markdown that appears to contain private keys or common token prefixes is rejected on write and reported by validation.
- The MCP server exposes knowledge tools only.
- Uninstall does not delete the knowledge repository.
- Document ingest authorises the source path against the knowledge root, project folder, or workspace. Parent-directory escape is rejected.
- Extracted document text is cached under `.memhive/` and never becomes accepted knowledge automatically.
- OCR, image recognition, and formula or macro execution are excluded.
