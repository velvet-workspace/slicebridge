# SliceBridge Native rebuild experiment (Windows first)

This isolated workspace starts the new, command-first architecture. The legacy
Go/Wails and GPUI Alpha source remains intact. Reuse the proven Rust 3MF library;
do not reproduce the old Alpha's application state or UI handlers.

The engine owns typed ToolSpec discovery, input validation and actual execution.
The CLI and MCP stdio are thin transports over that same registry. The next
desktop crate must depend on the engine, never the reverse.

Design references: Craft Anything AGENTS.md and docs/extending.md, and
craft-contrib RFC-0052. Architectural inspiration only, not imported code.

Initial implementation: commands_list and project_inspect. Conversion,
target/material discovery, shared session/progress and GPUI are not yet
implemented here. The new workspace does not replace the stable app.

Windows: cargo test --workspace; cargo run -p slicebridge-next-cli -- commands.
MCP requires explicit automation read/write roots; only reads are currently exposed.
