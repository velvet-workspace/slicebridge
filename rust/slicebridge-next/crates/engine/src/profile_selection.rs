//! Read-only preview of an explicit OEM selection, independent of brand.
//! Fresh resolver receipts feed the existing declaration evaluator; this is
//! not a conversion bundle, a tool-count claim, or import acceptance.
use super::{call, profile_compatibility, CommandError, Context};
use profile_compatibility::Status;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::PathBuf;

const MAX_SELECTIONS: usize = 64;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct SelectionInput {
    /// Explicit installed OEM manifest.
    manifest: PathBuf,
    /// Exact machine profile name in this manifest.
    machine: String,
    /// Exact process profile name in this manifest.
    process: String,
    /// Ordered explicit filament names; repeated selections are preserved.
    filaments: Vec<String>,
    /// Requested nozzle diameter in millimeters, as a decimal string.
    nozzle: String,
}

fn invalid(message: impl Into<String>) -> CommandError {
    CommandError {
        code: "invalid_input",
        message: message.into(),
    }
}

/// Resolve machine and process once and report each selected material against
/// the same trusted context. Missing material receipts do not hide other rows.
pub(super) fn preview(ctx: &Context, input: Value) -> Result<Value, CommandError> {
    let input: SelectionInput =
        serde_json::from_value(input).map_err(|e| invalid(e.to_string()))?;
    let nozzle: f64 = input
        .nozzle
        .parse()
        .map_err(|_| invalid("Expected a positive finite nozzle diameter"))?;
    if !nozzle.is_finite()
        || nozzle <= 0.0
        || input.machine.trim().is_empty()
        || input.process.trim().is_empty()
        || input.filaments.is_empty()
        || input.filaments.len() > MAX_SELECTIONS
        || input.filaments.iter().any(|n| n.trim().is_empty())
    {
        return Err(invalid(
            "Expected a positive finite nozzle and 1 to 64 explicit profile selections",
        ));
    }
    let machine = call(
        ctx,
        "profiles_resolve",
        json!({
            "manifest": input.manifest, "category": "machine", "name": input.machine
        }),
    )?;
    let manifest = &machine["manifest"];
    let resolve = |category: &str, name: &str| {
        call(
            ctx,
            "profiles_resolve",
            json!({
                "manifest": manifest, "category": category, "name": name
            }),
        )
    };
    let process = resolve("process", &input.process)?;
    let mut rows = Vec::with_capacity(input.filaments.len());
    let mut mismatch = false;
    let mut unknown = false;
    for (index, name) in input.filaments.iter().enumerate() {
        let row = match resolve("filament", name) {
            Ok(filament) => {
                match profile_compatibility::evaluate(&machine, &process, &filament, nozzle) {
                    Ok(report) => {
                        mismatch |= report.status == Status::Mismatch;
                        unknown |= report.status != Status::DeclaredMatch
                            && report.status != Status::Mismatch;
                        json!({"index": index, "name": name, "status": report.status,
                        "report": report, "error": null})
                    }
                    Err(reason) => {
                        unknown = true;
                        json!({"index": index, "name": name, "status": "unknown", "report": null,
                        "error": {"code":"compatibility_failed","message":reason}})
                    }
                }
            }
            Err(err) => {
                unknown = true;
                json!({"index": index, "name": name, "status": "unresolved", "report": null,
                    "error": err})
            }
        };
        rows.push(row);
    }
    let status = if mismatch {
        "mismatch"
    } else if unknown {
        "unknown"
    } else {
        "declared_match"
    };
    Ok(json!({
        "manifest": manifest, "vendor": machine["vendor"], "vendor_version": machine["vendor_version"],
        "machine": machine["name"], "process": process["name"], "nozzle_mm": nozzle,
        "status": status, "filaments": rows, "conversion_readiness":"not_validated"
    }))
}
