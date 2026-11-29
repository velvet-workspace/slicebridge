#[path = "../src/anycubic_bundle.rs"]
mod anycubic_bundle;
#[path = "../src/profile_compatibility.rs"]
mod profile_compatibility;

use anycubic_bundle::assemble;
use serde_json::{json, Value};

fn receipt(category: &str, name: &str, mut profile: Value) -> Value {
    profile["name"] = json!(name);
    profile["type"] = json!(category);
    let key_origin = profile
        .as_object()
        .unwrap()
        .keys()
        .map(|key| (key.clone(), json!(0)))
        .collect::<serde_json::Map<_, _>>();
    json!({
        "vendor": "Anycubic", "vendor_version": "synthetic-1",
        "manifest": "synthetic/Anycubic.json", "category": category, "name": name,
        "profile": profile, "chain": [{"index":0,"name":name,"path":format!("synthetic/{category}.json"),"inherits":null}],
        "key_origin": key_origin
    })
}

fn selection() -> (Value, Value, Value) {
    let name = "Anycubic Kobra 3 0.4 nozzle";
    (
        receipt(
            "machine",
            name,
            json!({
                "printer_model":"Anycubic Kobra 3","nozzle_diameter":["0.4"],
                "printer_variant":"0.4","printable_height":"260",
                "machine_start_gcode":"SYNTHETIC_MACHINE_START","machine_end_gcode":"SYNTHETIC_MACHINE_END"
            }),
        ),
        receipt(
            "process",
            "Standard",
            json!({
                "compatible_printers":[name],"layer_height":"0.2",
                "machine_start_gcode":"SYNTHETIC_MUST_NOT_OVERRIDE"
            }),
        ),
        receipt(
            "filament",
            "PLA preset",
            json!({
                "compatible_printers":[name],"compatible_prints":[],
                "filament_type":["PLA"],"filament_id":"SYNTHETICPLA",
                "nozzle_temperature":["210"],"filament_flow_ratio":["0.98"],
                "filament_max_volumetric_speed":["18"]
            }),
        ),
    )
}

#[test]
fn candidate_preserves_identity_and_vendor_settings_without_claiming_support() {
    let (m, p, f) = selection();
    let report = assemble(&m, &p, &[f], "0.4").unwrap();
    assert_eq!(report["vendor"], "Anycubic");
    assert_eq!(report["nozzle"], "0.4");
    assert_eq!(report["conversion_readiness"], "not_validated");
    assert_eq!(report["native_backend"]["status"], "unsupported");
    assert!(report["native_backend"]["error"]
        .as_str()
        .unwrap()
        .contains("unsupported native target"));
    let settings = &report["project_settings"];
    assert_eq!(settings["printer_model"], "Anycubic Kobra 3");
    assert_eq!(settings["machine_start_gcode"], "SYNTHETIC_MACHINE_START");
    assert_eq!(settings["layer_height"], "0.2");
    assert_eq!(settings["nozzle_diameter"], json!(["0.4"]));
    assert!(report.get("physical_tools").is_none());
    assert!(report.get("filament_slots").is_none());
    assert_eq!(report["filament_profiles"]["PLA"], "PLA preset");
    assert_eq!(
        report["material_settings"]["PLA"]["nozzle_temperature"],
        json!(["210"])
    );
}

#[test]
fn refuse_incompatible_or_unknown_selections() {
    let (m, mut p, f) = selection();
    assert!(assemble(&m, &p, &[f.clone()], "0.6").is_err());
    p["profile"]["compatible_printers"] = json!(["Anycubic Kobra 3 Max 0.6 nozzle"]);
    assert!(assemble(&m, &p, &[f.clone()], "0.4").is_err());
    p["profile"]["compatible_printers"] = json!([]);
    assert!(assemble(&m, &p, &[f], "0.4").is_err());
}

#[test]
fn refuse_mixed_catalogs_duplicate_materials_and_missing_pla() {
    let (m, p, mut f) = selection();
    assert!(assemble(&m, &p, &[], "0.4").is_err());
    assert!(assemble(&m, &p, &[f.clone(), f.clone()], "0.4").is_err());
    f["manifest"] = json!("another/Anycubic.json");
    assert!(assemble(&m, &p, &[f.clone()], "0.4").is_err());
    f["manifest"] = m["manifest"].clone();
    f["profile"]["filament_type"] = json!(["PETG"]);
    assert!(assemble(&m, &p, &[f], "0.4").is_err());
}

#[test]
#[ignore = "explicit acceptance against installed Anycubic Slicer Next"]
fn installed_anycubic_candidate_has_real_provenance_and_backend_refusal() {
    use slicebridge_next_engine::{call, Context};
    use std::{
        collections::BTreeMap,
        fs,
        path::{Path, PathBuf},
    };
    let manifest =
        Path::new(r"C:\Program Files\AnycubicSlicerNext\resources\profiles\Anycubic.json");
    assert!(manifest.is_file());
    let resolve = |category, name| {
        call(
            &Context::local(),
            "profiles_resolve",
            json!({"manifest":manifest,"category":category,"name":name}),
        )
        .unwrap()
    };
    let snapshot = |receipts: &[&Value]| {
        let mut files = BTreeMap::new();
        files.insert(manifest.to_path_buf(), fs::read(manifest).unwrap());
        for receipt in receipts {
            for step in receipt["chain"].as_array().unwrap() {
                let path = PathBuf::from(step["path"].as_str().unwrap());
                files.insert(path.clone(), fs::read(&path).unwrap());
            }
        }
        files
    };
    let machine = "Anycubic Kobra 3 0.4 nozzle";
    let process = "0.20mm Standard @Anycubic Kobra 3 0.4 nozzle";
    let filament = "Anycubic PLA @Anycubic Kobra 3 0.4 nozzle";
    let initial = [
        resolve("machine", machine),
        resolve("process", process),
        resolve("filament", filament),
    ];
    let before = snapshot(&[&initial[0], &initial[1], &initial[2]]);
    let m = resolve("machine", machine);
    let p = resolve("process", process);
    let f = resolve("filament", filament);
    let report = assemble(&m, &p, &[f.clone()], "0.4").unwrap();
    assert_eq!(report["filament_profiles"]["PLA"], filament);
    assert_eq!(
        report["project_settings"]["nozzle_diameter"],
        m["profile"]["nozzle_diameter"]
    );
    assert_eq!(
        report["project_settings"]["layer_height"],
        p["profile"]["layer_height"]
    );
    assert_eq!(
        report["project_settings"]["machine_start_gcode"],
        m["profile"]["machine_start_gcode"]
    );
    assert_eq!(report["native_backend"]["status"], "unsupported");
    assert!(report["native_backend"]["error"]
        .as_str()
        .unwrap()
        .contains("unsupported native target"));
    assert_eq!(report["conversion_readiness"], "not_validated");
    assert!(report["provenance"].is_object());
    assert!(assemble(&m, &p, &[f], "0.6").is_err());
    for (path, bytes) in &before {
        assert_eq!(fs::read(path).unwrap(), *bytes);
    }
    println!(
        "ANYCUBIC_CANDIDATE_VERIFIED: {} vendor files unchanged; backend refusal: {}",
        before.len(),
        report["native_backend"]["error"]
    );
}

#[test]
fn lower_profiles_cannot_supply_missing_machine_fields_or_fake_provenance() {
    let (mut m, mut p, f) = selection();
    m["profile"]
        .as_object_mut()
        .unwrap()
        .remove("machine_end_gcode");
    p["profile"]["machine_end_gcode"] = json!("not_from_machine");
    let result = assemble(&m, &p, &[f.clone()], "0.4").unwrap();
    assert!(result["project_settings"]
        .get("machine_end_gcode")
        .is_none());
    assert_eq!(result["provenance"]["machine"]["chain"], m["chain"]);
    assert_eq!(
        result["provenance"]["process"]["key_origin"],
        p["key_origin"]
    );
    assert!(assemble(&m, &p, &[f.clone()], "0.40").is_err());
    m.as_object_mut().unwrap().remove("chain");
    assert!(assemble(&m, &p, &[f], "0.4").is_err());
}
