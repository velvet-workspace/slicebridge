# SliceCraft (Windows-first native experiment)

SliceCraft is an independent side project inspired by the Craft family engineering approach; it is not an official Craft app. This isolated workspace uses a native, command-first architecture. See AGENTS.md for the project development doctrine. The legacy
Go/Wails and GPUI Alpha source remains intact. Reuse the proven Rust 3MF library;
do not reproduce the old Alpha's application state or UI handlers.

The engine owns typed ToolSpec discovery, input validation and actual execution.
The CLI and MCP stdio are thin transports over that same registry. The next
desktop crate must depend on the engine, never the reverse.

Design references: Craft Anything AGENTS.md and docs/extending.md, and
craft-contrib RFC-0052. Architectural inspiration only, not imported code.

## Conversion direction: Orca Family First

Per the binding owner decision in AGENTS.md, maintain a shared Orca-family
conversion engine, not separate full adapters for every manufacturer.
Use actual installed OEM profiles and proven SliceBridge behavior as references.
Apply narrow manufacturer/model-specific compatibility fixes only for reproduced
failures with regression tests. Anycubic Slicer Next is in the Orca family;
the old Prusa-based Anycubic Slicer is not assumed compatible.

Discover the current command set and schemas using the engine registry
(`commands_list`). Fresh installed QIDI OEM resolution and direct plan/convert
with CLI/MCP equivalence were verified at experimental commit c7e4f5c;
Anycubic discovery, resolution and default selection were also verified.
Anycubic was a previously absent slicer installed only to verify generic OEM discovery and original profile ingestion. Existing evidence is reused; no separate conversion milestone, exhaustive family matrix or product gate is required. Continue shared conversion and native reopening work for the product, with focused regressions only for real gaps.
Conversion creates a new editable 3MF without overwriting the source or output.
It does not slice or print; this workspace does not replace the stable app.

Windows: cargo test --workspace; cargo build --workspace; python smoke_windows.py.
For a real installed OEM profile conversion smoke: python smoke_conversion_windows.py.
MCP requires explicit automation read/write roots; source and bundle reads
and destination creation are confined to these roots.
