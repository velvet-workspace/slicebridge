//! File-backed profile selection and conversion; shared by all transports.
use super::{decode, error, CommandError, Context};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct PlanInput {
    /// Editable source 3MF, which will not be changed.
    source: PathBuf,
    /// Previously resolved OEM profile bundle JSON; not a printer discovery request.
    bundle: PathBuf,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ConvertInput {
    source: PathBuf,
    bundle: PathBuf,
    /// New .3mf file in an existing output directory; overwrite is forbidden.
    destination: PathBuf,
}

fn source(ctx: &Context, path: &Path) -> Result<PathBuf, CommandError> {
    let path = ctx.read_file(path)?;
    if !path
        .extension()
        .is_some_and(|x| x.eq_ignore_ascii_case("3mf"))
    {
        return Err(error("invalid_input", "Expected a .3mf source"));
    }
    Ok(path)
}

fn bundle(ctx: &Context, path: &Path) -> Result<Value, CommandError> {
    let path = ctx.read_file(path)?;
    let file = File::open(path).map_err(|e| error("bundle_read", e.to_string()))?;
    let mut bytes = Vec::new();
    const MAX: u64 = 8 * 1024 * 1024;
    file.take(MAX + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| error("bundle_read", e.to_string()))?;
    if bytes.len() as u64 > MAX {
        return Err(error("bundle_read", "OEM bundle exceeds 8 MiB"));
    }
    serde_json::from_slice(&bytes).map_err(|e| error("invalid_bundle", e.to_string()))
}

fn destination(ctx: &Context, path: &Path) -> Result<PathBuf, CommandError> {
    let name = path
        .file_name()
        .and_then(|x| x.to_str())
        .ok_or_else(|| error("invalid_destination", "Expected a file name"))?;
    // Prevent alternate data streams and ambiguous Windows name normalization.
    if name.contains(':')
        || name.ends_with(' ')
        || name.ends_with('.')
        || !path
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("3mf"))
    {
        return Err(error("invalid_destination", "Expected a new .3mf file"));
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .canonicalize()
        .map_err(|e| error("invalid_destination", e.to_string()))?;
    if !parent.is_dir() {
        return Err(error(
            "invalid_destination",
            "Expected an existing output directory",
        ));
    }
    if ctx
        .write_root
        .as_ref()
        .is_some_and(|root| !parent.starts_with(root))
    {
        return Err(error(
            "outside_write_root",
            "Output is outside the automation write root",
        ));
    }
    let path = parent.join(name);
    match fs::symlink_metadata(&path) {
        Ok(_) => {
            return Err(error(
                "destination_exists",
                "Refusing to overwrite an existing file",
            ))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(error("invalid_destination", e.to_string())),
    }
    Ok(path)
}

pub(super) fn plan(ctx: &Context, value: Value) -> Result<Value, CommandError> {
    let input: PlanInput = decode(value)?;
    let source = source(ctx, &input.source)?;
    let bundle = bundle(ctx, &input.bundle)?;
    let validation = slicebridge_3mf_probe::validate_native_autonomous_input(&bundle, &source)
        .map_err(|e| error("planning_failed", e))?;
    Ok(json!({
        "validation": validation,
        "materials": bundle["profile"]["filament_profiles"],
        "nozzle": bundle["nozzle"],
        "profile_source": "provided_bundle"
    }))
}

pub(super) fn convert(ctx: &Context, value: Value) -> Result<Value, CommandError> {
    let input: ConvertInput = decode(value)?;
    let output = destination(ctx, &input.destination)?;
    let source = source(ctx, &input.source)?;
    let bundle = bundle(ctx, &input.bundle)?;
    let receipt = slicebridge_3mf_probe::convert_native_autonomous(&bundle, &source, &output)
        .map_err(|e| error("conversion_failed", e))?;
    Ok(json!({
        "destination": output,
        "target": bundle["target"],
        "receipt": receipt
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn existing_destination_and_outside_root_are_refused() {
        let own = Path::new(env!("CARGO_MANIFEST_DIR"));
        let ctx = Context::confined(own, own).unwrap();
        let outside = own.parent().unwrap().join("outside.3mf");
        assert_eq!(
            destination(&ctx, &outside).unwrap_err().code,
            "outside_write_root"
        );
        let existing =
            std::env::temp_dir().join(format!("next-existing-{}.3mf", std::process::id()));
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&existing)
            .unwrap();
        use std::io::Write;
        f.write_all(b"do not change").unwrap();
        drop(f);
        let local = Context::local();
        let result = destination(&local, &existing);
        let actual = fs::read(&existing).unwrap();
        fs::remove_file(&existing).unwrap();
        assert_eq!(result.unwrap_err().code, "destination_exists");
        assert_eq!(actual, b"do not change");
    }
}
