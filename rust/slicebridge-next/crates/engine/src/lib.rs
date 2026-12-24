//! Transport-independent command registry for the new SliceBridge experiment.
//! All surfaces call the same handlers; no UI toolkit dependency here.
use schemars::{schema_for, JsonSchema};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
mod batch;
pub use batch::{convert_batch_controlled, BatchControl};
mod conversion;
mod discovery;
mod installed_open;
mod installed_slicer;
mod slicer_open;
pub use installed_open::{launch_from_local_selection, OpenReceipt};
mod intake;
pub mod job_state;
mod output_plan;
pub mod preferences;
mod profile_compatibility;
mod profile_defaults;
mod profile_resolve;
mod profiles;
mod qidi_bundle;
mod qidi_commands;
mod settings_commands;
mod source_details;

#[derive(Debug, Serialize)]
pub struct CommandError {
    pub code: &'static str,
    pub message: String,
}

fn error(code: &'static str, message: impl Into<String>) -> CommandError {
    CommandError {
        code,
        message: message.into(),
    }
}

pub struct Context {
    read_root: Option<PathBuf>,
    write_root: Option<PathBuf>,
}

impl Context {
    pub fn local() -> Self {
        Self {
            read_root: None,
            write_root: None,
        }
    }

    pub fn confined(read_root: &Path, write_root: &Path) -> Result<Self, CommandError> {
        fn directory(path: &Path) -> Result<PathBuf, CommandError> {
            let path = path
                .canonicalize()
                .map_err(|e| error("root", e.to_string()))?;
            if !path.is_dir() {
                return Err(error("root", "Expected a directory"));
            }
            Ok(path)
        }
        let read_root = directory(read_root)?;
        let write_root = directory(write_root)?;
        Ok(Self {
            read_root: Some(read_root),
            write_root: Some(write_root),
        })
    }

    fn read_file(&self, path: &Path) -> Result<PathBuf, CommandError> {
        let path = path
            .canonicalize()
            .map_err(|e| error("file", e.to_string()))?;
        if self
            .read_root
            .as_ref()
            .is_some_and(|root| !path.starts_with(root))
        {
            return Err(error(
                "outside_read_root",
                "File is outside the automation read root",
            ));
        }
        if !path.is_file() {
            return Err(error("file", "Expected a regular file"));
        }
        Ok(path)
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Empty {}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct InspectInput {
    /// Path to an editable 3MF project.
    source: PathBuf,
}

#[derive(Serialize)]
struct InspectResult {
    vertices: u64,
    triangles: u64,
    objects: u64,
    instances: u64,
    slice_caches: u64,
    printer_model: String,
}

type Handler = fn(&Context, Value) -> Result<Value, CommandError>;

pub struct ToolSpec {
    pub id: &'static str,
    pub summary: &'static str,
    pub read_only: bool,
    schema: fn() -> Value,
    run: Handler,
}

fn schema<T: JsonSchema>() -> Value {
    json!(schema_for!(T))
}

fn decode<T: DeserializeOwned>(value: Value) -> Result<T, CommandError> {
    serde_json::from_value(value).map_err(|e| error("invalid_input", e.to_string()))
}

fn inspect(ctx: &Context, value: Value) -> Result<Value, CommandError> {
    let input: InspectInput = decode(value)?;
    let path = ctx.read_file(&input.source)?;
    if !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("3mf"))
    {
        return Err(error("invalid_input", "Expected a .3mf file"));
    }
    let facts =
        slicebridge_3mf_probe::inspect_package(path).map_err(|e| error("inspection_failed", e))?;
    Ok(json!(InspectResult {
        vertices: facts.vertices,
        triangles: facts.triangles,
        objects: facts.objects,
        instances: facts.instances,
        slice_caches: facts.slice_caches,
        printer_model: facts.printer_model,
    }))
}

fn inspect_details(ctx: &Context, value: Value) -> Result<Value, CommandError> {
    let input: InspectInput = decode(value)?;
    let path = ctx.read_file(&input.source)?;
    if !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("3mf"))
    {
        return Err(error("invalid_input", "Expected a .3mf file"));
    }
    let details =
        source_details::inspect_source(&path).map_err(|e| error("inspection_failed", e))?;
    serde_json::to_value(details).map_err(|e| error("serialization_failed", e.to_string()))
}

fn intake_sources(ctx: &Context, value: Value) -> Result<Value, CommandError> {
    let input: intake::IntakeInput = decode(value)?;
    let result = if let Some(root) = ctx.read_root.as_deref() {
        intake::collect_sources_scoped(input, Some(root))
    } else {
        intake::collect_sources(input)
    }
    .map_err(|_| {
        error(
            "invalid_input",
            "Select 1 to 200 explicit file or folder paths",
        )
    })?;
    serde_json::to_value(result).map_err(|e| error("serialization_failed", e.to_string()))
}

fn output_plan_scope(
    path: &Path,
    root: Option<&Path>,
    canonical: bool,
    code: &'static str,
) -> Result<(), output_plan::PlanError> {
    let Some(root) = root else {
        return Ok(());
    };
    let invalid_component = path.components().any(|c| match c {
        std::path::Component::Normal(name) => name.to_string_lossy().contains(':'),
        std::path::Component::ParentDir | std::path::Component::CurDir => true,
        _ => false,
    });
    let allowed = !invalid_component
        && if canonical {
            path.starts_with(root)
        } else {
            intake::lexically_within(path, root)
        };
    if !allowed {
        return Err(output_plan::PlanError {
            code,
            message: "Path is outside the authorized automation root or has invalid components"
                .into(),
        });
    }
    Ok(())
}

fn output_plan_preview(ctx: &Context, value: Value) -> Result<Value, CommandError> {
    let input: output_plan::OutputPlanInput = decode(value)?;
    // Source metadata requires the read scope. Existence checks for planned
    // destinations are limited to the authorized write scope; no directory
    // listing or content reads. Disjoint read/write roots remain supported.
    let plan = if ctx.read_root.is_none() && ctx.write_root.is_none() {
        output_plan::plan_outputs(&input)
    } else {
        output_plan::plan_outputs_checked(
            &input,
            &|path, canonical| {
                output_plan_scope(
                    path,
                    ctx.read_root.as_deref(),
                    canonical,
                    "outside_read_root",
                )
            },
            &|path, canonical| {
                output_plan_scope(
                    path,
                    ctx.write_root.as_deref(),
                    canonical,
                    "outside_write_root",
                )
            },
        )
    }
    .map_err(|e| error(e.code, e.message))?;
    serde_json::to_value(plan).map_err(|e| error("serialization_failed", e.to_string()))
}

fn list(_: &Context, value: Value) -> Result<Value, CommandError> {
    let _: Empty = decode(value)?;
    Ok(json!(tools()))
}

static REGISTRY: &[ToolSpec] = &[
    ToolSpec {
        id: "commands_list",
        summary: "Discover registered commands",
        read_only: true,
        schema: schema::<Empty>,
        run: list,
    },
    ToolSpec {
        id: "project_inspect",
        summary: "Inspect editable 3MF geometry without changing the source",
        read_only: true,
        schema: schema::<InspectInput>,
        run: inspect,
    },
    ToolSpec {
        id: "project_source_details",
        summary: "Inspect normalized source plate, material and nozzle metadata; no target compatibility or measured usage implied",
        read_only: true,
        schema: schema::<InspectInput>,
        run: inspect_details,
    },
    ToolSpec {
        id: "slicers_discover",
        summary: "Discover installed OEM manifest roots without launching slicers; conversion and executable readiness not validated",
        read_only: true,
        schema: schema::<discovery::DiscoveryInput>,
        run: discovery::discover,
    },
    ToolSpec {
        id: "profiles_catalog",
        summary: "Read a vendor OEM manifest and list declared profiles; compatibility is not validated",
        read_only: true,
        schema: schema::<profiles::CatalogInput>,
        run: profiles::catalog,
    },
    ToolSpec {
        id: "profiles_defaults",
        summary: "Resolve the OEM machine's explicitly declared process and ordered filament defaults; compatibility and conversion readiness not validated",
        read_only: true,
        schema: schema::<profile_defaults::DefaultsInput>,
        run: profile_defaults::resolve_defaults,
    },
    ToolSpec {
        id: "profiles_resolve",
        summary: "Resolve an explicit OEM profile inheritance chain with per-key provenance; compatibility not evaluated",
        read_only: true,
        schema: schema::<profile_resolve::ResolveInput>,
        run: profile_resolve::resolve,
    },
    ToolSpec {
        id: "profiles_assemble_qidi",
        summary: "Resolve explicit installed QIDI X-Plus 5 profiles and assemble the existing native bundle; no source conversion or import acceptance implied",
        read_only: true,
        schema: schema::<qidi_commands::QidiInput>,
        run: qidi_commands::assemble,
    },
    ToolSpec {
        id: "settings_load",
        summary: "Read explicit versioned user preferences, or report defaults if absent; no file creation",
        read_only: true,
        schema: schema::<settings_commands::LoadInput>,
        run: settings_commands::load,
    },
    ToolSpec {
        id: "settings_save",
        summary: "Replace valid V1 preferences at an explicit authorized path and verify persisted readback; reject incompatible files",
        read_only: false,
        schema: schema::<settings_commands::SaveInput>,
        run: settings_commands::save,
    },
    ToolSpec {
        id: "project_intake",
        summary: "Collect explicit 3MF file and nonrecursive folder selections with per-item receipts; no content validation or writes",
        read_only: true,
        schema: schema::<intake::IntakeInput>,
        run: intake_sources,
    },
    ToolSpec {
        id: "project_output_plan",
        summary: "Preview unique 3MF output names for selected sources in an existing authorized output directory; no files created or reserved",
        read_only: true,
        schema: schema::<output_plan::OutputPlanInput>,
        run: output_plan_preview,
    },
    ToolSpec {
        id: "project_plan",
        summary: "Validate a source and explicit resolved OEM profile bundle without writing files",
        read_only: true,
        schema: schema::<conversion::PlanInput>,
        run: conversion::plan,
    },
    ToolSpec {
        id: "project_convert",
        summary: "Create a new editable 3MF with a resolved OEM bundle; no overwrite, slicing or printing",
        read_only: false,
        schema: schema::<conversion::ConvertInput>,
        run: conversion::convert,
    },
    ToolSpec {
        id: "project_plan_qidi",
        summary: "Validate a source with explicit freshly resolved installed QIDI profiles in memory; no writes",
        read_only: true,
        schema: schema::<conversion::QidiPlanInput>,
        run: conversion::plan_qidi,
    },
    ToolSpec {
        id: "project_convert_qidi",
        summary: "Create a new editable 3MF directly from explicit installed QIDI profiles; no intermediate bundle, overwrite, slicing or printing",
        read_only: false,
        schema: schema::<conversion::QidiConvertInput>,
        run: conversion::convert_qidi,
    },
    ToolSpec {
        id: "project_plan_installed",
        summary: "Validate a source using freshly resolved supported installed OEM profiles (QIDI X-Plus 5 or Snapmaker U1); no writes",
        read_only: true,
        schema: schema::<conversion::QidiPlanInput>,
        run: conversion::plan_installed,
    },
    ToolSpec {
        id: "project_convert_installed",
        summary: "Create a new editable 3MF directly from supported installed OEM profiles; no intermediate bundle, overwrite, slicing or printing",
        read_only: false,
        schema: schema::<conversion::QidiConvertInput>,
        run: conversion::convert_installed,
    },
    ToolSpec {
        id: "project_convert_batch",
        summary: "Convert 1 to 200 editable 3MF projects with ordered per-file receipts; no overwrite, slicing or printing",
        read_only: false,
        schema: schema::<batch::BatchInput>,
        run: batch::convert_batch,
    },
];

pub fn tools() -> Vec<Value> {
    REGISTRY
        .iter()
        .map(|spec| {
            json!({
                "name": spec.id, "description": spec.summary,
                "inputSchema": (spec.schema)(),
                "annotations": { "readOnlyHint": spec.read_only, "destructiveHint": spec.id == "settings_save" }
            })
        })
        .collect()
}

pub fn call(ctx: &Context, id: &str, input: Value) -> Result<Value, CommandError> {
    let spec = REGISTRY
        .iter()
        .find(|spec| spec.id == id)
        .ok_or_else(|| error("unknown_command", id))?;
    (spec.run)(ctx, input)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/bambu-one-color.3mf")
            .canonicalize()
            .unwrap()
    }

    #[test]
    fn reads_real_project_without_modifying_it() {
        let source = fixture();
        let before = std::fs::read(&source).unwrap();
        let result = call(
            &Context::local(),
            "project_inspect",
            json!({"source": source}),
        )
        .unwrap();
        assert!(result["vertices"].as_u64().unwrap() > 0);
        assert!(result["triangles"].as_u64().unwrap() > 0);
        assert_eq!(std::fs::read(source).unwrap(), before);
    }

    #[test]
    fn discovery_and_dispatch_share_the_registry() {
        let listed = call(&Context::local(), "commands_list", json!({})).unwrap();
        assert_eq!(listed, json!(tools()));
        assert_eq!(
            call(&Context::local(), "not_registered", json!({}))
                .unwrap_err()
                .code,
            "unknown_command"
        );
        assert_eq!(
            call(&Context::local(), "project_inspect", json!({}))
                .unwrap_err()
                .code,
            "invalid_input"
        );
    }

    #[test]
    fn confined_context_rejects_outside_source() {
        let source = fixture();
        let own = Path::new(env!("CARGO_MANIFEST_DIR"));
        let ctx = Context::confined(own, own).unwrap();
        assert_eq!(
            call(&ctx, "project_inspect", json!({"source": source}))
                .unwrap_err()
                .code,
            "outside_read_root"
        );
    }
}
