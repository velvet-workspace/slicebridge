//! File-backed and fresh OEM selection conversion; shared by all transports.
use super::{decode, error, qidi_commands, CommandError, Context};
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

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct QidiPlanInput {
    /// Editable source 3MF, which will not be changed.
    source: PathBuf,
    /// Explicit installed QIDI selection, resolved afresh; no caller-supplied profiles.
    selection: qidi_commands::QidiInput,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct QidiConvertInput {
    source: PathBuf,
    /// Explicit installed QIDI selection, resolved afresh; no caller-supplied profiles.
    selection: qidi_commands::QidiInput,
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
    // Apply the same Windows name rules as the output planner before any I/O.
    super::output_plan::check_output_file_name(name)
        .map_err(|e| error("invalid_destination", e.message))?;
    if !path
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
    plan_bundle(&source, &bundle, "provided_bundle")
}

/// Same gates as `plan`, with the bundle assembled from installed OEM profiles
/// resolved in this call instead of read from a previously written bundle file.
pub(super) fn plan_qidi(ctx: &Context, value: Value) -> Result<Value, CommandError> {
    let input: QidiPlanInput = decode(value)?;
    let source = source(ctx, &input.source)?;
    let bundle = qidi_commands::assemble_selection(ctx, input.selection)?;
    plan_bundle(&source, &bundle, "fresh_qidi_selection")
}

fn plan_bundle(source: &Path, bundle: &Value, profile_source: &str) -> Result<Value, CommandError> {
    let validation = slicebridge_3mf_probe::validate_native_autonomous_input(bundle, source)
        .map_err(|e| error("planning_failed", e))?;
    Ok(json!({
        "validation": validation,
        "materials": bundle["profile"]["filament_profiles"],
        "nozzle": bundle["nozzle"],
        "profile_source": profile_source
    }))
}

pub(super) fn convert(ctx: &Context, value: Value) -> Result<Value, CommandError> {
    let input: ConvertInput = decode(value)?;
    let output = destination(ctx, &input.destination)?;
    let source = source(ctx, &input.source)?;
    let bundle = bundle(ctx, &input.bundle)?;
    convert_bundle(&output, &source, &bundle)
}

/// Same gates and readback as `convert`, with the bundle assembled from installed
/// OEM profiles resolved in this call. Nothing is written except the destination.
pub(super) fn convert_qidi(ctx: &Context, value: Value) -> Result<Value, CommandError> {
    let input: QidiConvertInput = decode(value)?;
    let output = destination(ctx, &input.destination)?;
    let source = source(ctx, &input.source)?;
    let bundle = qidi_commands::assemble_selection(ctx, input.selection)?;
    convert_bundle(&output, &source, &bundle)
}

fn convert_bundle(output: &Path, source: &Path, bundle: &Value) -> Result<Value, CommandError> {
    let receipt = slicebridge_3mf_probe::convert_native_autonomous(bundle, source, output)
        .map_err(|e| error("conversion_failed", e))?;
    let readback = output_readback(output)?;
    Ok(json!({
        "destination": output,
        "target": bundle["target"],
        "receipt": receipt,
        "readback": readback
    }))
}

/// Re-open the newly written destination and report what the package actually
/// contains. This is a container/geometry-count readback only: it does not
/// claim identical geometry or that a native slicer can import the file. On
/// failure the output is left in place; it is never deleted or overwritten.
fn output_readback(output: &Path) -> Result<Value, CommandError> {
    let failed = |reason: String| {
        error(
            "output_readback_failed",
            format!("{reason}; the output may remain at {}", output.display()),
        )
    };
    let facts = slicebridge_3mf_probe::inspect_package(output)
        .map_err(|e| failed(format!("Cannot read back converted output: {e}")))?;
    if facts.slice_caches != 0 {
        return Err(failed(format!(
            "Converted output still contains {} slice cache entries",
            facts.slice_caches
        )));
    }
    Ok(json!({
        "vertices": facts.vertices,
        "triangles": facts.triangles,
        "objects": facts.objects,
        "instances": facts.instances,
        "printer_model": facts.printer_model,
        "slice_caches": facts.slice_caches
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readback_rejects_cached_source_and_accepts_actual_cache_free_copy() {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/bambu-one-color.3mf")
            .canonicalize()
            .unwrap();
        let before = fs::read(&fixture).unwrap();
        let facts = slicebridge_3mf_probe::inspect_package(&fixture).unwrap();
        assert_eq!(facts.slice_caches, 3);
        let err = output_readback(&fixture).unwrap_err();
        assert_eq!(err.code, "output_readback_failed");
        assert!(err.message.contains("slice cache"));

        let dest = std::env::temp_dir().join(format!("next-cachefree-{}.3mf", std::process::id()));
        let removed = slicebridge_3mf_probe::strip_slice_cache(&fixture, &dest).unwrap();
        let result = output_readback(&dest);
        fs::remove_file(&dest).unwrap();
        assert!(removed > 0);
        let readback = result.unwrap();
        assert_eq!(readback["vertices"], facts.vertices);
        assert_eq!(readback["triangles"], facts.triangles);
        assert_eq!(readback["objects"], facts.objects);
        assert_eq!(readback["instances"], facts.instances);
        assert_eq!(readback["printer_model"], facts.printer_model);
        assert_eq!(readback["slice_caches"], 0);
        assert!(facts.vertices > 0 && facts.triangles > 0);
        assert_eq!(fs::read(&fixture).unwrap(), before);
    }

    #[test]
    fn readback_of_unreadable_output_reports_error_and_keeps_file() {
        let bad = std::env::temp_dir().join(format!("next-readback-{}.3mf", std::process::id()));
        fs::write(&bad, b"not a zip").unwrap();
        let result = output_readback(&bad);
        let kept = fs::read(&bad).unwrap();
        fs::remove_file(&bad).unwrap();
        let err = result.unwrap_err();
        assert_eq!(err.code, "output_readback_failed");
        assert!(err.message.contains("may remain"));
        assert_eq!(kept, b"not a zip");
    }

    #[test]
    fn direct_destination_rejects_invalid_windows_names_before_io() {
        let ctx = Context::local();
        let root = Path::new("missing-parent-for-output-name-test");
        for name in [
            "CON.3mf",
            "aux.dot.3mf",
            "LPT1.3mf",
            "COM\u{00b9}.3mf",
            "bad?.3mf",
        ] {
            let err = destination(&ctx, &root.join(name)).unwrap_err();
            assert_eq!(err.code, "invalid_destination");
            assert!(err.message.contains("Windows"), "{name}: {}", err.message);
        }
        let long_name = format!("{}.3mf", "a".repeat(252));
        let err = destination(&ctx, &root.join(long_name)).unwrap_err();
        assert_eq!(err.code, "invalid_destination");
        assert!(err.message.contains("UTF-16"));
    }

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

    fn fixture() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/bambu-one-color.3mf")
            .canonicalize()
            .unwrap()
    }

    fn qidi_selection(nozzle: &str) -> Value {
        json!({
            "manifest": "missing-manifest.json",
            "machine": "X-Plus 5 0.4 nozzle",
            "process": "0.20mm Standard",
            "filaments": ["Generic PLA"],
            "nozzle": nozzle
        })
    }

    #[test]
    fn qidi_requests_reject_unknown_or_missing_fields_before_reading_files() {
        let ctx = Context::local();
        let missing = Path::new(env!("CARGO_MANIFEST_DIR")).join("missing-source.3mf");
        // The file-backed bundle field must not leak into the fresh-selection contract.
        let plan_with_bundle = json!({
            "source": missing,
            "selection": qidi_selection("0.4"),
            "bundle": "bundle.json"
        });
        assert_eq!(
            plan_qidi(&ctx, plan_with_bundle).unwrap_err().code,
            "invalid_input"
        );
        let plan_without_selection = json!({"source": missing});
        assert_eq!(
            plan_qidi(&ctx, plan_without_selection).unwrap_err().code,
            "invalid_input"
        );
        let convert_with_bundle = json!({
            "source": missing,
            "selection": qidi_selection("0.4"),
            "destination": "out.3mf",
            "bundle": "bundle.json"
        });
        assert_eq!(
            convert_qidi(&ctx, convert_with_bundle).unwrap_err().code,
            "invalid_input"
        );
    }

    #[test]
    fn qidi_selection_shape_is_checked_after_source_and_creates_no_output() {
        let ctx = Context::local();
        let err = plan_qidi(
            &ctx,
            json!({"source": fixture(), "selection": qidi_selection("0.5")}),
        )
        .unwrap_err();
        assert_eq!(err.code, "invalid_input");
        assert!(err.message.contains("canonical nozzle"));

        let dest = std::env::temp_dir().join(format!("next-qidi-shape-{}.3mf", std::process::id()));
        let mut selection = qidi_selection("0.4");
        selection["filaments"] = json!([]);
        let err = convert_qidi(
            &ctx,
            json!({"source": fixture(), "selection": selection, "destination": dest}),
        )
        .unwrap_err();
        assert_eq!(err.code, "invalid_input");
        assert!(!dest.exists());
    }

    #[test]
    fn qidi_convert_reports_existing_destination_before_selection() {
        let existing =
            std::env::temp_dir().join(format!("next-qidi-existing-{}.3mf", std::process::id()));
        use std::io::Write;
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&existing)
            .unwrap();
        file.write_all(b"do not change").unwrap();
        drop(file);
        let result = convert_qidi(
            &Context::local(),
            json!({
                "source": fixture(),
                "selection": qidi_selection("0.5"),
                "destination": existing
            }),
        );
        let actual = fs::read(&existing).unwrap();
        fs::remove_file(&existing).unwrap();
        assert_eq!(result.unwrap_err().code, "destination_exists");
        assert_eq!(actual, b"do not change");
    }

    #[test]
    fn qidi_paths_deny_source_outside_read_root_before_selection() {
        let own = Path::new(env!("CARGO_MANIFEST_DIR"));
        let ctx = Context::confined(own, own).unwrap();
        let plan = plan_qidi(
            &ctx,
            json!({"source": fixture(), "selection": qidi_selection("0.4")}),
        );
        assert_eq!(plan.unwrap_err().code, "outside_read_root");

        let dest = own.join(format!("next-qidi-denied-{}.3mf", std::process::id()));
        let convert = convert_qidi(
            &ctx,
            json!({
                "source": fixture(),
                "selection": qidi_selection("0.4"),
                "destination": dest
            }),
        );
        assert_eq!(convert.unwrap_err().code, "outside_read_root");
        assert!(!dest.exists());
    }
}
