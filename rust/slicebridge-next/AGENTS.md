# AGENTS.md — SliceCraft

SliceCraft is the independent, Windows-first, native Rust experiment for converting editable 3MF projects between slicer/printer ecosystems. It is inspired by the engineering discipline of Craft Anything and the ArtCraft family; it is not an official member, fork, or port of that family. SliceBridge stable and its previous Rust Alpha remain untouched and serve only as functional references and sources of proven first-party libraries. Kaneo Software #46 and the owner govern scope; only DAY-08 works on SliceCraft.

## Binding owner decision - Orca Family First (2026-11-29)

Decision ID: `OWNER_ORCA_FAMILY_SHARED_ENGINE_20261129_V1`. This supersedes earlier vendor-by-vendor implementation plans, including standalone Anycubic PR #201. Use one shared Orca-family conversion path for OrcaSlicer and its compatible derivatives (Anycubic Slicer Next, Snapmaker Orca, Flashforge/Flash Studio, Elegoo Orca, QIDIStudio). The old Prusa-based Anycubic Slicer is not assumed to be an Orca derivative.

- Reuse the existing first-party SliceBridge Orca behavior, tests and proven Rust core (`engine/bridge/orca.go`, `native/presets/`, `../3mf-probe/`) as the behavioral reference, not as a new Go runtime dependency. Generalize installed OEM discovery, inheritance, profile validation, bundle assembly, planning and conversion behind one shared engine and command registry. The earlier Rust Flash Studio-only generic-Orca gate is an implementation gap, not a format-level reason to fork the engine.
- Do not create separate full brand/model adapters, engines, or parallel vendor command families. Only introduce narrow, evidence-led vendor/model corrections when a reproduced real incompatibility and focused regression test justify them; preserve already-proven QIDI/Snapmaker/Flashforge/Elegoo behavior. Do not weaken validation, spoof target identity or invent physical tool counts, profile settings or material data.
- OWNER_ANYCUBIC_DISCOVERY_ONLY_20261129_V2: Anycubic Slicer Next was installed solely as a previously absent slicer to verify generic automatic discovery and ingestion of original installed OEM machine/process/material profiles, nozzle identity and inheritance. It is not a priority conversion target, separate adapter, family-wide test campaign or product delivery gate. Reuse existing discovery/resolution/default evidence; perform one focused discovery check only if a genuine gap remains. No Kobra 3 conversion milestone or exhaustive vendor/model matrix. Continue shared product workflows; add narrow compatibility fixes and targeted regression tests only for reproduced failures. Preserve original data and distinguish archive readback from native GUI import. Reuse useful PR #201 evidence selectively, not its standalone adapter.
- Redirect conflicting work at safe checkpoints, preserve useful artifacts, and keep unrelated GPUI, batch, settings and other independent work progressing. No new lane, release, stable/legacy changes, main merge, slicing/G-code/printing, or spending.

## Development doctrine

- Rust-native desktop; GPUI is the initial UI choice, subject to actual Windows usability/build evidence. No WebView, Wails, or duplicate frontend business logic. Add wgpu only for a real graphics requirement.
- One command registry, one implementation of each business operation. Define stable tool IDs, typed input/output, schema, honest effects, errors, and where relevant progress, cancellation and readback. GUI, CLI, MCP, AI agents and eventual local attach invoke that registry. UI-only window actions must be identified, not falsely counted as headless.
- Layering: file formats and validated vendor data at the bottom; conversion and domain logic above; command/state engine above those; transports and native UI at the top. No lower layer imports UI or agent orchestration. Prefer a small number of coherent crates and explicit seams over speculative infrastructure.
- Reuse the proven first-party Rust 3MF engine. Discover installed slicer roots and OEM manifests rather than hard-code a closed list of printers. Resolve actual vendor machine/process/material inheritance, compatibility and provenance; never invent profiles, material mapping or machine settings. Treat vendor files as read-only.
- Preserve source geometry and files. Write new output atomically, never overwrite silently. No physical printer access, slicing, G-code, accounts, spend, release, stable installation or main merge under this experiment.
- Every persisted native format/config has an explicit owner, schema version, migrations and a documented policy for newer versions. Prefer standard 3MF and existing interoperable formats; introduce a custom project format only when a real need is established. Unknown newer formats must not be silently overwritten. Keep user data, caches and disposable build artifacts outside source control.
- Consistent command vocabulary: lowercase stable underscore IDs, clear verbs; CLI aliases may use hyphens. Existing IDs are compatibility contracts. Generate discovery, help, MCP schemas and headless coverage from the registry. Report reachable/partial/unavailable and actual reason, not fictional parity.
- Shared design tokens and reusable native controls; keyboard focus, accessibility roles and meaningful labels; EN/HE localization keys and RTL-ready layout from the beginning. Do not clone another product's visual identity or assets.
- Focus on real vertical slices. Tests guard distinct observable invariants; do not add tests for activity, weaken failed tests, or claim unsupported functions work. Test on actual Windows and with installed slicers not preconfigured for SliceCraft. Verify open/inspect/convert/save/reopen through GUI, CLI and MCP. Document genuine compatibility gaps; no exhaustive legacy micro-parity before a useful application.
- Before changes, check current task/branch/claims and recent source; use one bounded change and targeted verification. Report exact tested and untested behavior. Keep work resumable with Git commits and one canonical Kaneo receipt per meaningful milestone. No new scheduler, policy plane, broad audit, or second execution lane.

## Repository and workflow

Current workspace: `rust/slicebridge-next/` on `feat/slicebridge-native-rebuild-windows-20261129`. This is an internal source location, not the product name. Retain existing crate names and command IDs until an intentional, compatible package-name change is needed. Do not rename legacy code or the repository during this experiment.

- `crates/engine/`: ToolSpec registry and headless domain integration.
- `crates/cli/`: CLI and MCP stdio adapters.
- Future native UI crate depends on the engine, never the reverse.
- `../3mf-probe/`: existing first-party conversion library.
- `smoke_conversion_windows.py`: actual conversion acceptance; currently an explicit OEM bundle is required.
- New provider fixture: Anycubic Slicer Next 2.0.0.7 on Chris, installed and verified; use its real profiles solely as a new-installation discovery and OEM-ingestion fixture, not a separate conversion target. Do not copy vendor profiles into the repo.

Run the affected Windows build and focused behavior tests (`cargo fmt --all`, `cargo test --workspace`, `cargo build --workspace`, relevant smoke). Keep checks proportionate. No paid services or external publication without authorization.

## References — adapt principles, not third-party source or governance

- https://github.com/storytold/craft-contrib/blob/main/standards/app-agents.md
- https://github.com/storytold/craft-anything/blob/main/AGENTS.md
- https://github.com/storytold/craft-anything/blob/main/docs/extending.md
- https://github.com/storytold/craft-anything/blob/main/docs/file-formats.md
- https://github.com/storytold/craft-anything/blob/main/docs/tool-ids.md
- https://github.com/storytold/craft-anything/blob/main/docs/design-system.md
- https://github.com/storytold/craft-contrib/blob/main/standards/testing.md
- https://github.com/storytold/craft-contrib/blob/main/standards/naming.md
- https://github.com/storytold/craft-contrib/blob/main/rfcs/0052-headless-reach.md

Read the relevant upstream guidance when extending the corresponding subsystem. Owner instructions and existing VelvetOS policy remain authoritative; adapt rather than blindly import Craft-specific dependencies, contribution rules or license decisions.

## Parallel work within DAY-08

Owner direction 2026-11-29: maximize useful independent development without expanding the ten ChatGPT schedules or restarting legacy SliceBridge migration. DAY-08 is the sole coordinator; existing approved Dagu workers can execute multiple Windows-targeted packages concurrently when actually eligible. Do not assume a worker is approved or running.

For each iteration, identify the current unproven vertical-slice gaps, choose disjoint file/component scopes, use isolated worktrees and build directories, and dispatch independently where actual capacity permits. Keep one integration owner and one typed engine registry. Reserve shared Cargo workspace, registry wiring and cross-module contracts for the integration owner; other contributors work against existing interfaces and avoid concurrent edits. Integrate tested changes in the experiment branch, verify combined behavior and refill available capacity. Do not claim parallel workers when only local worktrees/builds were used.

Initial independent fronts: OEM manifest discovery and profile resolution; native GPUI UI and reusable widgets; CLI/MCP contract and readback; conversion validation/orchestration; native slicer launch/import acceptance; settings and versioned metadata when needed. These are flexible work packages, not new scheduling lanes. Choose concrete implementation slices, preserve Windows-only and no print/slicing/G-code or stable replacement boundaries. Prioritize usable real workflows over documentation-only work.