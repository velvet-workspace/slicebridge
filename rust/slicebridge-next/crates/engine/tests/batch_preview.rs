//! Batch preview contract through the standalone batch_preview module.
#[path = "../src/batch_preview.rs"]
mod batch_preview;

use batch_preview::{preview, BatchPreviewInput};
use serde_json::{json, Value};
use slicebridge_next_engine::{call, CommandError, Context};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let name = format!(
            "slicecraft-preview-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let path = std::env::temp_dir().join(name);
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
    fn subdir(&self, name: &str) -> PathBuf {
        let path = self.path(name);
        fs::create_dir_all(&path).unwrap();
        path
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../tests/fixtures/bambu-one-color.3mf")
        .canonicalize()
        .unwrap()
}

/// Copies the checked-in Bambu fixture so the original is never opened for writing.
fn fixture_copy(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    fs::copy(fixture(), &path).unwrap();
    path
}

/// Planning checks only the name and metadata of a source, so placeholder bytes
/// are enough for rows that must stop before conversion.
fn placeholder(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, b"placeholder").unwrap();
    path
}

fn provided(bundle: &Path) -> Value {
    json!({"kind":"provided_bundle","bundle":bundle})
}

fn request(sources: &[PathBuf], output_dir: &Path, profile: Value) -> Value {
    json!({
        "sources": sources,
        "output_dir": output_dir,
        "target_slug": "preview",
        "profile": profile
    })
}

fn preview_call(ctx: &Context, value: Value) -> Result<Value, CommandError> {
    let input: BatchPreviewInput = serde_json::from_value(value).unwrap();
    preview(ctx, input).map(|result| serde_json::to_value(result).unwrap())
}

fn file_name(value: &Value) -> String {
    Path::new(value.as_str().unwrap())
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

fn entries(dir: &Path) -> usize {
    fs::read_dir(dir).unwrap().count()
}

#[test]
fn global_input_errors_are_refused_before_any_row() {
    let dir = Scratch::new();
    let out = dir.subdir("out");
    let bundle = dir.path("missing.json");
    let source = placeholder(&dir.0, "a.3mf");
    let ctx = Context::local();

    let unknown_field = json!({
        "sources": [source], "output_dir": out, "target_slug": "preview",
        "profile": provided(&bundle), "extra": true
    });
    assert!(serde_json::from_value::<BatchPreviewInput>(unknown_field).is_err());
    let no_profile = json!({
        "sources": [source], "output_dir": out, "target_slug": "preview"
    });
    assert!(serde_json::from_value::<BatchPreviewInput>(no_profile).is_err());
    let unknown_kind = json!({
        "sources": [source], "output_dir": out, "target_slug": "preview",
        "profile": {"kind": "discover_everything"}
    });
    assert!(serde_json::from_value::<BatchPreviewInput>(unknown_kind).is_err());

    // Overall planner errors propagate unchanged as whole-batch failures.
    let mut bad_slug = request(&[source.clone()], &out, provided(&bundle));
    bad_slug["target_slug"] = json!("bad/slug");
    assert_eq!(
        preview_call(&ctx, bad_slug).unwrap_err().code,
        "invalid_target_slug"
    );
    let empty = request(&[], &out, provided(&bundle));
    assert_eq!(
        preview_call(&ctx, empty).unwrap_err().code,
        "invalid_source_list"
    );
    let oversized = request(&vec![source.clone(); 201], &out, provided(&bundle));
    assert_eq!(
        preview_call(&ctx, oversized).unwrap_err().code,
        "invalid_source_list"
    );
    let missing_out = request(&[source], &dir.path("no-such-dir"), provided(&bundle));
    assert_eq!(
        preview_call(&ctx, missing_out).unwrap_err().code,
        "invalid_output_dir"
    );
    assert_eq!(entries(&out), 0);
}

#[test]
fn rows_keep_input_order_and_planner_rejections_stay_at_output_plan() {
    let dir = Scratch::new();
    let out = dir.subdir("out");
    let bundle = dir.path("missing.json");
    let good = placeholder(&dir.0, "good.3mf");
    let wrong = placeholder(&dir.0, "notes.txt");
    let missing = dir.path("missing.3mf");
    let sources = vec![missing, wrong, good.clone(), good];
    let result = preview_call(
        &Context::local(),
        request(&sources, &out, provided(&bundle)),
    )
    .unwrap();

    assert_eq!(result["total"], 4);
    assert_eq!(result["ready"], 0);
    assert_eq!(result["rejected"], 4);
    let rows = result["items"].as_array().unwrap();
    for (index, row) in rows.iter().enumerate() {
        assert_eq!(row["index"], index);
        assert_eq!(row["source"], json!(sources[index]));
        assert_eq!(row["status"], "rejected");
    }
    assert_eq!(rows[0]["stage"], "output_plan");
    assert_eq!(rows[0]["error"]["code"], "source_missing");
    assert_eq!(rows[1]["stage"], "output_plan");
    assert_eq!(rows[1]["error"]["code"], "source_wrong_extension");
    assert!(rows[0].get("proposed_destination").is_none());
    // Only the first occurrence is planned, so only it reaches conversion planning.
    assert_eq!(rows[2]["stage"], "conversion_plan");
    assert_eq!(rows[2]["error"]["code"], "file");
    assert_eq!(
        file_name(&rows[2]["proposed_destination"]),
        "good-preview.3mf"
    );
    assert_eq!(rows[3]["stage"], "output_plan");
    assert_eq!(rows[3]["error"]["code"], "duplicate_source");
    assert_eq!(entries(&out), 0);
}

#[test]
fn same_basenames_in_different_folders_get_distinct_destinations() {
    let dir = Scratch::new();
    let out = dir.subdir("out");
    let bundle = dir.path("missing.json");
    let first = placeholder(&dir.subdir("a"), "x.3mf");
    let second = placeholder(&dir.subdir("b"), "x.3mf");
    let result = preview_call(
        &Context::local(),
        request(&[first, second], &out, provided(&bundle)),
    )
    .unwrap();

    let rows = result["items"].as_array().unwrap();
    assert_eq!(file_name(&rows[0]["proposed_destination"]), "x-preview.3mf");
    assert_eq!(
        file_name(&rows[1]["proposed_destination"]),
        "x-preview-2.3mf"
    );
    assert_eq!(entries(&out), 0);
}

#[test]
fn existing_destination_is_skipped_without_touching_it() {
    let dir = Scratch::new();
    let out = dir.subdir("out");
    let existing = out.join("x-preview.3mf");
    fs::write(&existing, b"keep").unwrap();
    let bundle = dir.path("missing.json");
    let source = placeholder(&dir.0, "x.3mf");
    let result = preview_call(
        &Context::local(),
        request(&[source], &out, provided(&bundle)),
    )
    .unwrap();

    assert_eq!(
        file_name(&result["items"][0]["proposed_destination"]),
        "x-preview-2.3mf"
    );
    assert_eq!(fs::read(&existing).unwrap(), b"keep");
    assert_eq!(entries(&out), 1);
}

#[test]
fn invalid_bundle_fails_each_planned_row_at_conversion() {
    let dir = Scratch::new();
    let out = dir.subdir("out");
    let bundle = dir.path("bundle.json");
    fs::write(&bundle, b"not json").unwrap();
    let sources = vec![placeholder(&dir.0, "a.3mf"), placeholder(&dir.0, "b.3mf")];
    let result = preview_call(
        &Context::local(),
        request(&sources, &out, provided(&bundle)),
    )
    .unwrap();

    assert_eq!(result["ready"], 0);
    assert_eq!(result["rejected"], 2);
    for row in result["items"].as_array().unwrap() {
        assert_eq!(row["stage"], "conversion_plan");
        assert_eq!(row["error"]["code"], "invalid_bundle");
        assert!(row["proposed_destination"].is_string());
    }
    assert_eq!(fs::read(&bundle).unwrap(), b"not json");
    assert_eq!(entries(&out), 0);
}

#[test]
fn confined_read_and_write_roots_are_checked_separately() {
    let dir = Scratch::new();
    let read = dir.subdir("in");
    let write = dir.subdir("out");
    let elsewhere = dir.subdir("elsewhere");
    let bundle = read.join("missing.json");
    let inside = placeholder(&read, "a.3mf");
    let denied = placeholder(&elsewhere, "b.3mf");
    let ctx = Context::confined(&read, &write).unwrap();

    let result = preview_call(
        &ctx,
        request(&[inside.clone(), denied.clone()], &write, provided(&bundle)),
    )
    .unwrap();
    let rows = result["items"].as_array().unwrap();
    assert_eq!(rows[0]["stage"], "conversion_plan");
    assert!(Path::new(rows[0]["proposed_destination"].as_str().unwrap())
        .starts_with(write.canonicalize().unwrap()));
    assert_eq!(rows[1]["stage"], "output_plan");
    assert_eq!(rows[1]["error"]["code"], "outside_read_root");

    // An output directory outside the write root is a whole-batch failure.
    let err = preview_call(&ctx, request(&[inside], &read, provided(&bundle))).unwrap_err();
    assert_eq!(err.code, "outside_write_root");
    assert_eq!(entries(&write), 0);
}

#[test]
fn fixture_preview_leaves_source_and_output_directory_unchanged() {
    let dir = Scratch::new();
    let out = dir.subdir("out");
    let source = fixture_copy(&dir.0, "source.3mf");
    let before = fs::read(&source).unwrap();
    let bundle = dir.path("missing.json");
    let result = preview_call(
        &Context::local(),
        request(&[source.clone()], &out, provided(&bundle)),
    )
    .unwrap();

    assert_eq!(result["items"][0]["stage"], "conversion_plan");
    assert_eq!(fs::read(&source).unwrap(), before);
    assert_eq!(entries(&out), 0);
}

#[test]
fn installed_selection_failures_are_per_row_and_write_nothing() {
    let dir = Scratch::new();
    let out = dir.subdir("out");
    let source = fixture_copy(&dir.0, "source.3mf");
    let manifest = dir.path("missing-manifest.json");
    let selection = |nozzle: &str| {
        json!({
            "kind": "installed_selection",
            "selection": {
                "manifest": manifest,
                "machine": "X-Plus 5 0.4 nozzle",
                "process": "0.20mm Standard @X-Plus 5",
                "filaments": ["Generic PLA @Qidi X-Plus 5 0.4 nozzle"],
                "nozzle": nozzle
            }
        })
    };

    let missing = preview_call(
        &Context::local(),
        request(&[source.clone()], &out, selection("0.4")),
    )
    .unwrap();
    assert_eq!(missing["items"][0]["stage"], "conversion_plan");
    assert_eq!(missing["items"][0]["error"]["code"], "file");

    let non_canonical = preview_call(
        &Context::local(),
        request(&[source], &out, selection("0.5")),
    )
    .unwrap();
    assert_eq!(non_canonical["items"][0]["stage"], "conversion_plan");
    assert_eq!(non_canonical["items"][0]["error"]["code"], "invalid_input");
    assert_eq!(entries(&out), 0);
}

/// Explicit installed-OEM acceptance: supply a locally resolved bundle, which is
/// never committed. Mirrors the conversion acceptance in batch_conversion.rs.
#[test]
fn mixed_preview_with_explicit_oem_bundle() {
    let Some(bundle_path) = std::env::var_os("SLICECRAFT_TEST_OEM_BUNDLE") else {
        eprintln!("Native OEM preview not selected; set SLICECRAFT_TEST_OEM_BUNDLE.");
        return;
    };
    let dir = Scratch::new();
    let out = dir.subdir("out");
    let source = fixture_copy(&dir.0, "source.3mf");
    let second = fixture_copy(&dir.0, "second.3mf");
    let missing = dir.path("missing.3mf");
    let profile = dir.path("profile.json");
    fs::copy(&bundle_path, &profile).unwrap();
    let before = fs::read(&source).unwrap();
    let profile_before = fs::read(&profile).unwrap();
    let ctx = Context::confined(&dir.0, &dir.0).unwrap();

    let sources = vec![source.clone(), missing, second];
    let result = preview_call(&ctx, request(&sources, &out, provided(&profile))).unwrap();

    assert_eq!(result["total"], 3);
    assert_eq!(result["ready"], 2);
    assert_eq!(result["rejected"], 1);
    let rows = result["items"].as_array().unwrap();
    assert_eq!(rows[0]["status"], "ready");
    assert_eq!(file_name(&rows[0]["destination"]), "source-preview.3mf");
    assert_eq!(rows[1]["status"], "rejected");
    assert_eq!(rows[1]["stage"], "output_plan");
    assert_eq!(rows[1]["error"]["code"], "source_missing");
    assert_eq!(rows[2]["status"], "ready");
    assert_eq!(file_name(&rows[2]["destination"]), "second-preview.3mf");

    let direct = call(
        &ctx,
        "project_plan",
        json!({"source": source, "bundle": profile}),
    )
    .unwrap();
    assert_eq!(rows[0]["plan"], direct);
    assert_eq!(entries(&out), 0);
    assert_eq!(fs::read(&source).unwrap(), before);
    assert_eq!(fs::read(&profile).unwrap(), profile_before);
}

/// Real mixed-material selection, read-only preview followed by explicit
/// existing direct conversion of a ready row (never by the preview itself).
#[test]
fn installed_x5_selection_previews_fresh_direct_route() {
    let Some(manifest) = std::env::var_os("SLICECRAFT_TEST_QIDI_MANIFEST") else {
        eprintln!("Installed QIDI preview not selected; set SLICECRAFT_TEST_QIDI_MANIFEST.");
        return;
    };
    let manifest = PathBuf::from(manifest);
    let manifest_before = fs::read(&manifest).unwrap();
    let dir = Scratch::new();
    let out = dir.subdir("out");
    let mixed = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../tests/fixtures/bambu-mixed-three.3mf");
    let before = fs::read(&mixed).unwrap();
    let source = dir.path("source.3mf");
    let other = dir.subdir("other").join("source.3mf");
    fs::write(&source, &before).unwrap();
    fs::write(&other, &before).unwrap();
    let corrupt = placeholder(&dir.0, "corrupt.3mf");
    let missing = dir.path("missing.3mf");
    let selection = json!({
        "manifest": manifest,
        "machine": "X-Plus 5 0.4 nozzle",
        "process": "0.20mm Standard @X-Plus 5",
        "filaments": [
            "Generic PLA @Qidi X-Plus 5 0.4 nozzle",
            "Generic PETG @Qidi X-Plus 5 0.4 nozzle",
            "Generic ABS @Qidi X-Plus 5 0.4 nozzle"
        ],
        "nozzle": "0.4"
    });
    let ctx = Context::local();
    let result = preview_call(
        &ctx,
        request(
            &[source.clone(), corrupt.clone(), missing, other.clone()],
            &out,
            json!({"kind":"installed_selection","selection":selection}),
        ),
    )
    .unwrap();
    assert_eq!(result["total"], 4);
    assert_eq!(result["ready"], 2);
    assert_eq!(result["rejected"], 2);
    let rows = result["items"].as_array().unwrap();
    assert_eq!(rows[0]["status"], "ready");
    assert_eq!(file_name(&rows[0]["destination"]), "source-preview.3mf");
    assert_eq!(rows[0]["plan"]["profile_source"], "fresh_qidi_selection");
    assert_eq!(rows[1]["stage"], "conversion_plan");
    assert_eq!(rows[1]["error"]["code"], "planning_failed");
    assert_eq!(rows[2]["stage"], "output_plan");
    assert_eq!(rows[2]["error"]["code"], "source_missing");
    assert_eq!(rows[3]["status"], "ready");
    assert_eq!(file_name(&rows[3]["destination"]), "source-preview-2.3mf");
    assert_eq!(entries(&out), 0, "preview must not create outputs");
    assert_eq!(fs::read(&source).unwrap(), before);
    assert_eq!(fs::read(&other).unwrap(), before);
    assert_eq!(fs::read(&corrupt).unwrap(), b"placeholder");
    assert_eq!(fs::read(&manifest).unwrap(), manifest_before);
    let original = call(&ctx, "project_inspect", json!({"source":source})).unwrap();
    let destination = PathBuf::from(rows[0]["destination"].as_str().unwrap());
    let converted = call(
        &ctx,
        "project_convert_qidi",
        json!({"source":source,"selection":selection,"destination":destination}),
    )
    .unwrap();
    let readback = call(&ctx, "project_inspect", json!({"source":destination})).unwrap();
    assert_eq!(readback, converted["readback"]);
    for key in ["vertices", "triangles", "objects", "instances"] {
        assert_eq!(original[key], readback[key]);
    }
    assert_eq!(readback["printer_model"], "X-Plus 5");
    assert_eq!(readback["slice_caches"], 0);
    let materials: Vec<_> = converted["receipt"]["slots"]
        .as_array()
        .unwrap()
        .iter()
        .map(|slot| slot["type"].as_str().unwrap())
        .collect();
    assert_eq!(materials, ["PLA", "PETG", "ABS"]);
    assert_eq!(entries(&out), 1);
    assert!(!Path::new(rows[3]["destination"].as_str().unwrap()).exists());
    assert_eq!(fs::read(&source).unwrap(), before);
    assert_eq!(fs::read(&other).unwrap(), before);
    assert_eq!(fs::read(&manifest).unwrap(), manifest_before);
    eprintln!("ACTUAL_MIXED_QIDI_PREVIEW_TO_CONVERSION_VERIFIED");
}
