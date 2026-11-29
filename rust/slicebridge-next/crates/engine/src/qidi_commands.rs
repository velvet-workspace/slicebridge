//! Shared command: resolve installed OEM data afresh before assembling a QIDI bundle.
use super::{decode, error, profile_resolve, qidi_bundle, CommandError, Context};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::BTreeSet, path::PathBuf};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct QidiInput {
    /// Installed X 5 Series manifest within the permitted read root.
    manifest: PathBuf,
    /// Exact OEM machine profile name.
    machine: String,
    /// Exact OEM process profile name.
    process: String,
    /// Exact OEM filament names, including a compatible PLA baseline.
    filaments: Vec<String>,
    /// Canonical nozzle diameter in millimeters.
    nozzle: String,
}

pub(super) fn assemble(ctx: &Context, value: Value) -> Result<Value, CommandError> {
    let input: QidiInput = decode(value)?;
    if !["0.2", "0.4", "0.6", "0.8"].contains(&input.nozzle.as_str())
        || input.machine.trim().is_empty()
        || input.process.trim().is_empty()
        || input.filaments.is_empty()
        || input.filaments.len() > 16
        || input.filaments.iter().any(|name| name.trim().is_empty())
        || input.filaments.iter().collect::<BTreeSet<_>>().len() != input.filaments.len()
    {
        return Err(error(
            "invalid_input",
            "Expected canonical nozzle and explicit distinct OEM profile names",
        ));
    }
    let manifest = ctx.read_file(&input.manifest)?;
    let resolve = |category: &str, name: &str| {
        profile_resolve::resolve(
            ctx,
            json!({"manifest":manifest,"category":category,"name":name}),
        )
    };
    let machine = resolve("machine", &input.machine)?;
    let process = resolve("process", &input.process)?;
    let filaments = input
        .filaments
        .iter()
        .map(|name| resolve("filament", name))
        .collect::<Result<Vec<_>, _>>()?;
    qidi_bundle::assemble(&machine, &process, &filaments, &input.nozzle)
        .map_err(|e| error("bundle_assembly_failed", e))
}
