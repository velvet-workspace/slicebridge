//! Reads one machine's declared default process and filament profiles and resolves each
//! declared name through `profiles_resolve`. It reports what the vendor declares and what
//! resolved, with a status for every declared name. It judges neither compatibility nor
//! conversion readiness, substitutes no profile, and writes nothing.
use super::{call, CommandError, Context};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::PathBuf;

/// Most filament slots reported for one machine; a longer declaration is invalid.
const MAX_FILAMENT_SLOTS: usize = 64;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct DefaultsInput {
    /// Explicit installed vendor manifest JSON within the permitted read root.
    manifest: PathBuf,
    /// Exact machine profile name as the manifest lists it.
    machine: String,
}

/// Resolves the named machine, then each default profile it declares.
///
/// Only a failure to resolve the machine fails the whole command. Each declared default is
/// reported with its own status, so one unresolvable name does not hide the others, and
/// slot positions match the order the machine declares them in.
pub(super) fn resolve_defaults(ctx: &Context, value: Value) -> Result<Value, CommandError> {
    let input: DefaultsInput = serde_json::from_value(value).map_err(|e| CommandError {
        code: "invalid_input",
        message: e.to_string(),
    })?;
    let machine = call(
        ctx,
        "profiles_resolve",
        json!({ "manifest": input.manifest, "category": "machine", "name": input.machine }),
    )?;

    // The canonical manifest path from the machine resolution is reused for every default.
    let manifest = machine["manifest"].clone();
    let profile = &machine["profile"];
    let process = entry(ctx, &manifest, "process", &profile["default_print_profile"]);
    let filaments = filaments(ctx, &manifest, &profile["default_filament_profile"]);

    Ok(json!({
        "machine": machine["name"].clone(),
        "manifest": manifest,
        "vendor": machine["vendor"].clone(),
        "vendor_version": machine["vendor_version"].clone(),
        "process": process,
        "filaments": filaments,
        "compatibility": "not_evaluated",
        "conversion_readiness": "not_validated"
    }))
}

/// The declared name in one field: `None` for null or a blank string (missing), the exact
/// name otherwise. Any other JSON type is an error. Nonblank names are never trimmed.
fn declared_name(field: &Value) -> Result<Option<String>, CommandError> {
    match field {
        Value::Null => Ok(None),
        Value::String(name) if name.trim().is_empty() => Ok(None),
        Value::String(name) => Ok(Some(name.clone())),
        _ => Err(CommandError {
            code: "invalid_default",
            message: "Declared default profile must be a string".to_owned(),
        }),
    }
}

/// One declared default profile: its name, status, and either its full resolution or the
/// error that stopped it. A name that is declared but fails to resolve is `unresolved`.
fn entry(ctx: &Context, manifest: &Value, category: &str, field: &Value) -> Value {
    let name = match declared_name(field) {
        Ok(Some(name)) => name,
        Ok(None) => return outcome(None, "missing", None, None),
        Err(error) => return outcome(None, "invalid", None, Some(error)),
    };
    match call(
        ctx,
        "profiles_resolve",
        json!({ "manifest": manifest, "category": category, "name": name }),
    ) {
        Ok(resolution) => outcome(Some(name), "resolved", Some(resolution), None),
        Err(error) => outcome(Some(name), "unresolved", None, Some(error)),
    }
}

/// The filament slots a machine declares. A missing or empty list reports `missing`; a
/// non-array or an oversized list reports `invalid` with no slots. Otherwise each element
/// is one slot, in declared order, including elements that are blank or invalid.
fn filaments(ctx: &Context, manifest: &Value, field: &Value) -> Value {
    let list = match field {
        Value::Null => return filament_status("missing", Vec::new()),
        Value::Array(list) if list.is_empty() => return filament_status("missing", Vec::new()),
        Value::Array(list) if list.len() > MAX_FILAMENT_SLOTS => {
            return filament_status("invalid", Vec::new())
        }
        Value::Array(list) => list,
        _ => return filament_status("invalid", Vec::new()),
    };
    let slots = list
        .iter()
        .enumerate()
        .map(|(index, field)| {
            let mut slot = entry(ctx, manifest, "filament", field);
            slot["index"] = json!(index);
            slot
        })
        .collect();
    filament_status("declared", slots)
}

fn filament_status(status: &str, slots: Vec<Value>) -> Value {
    json!({ "status": status, "slots": slots })
}

fn outcome(
    name: Option<String>,
    status: &str,
    resolution: Option<Value>,
    error: Option<CommandError>,
) -> Value {
    json!({
        "name": name,
        "status": status,
        "resolution": resolution,
        "error": error.map(|e| json!({ "code": e.code, "message": e.message })),
    })
}
