#[path = "../src/profile_compatibility.rs"]
mod profile_compatibility;
#[path = "../src/qidi_bundle.rs"]
mod qidi_bundle;

use serde_json::{json, Value};
use slicebridge_next_engine::{call, Context};
use std::path::{Path, PathBuf};

fn receipt(category: &str, name: &str, profile: Value) -> Value {
    let mut profile = profile;
    profile["name"] = json!(name);
    profile["type"] = json!(category);
    json!({"category":category,"name":name,"vendor":"X-5-Series","vendor_version":"fixture",
        "manifest":"C:/test/X 5 Series.json","profile":profile})
}

fn selection() -> (Value, Value, Value) {
    let machine = receipt(
        "machine",
        "X-Plus 5 0.4 nozzle",
        json!({"printer_model":"X-Plus 5","nozzle_diameter":["0.4"],"machine_max_speed_x":["500"],
        "printable_height":"300"}),
    );
    let process = receipt(
        "process",
        "Standard",
        json!({"compatible_printers":["X-Plus 5 0.4 nozzle"],"layer_height":"0.20",
        "machine_max_speed_x":["10"]}),
    );
    let pla = receipt(
        "filament",
        "PLA preset",
        json!({"compatible_printers":["X-Plus 5 0.4 nozzle"],"filament_type":["PLA"],
        "filament_id":"QFA90","nozzle_temperature":["220"]}),
    );
    (machine, process, pla)
}

#[test]
fn projection_preserves_machine_settings_and_removes_profile_metadata() {
    let (m, p, f) = selection();
    let result = qidi_bundle::assemble(&m, &p, &[f], "0.4").unwrap();
    assert_eq!(
        result["profile"]["project_settings"]["machine_max_speed_x"],
        json!(["500"])
    );
    assert_eq!(
        result["profile"]["project_settings"]["printable_height"],
        "300"
    );
    assert_eq!(
        result["profile"]["project_settings"]["print_settings_id"],
        "Standard"
    );
    assert_eq!(result["material_settings"]["PLA"]["filament_id"], "QFA90");
    assert!(result["material_settings"]["PLA"]
        .get("compatible_printers")
        .is_none());
    assert!(result["profile"]["project_settings"].get("name").is_none());
}

#[test]
fn rejects_duplicate_missing_incompatible_and_wrong_vendor_profiles() {
    let (m, p, f) = selection();
    assert!(qidi_bundle::assemble(&m, &p, &[f.clone(), f.clone()], "0.4").is_err());
    let mut nonpla = f.clone();
    nonpla["profile"]["filament_type"] = json!(["PETG"]);
    assert!(qidi_bundle::assemble(&m, &p, &[nonpla], "0.4").is_err());
    let mut incompatible = f.clone();
    incompatible["profile"]["compatible_printers"] = json!(["other"]);
    assert!(qidi_bundle::assemble(&m, &p, &[incompatible], "0.4").is_err());
    let mut wrong = f.clone();
    wrong["vendor"] = json!("other");
    assert!(qidi_bundle::assemble(&m, &p, &[wrong], "0.4").is_err());
    let mut missing_id = f.clone();
    missing_id["profile"]
        .as_object_mut()
        .unwrap()
        .remove("filament_id");
    assert!(qidi_bundle::assemble(&m, &p, &[missing_id], "0.4").is_err());
    assert!(qidi_bundle::assemble(&m, &p, &[f], "0.6").is_err());
}

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
#[ignore = "requires an explicit installed QIDI manifest; run on Windows Chris"]
fn fresh_installed_profiles_convert_real_mixed_project_without_legacy_resolver() {
    let manifest = PathBuf::from(
        std::env::var_os("SLICECRAFT_QIDI_MANIFEST").expect("explicit installed manifest"),
    );
    let root = manifest.parent().unwrap();
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "slicecraft-qidi-bundle-{}-{timestamp}",
        std::process::id()
    )));
    std::fs::create_dir(&scratch.0).unwrap();
    let ctx = Context::confined(root, &scratch.0).unwrap();
    let resolve = |category: &str, name: &str| {
        call(
            &ctx,
            "profiles_resolve",
            json!({"manifest":manifest,"category":category,"name":name}),
        )
        .unwrap()
    };
    let m = resolve("machine", "X-Plus 5 0.4 nozzle");
    let p = resolve("process", "0.20mm Standard @X-Plus 5");
    let f = ["PLA", "PETG", "ABS"]
        .iter()
        .map(|kind| {
            resolve(
                "filament",
                &format!("Generic {kind} @Qidi X-Plus 5 0.4 nozzle"),
            )
        })
        .collect::<Vec<_>>();
    let files = std::iter::once(&m)
        .chain(std::iter::once(&p))
        .chain(f.iter())
        .flat_map(|r| r["chain"].as_array().unwrap().iter())
        .map(|entry| PathBuf::from(entry["path"].as_str().unwrap()))
        .map(|path| {
            let bytes = std::fs::read(&path).unwrap();
            (path, bytes)
        })
        .collect::<Vec<_>>();
    let bundle = qidi_bundle::assemble(&m, &p, &f, "0.4").unwrap();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../tests/fixtures/bambu-mixed-three.3mf");
    let source = scratch.0.join("source.3mf");
    let dest = scratch.0.join("result.3mf");
    let profile = scratch.0.join("bundle.json");
    let bytes = std::fs::read(&fixture).unwrap();
    std::fs::write(&source, &bytes).unwrap();
    std::fs::write(&profile, serde_json::to_vec(&bundle).unwrap()).unwrap();
    let local = Context::confined(&scratch.0, &scratch.0).unwrap();
    let planned = call(
        &local,
        "project_plan",
        json!({"source":source,"bundle":profile}),
    )
    .unwrap();
    let converted = call(
        &local,
        "project_convert",
        json!({"source":source,"bundle":profile,"destination":dest}),
    )
    .unwrap();
    let facts = call(&local, "project_inspect", json!({"source":dest})).unwrap();
    let orig = call(&local, "project_inspect", json!({"source":source})).unwrap();
    assert_eq!(converted["readback"], facts);
    assert_eq!(facts["printer_model"], "X-Plus 5");
    assert_eq!(facts["slice_caches"], 0);
    assert_eq!(facts["vertices"], orig["vertices"]);
    assert_eq!(facts["triangles"], orig["triangles"]);
    assert_eq!(
        converted["receipt"]["slots"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["type"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["PLA", "PETG", "ABS"]
    );
    assert_eq!(std::fs::read(&source).unwrap(), bytes);
    assert_eq!(std::fs::read(&fixture).unwrap(), bytes);
    for (path, before) in files {
        assert_eq!(std::fs::read(path).unwrap(), before);
    }
    println!(
        "QIDI_FRESH_BUNDLE_PASS {}",
        json!({"plan":planned["validation"],"readback":facts,"materials":["PLA","PETG","ABS"]})
    );
}
