# SliceCraft (Windows-first native experiment)

SliceCraft is an independent side project inspired by the Craft family engineering approach; it is not an official Craft app. This isolated workspace uses a native, command-first architecture. See AGENTS.md for the project development doctrine. The legacy
Go/Wails and GPUI Alpha source remains intact. Reuse the proven Rust 3MF library;
do not reproduce the old Alpha's application state or UI handlers.

The engine owns typed ToolSpec discovery, input validation and actual execution.
The CLI and MCP stdio are thin transports over that same registry. The next
desktop crate must depend on the engine, never the reverse.

Design references: Craft Anything AGENTS.md and docs/extending.md, and
craft-contrib RFC-0052. Architectural inspiration only, not imported code.

Registered commands: commands_list, project_inspect, project_plan and
project_convert. Plan and convert accept an explicit previously resolved OEM
profile bundle path, validated against the source by the existing Rust engine.
The new product does not yet resolve installed profiles itself or offer
material overrides; the smoke test uses the frozen read-only OEM resolver only
to produce a real profile fixture, not as a runtime dependency.
Conversion produces a new 3MF, never overwrites the source or output, and
does not slice or print. Shared state, progress/cancel, installed profile
discovery and GPUI remain open. The new workspace does not replace the stable app.

Windows: cargo test --workspace; cargo build --workspace; python smoke_windows.py.
For a real installed OEM profile conversion smoke: python smoke_conversion_windows.py.
MCP requires explicit automation read/write roots; source and bundle reads
and destination creation are confined to these roots.
