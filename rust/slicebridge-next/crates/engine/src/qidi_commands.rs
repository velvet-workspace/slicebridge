//! Shared command: resolve installed OEM data afresh before assembling a QIDI bundle.
use super::{decode, error, profile_resolve, qidi_bundle, CommandError, Context};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::BTreeSet, path::PathBuf};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct QidiInput {
    /// Installed OEM manifest within the permitted read root.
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
    assemble_selection(ctx, decode(value)?)
}

/// Resolve every named profile afresh and assemble the QIDI bundle. Shared by the
/// registry command and the direct plan/convert path; the caller is never trusted
/// with a resolved profile or receipt.
pub(super) fn assemble_selection(ctx: &Context, input: QidiInput) -> Result<Value, CommandError> {
    assemble_selection_impl(ctx, input, false)
}

pub(super) fn assemble_installed_selection(
    ctx: &Context,
    input: QidiInput,
) -> Result<Value, CommandError> {
    assemble_selection_impl(ctx, input, true)
}

fn assemble_selection_impl(
    ctx: &Context,
    input: QidiInput,
    installed: bool,
) -> Result<Value, CommandError> {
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
    let bundle = if installed {
        qidi_bundle::assemble_installed(&machine, &process, &filaments, &input.nozzle)
    } else {
        qidi_bundle::assemble(&machine, &process, &filaments, &input.nozzle)
    };
    bundle.map_err(|e| error("bundle_assembly_failed", e))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn selection(nozzle: &str, filaments: &[&str]) -> QidiInput {
        QidiInput {
            manifest: PathBuf::from("missing-manifest.json"),
            machine: "X-Plus 5 0.4 nozzle".into(),
            process: "0.20mm Standard".into(),
            filaments: filaments.iter().map(|name| name.to_string()).collect(),
            nozzle: nozzle.into(),
        }
    }

    #[test]
    fn non_canonical_selection_is_refused_before_reading_the_manifest() {
        let ctx = Context::local();
        for input in [
            selection("0.5", &["Generic PLA"]),
            selection("0.4", &[]),
            selection("0.4", &["Generic PLA", "Generic PLA"]),
            selection("0.4", &[" "]),
        ] {
            assert_eq!(
                assemble_selection(&ctx, input).unwrap_err().code,
                "invalid_input"
            );
        }
    }
}
