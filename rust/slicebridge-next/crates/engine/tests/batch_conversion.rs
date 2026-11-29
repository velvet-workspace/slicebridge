//! Candidate module tests, intentionally outside registry wiring until the
//! integration owner registers the command. Uses the real engine dispatcher.
use serde_json::{json, Value};
use slicebridge_next_engine::{call, CommandError, Context};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};
#[path = "../src/batch.rs"]
mod batch;

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let name = format!(
            "slicecraft-batch-{}-{}",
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
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn item(source: &Path, bundle: &Path, destination: &Path) -> Value {
    json!({"source":source,"bundle":bundle,"destination":destination})
}

#[test]
fn duplicate_windows_destinations_fail_before_any_conversion() {
    let dir = Scratch::new();
    let source = dir.path("missing.3mf");
    let bundle = dir.path("missing.json");
    let a = dir.path("output.3mf");
    let b = dir.path("OUTPUT.3MF");
    let result = batch::convert_batch(
        &Context::local(),
        json!({"items":[
            item(&source,&bundle,&a),item(&source,&bundle,&b)
        ]}),
    )
    .unwrap_err();
    assert_eq!(result.code, "duplicate_destination");
    assert!(!a.exists() && !b.exists());
}

#[test]
fn failed_items_preserve_existing_outputs_and_order() {
    let dir = Scratch::new();
    let existing = dir.path("keep.3mf");
    let missing = dir.path("new.3mf");
    let source = dir.path("missing.3mf");
    let bundle = dir.path("missing.json");
    fs::write(&existing, b"retain").unwrap();
    let ctx = Context::confined(&dir.0, &dir.0).unwrap();
    let result = batch::convert_batch(
        &ctx,
        json!({"items":[
            item(&source,&bundle,&existing),item(&source,&bundle,&missing)
        ]}),
    )
    .unwrap();
    assert_eq!(result["succeeded"], 0);
    assert_eq!(result["failed"], 2);
    assert_eq!(result["items"][0]["index"], 0);
    assert_eq!(result["items"][0]["error"]["code"], "destination_exists");
    assert_eq!(result["items"][1]["index"], 1);
    assert_eq!(result["items"][1]["error"]["code"], "file");
    assert_eq!(fs::read(&existing).unwrap(), b"retain");
    assert!(!missing.exists());
}

#[test]
fn oversized_batch_is_rejected_without_writes() {
    let dir = Scratch::new();
    let items: Vec<_> = (0..201)
        .map(|i| {
            item(
                &dir.path("missing.3mf"),
                &dir.path("missing.json"),
                &dir.path(&format!("{i}.3mf")),
            )
        })
        .collect();
    let error = batch::convert_batch(&Context::local(), json!({"items":items})).unwrap_err();
    assert_eq!(error.code, "invalid_batch_size");
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 0);
}

/// Explicit installed-OEM acceptance is selected by supplying a previously
/// resolved, local test-only bundle. Never commit or fabricate vendor data.
#[test]
fn mixed_batch_with_explicit_oem_fixture() {
    let Some(bundle_path) = std::env::var_os("SLICECRAFT_TEST_OEM_BUNDLE") else {
        eprintln!("Native OEM acceptance not selected; set SLICECRAFT_TEST_OEM_BUNDLE.");
        return;
    };
    let dir = Scratch::new();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../tests/fixtures/bambu-one-color.3mf");
    let src = dir.path("source.3mf");
    let profile = dir.path("profile.json");
    let first = dir.path("first.3mf");
    let second = dir.path("second.3mf");
    let missing = dir.path("missing.3mf");
    let failed = dir.path("failed.3mf");
    fs::copy(&fixture, &src).unwrap();
    fs::copy(bundle_path, &profile).unwrap();
    let before = fs::read(&src).unwrap();
    let profile_before = fs::read(&profile).unwrap();
    let ctx = Context::confined(&dir.0, &dir.0).unwrap();
    let output = batch::convert_batch(
        &ctx,
        json!({"items":[
            item(&src,&profile,&first),item(&missing,&profile,&failed),
            item(&src,&profile,&second)
        ]}),
    )
    .unwrap();
    assert_eq!(output["succeeded"], 2);
    assert_eq!(output["failed"], 1);
    assert_eq!(output["items"][0]["status"], "succeeded");
    assert_eq!(output["items"][1]["status"], "failed");
    assert_eq!(output["items"][2]["status"], "succeeded");
    assert!(output["items"][0]["result"]["receipt"].is_object());
    assert_eq!(
        output["items"][0]["result"]["receipt"],
        output["items"][2]["result"]["receipt"]
    );
    assert!(!failed.exists());
    let original = call(&ctx, "project_inspect", json!({"source":src})).unwrap();
    for destination in [&first, &second] {
        let reopened = call(&ctx, "project_inspect", json!({"source":destination})).unwrap();
        assert_eq!(reopened["vertices"], original["vertices"]);
        assert_eq!(reopened["triangles"], original["triangles"]);
    }
    assert_eq!(fs::read(&src).unwrap(), before);
    assert_eq!(fs::read(&profile).unwrap(), profile_before);
    eprintln!("OEM batch acceptance: 2 editable output files reopened, 1 failure retained, original/bundle unchanged.");
}
