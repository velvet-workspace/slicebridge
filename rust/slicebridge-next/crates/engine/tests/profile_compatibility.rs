#[path = "../src/profile_compatibility.rs"]
mod profile_compatibility;

use profile_compatibility::{evaluate, Status};
use serde_json::{json, Value};

fn receipt(category: &str, name: &str, fields: Value) -> Value {
    let mut profile = fields;
    profile["name"] = json!(name);
    profile["type"] = json!(category);
    json!({"vendor":"Synthetic OEM","vendor_version":"1","manifest":"synthetic.json",
           "category":category,"name":name,"profile":profile})
}

fn matching() -> (Value, Value, Value) {
    (
        receipt("machine", "Model 0.4", json!({"nozzle_diameter":["0.4"]})),
        receipt(
            "process",
            "Standard",
            json!({"compatible_printers":["Model 0.4"]}),
        ),
        receipt(
            "filament",
            "PLA",
            json!({"compatible_printers":["Model 0.4"],
                                      "compatible_prints":[]}),
        ),
    )
}

#[test]
fn positive_declared_match_is_not_conversion_readiness() {
    let (m, p, f) = matching();
    let report = evaluate(&m, &p, &f, 0.4).unwrap();
    assert_eq!(report.status, Status::DeclaredMatch);
    assert_eq!(report.conversion_readiness, "not_validated");
    assert_eq!(report.checks[3].status, Status::NoDeclaredRestriction);
}

#[test]
fn exact_printer_and_nozzle_are_required() {
    let (m, mut p, f) = matching();
    assert_eq!(evaluate(&m, &p, &f, 0.6).unwrap().status, Status::Mismatch);
    p["profile"]["compatible_printers"] = json!(["Model 0.40"]);
    assert_eq!(evaluate(&m, &p, &f, 0.4).unwrap().status, Status::Mismatch);
}

#[test]
fn absent_or_malformed_printer_lists_do_not_imply_match() {
    let (m, p, mut f) = matching();
    for list in [json!([]), json!(null), json!(["Model 0.4", 7])] {
        f["profile"]["compatible_printers"] = list;
        assert_eq!(evaluate(&m, &p, &f, 0.4).unwrap().status, Status::Unknown);
    }
}

#[test]
fn expressions_are_not_guessed_even_when_a_name_matches() {
    let (m, mut p, f) = matching();
    p["profile"]["compatible_printers_condition"] = json!("some_vendor_predicate");
    assert_eq!(evaluate(&m, &p, &f, 0.4).unwrap().status, Status::Unknown);
}

#[test]
fn filament_process_restrictions_are_respected() {
    let (m, p, mut f) = matching();
    f["profile"]["compatible_prints"] = json!(["Other"]);
    assert_eq!(evaluate(&m, &p, &f, 0.4).unwrap().status, Status::Mismatch);
    f["profile"]["compatible_prints"] = json!(["Standard"]);
    assert_eq!(
        evaluate(&m, &p, &f, 0.4).unwrap().checks[3].status,
        Status::DeclaredMatch
    );
}

#[test]
fn ambiguous_nozzles_and_invalid_requested_diameters_are_not_accepted() {
    let (mut m, p, f) = matching();
    m["profile"]["nozzle_diameter"] = json!(["0.4", "0.6"]);
    assert_eq!(evaluate(&m, &p, &f, 0.4).unwrap().status, Status::Unknown);
    assert!(evaluate(&m, &p, &f, f64::NAN).is_err());
}

#[test]
fn identity_mismatches_and_cross_catalog_receipts_are_rejected() {
    let (m, p, mut f) = matching();
    f["manifest"] = json!("different.json");
    assert!(evaluate(&m, &p, &f, 0.4).is_err());
    f["manifest"] = m["manifest"].clone();
    f["profile"]["type"] = json!("machine");
    assert!(evaluate(&m, &p, &f, 0.4).is_err());
}

// Explicitly run this on a Windows host with the installed vendor catalog.
// No vendor data is copied into source control.
#[test]
#[ignore = "requires installed Anycubic Slicer Next profiles"]
fn installed_anycubic_selection_and_negative_cases() {
    use slicebridge_next_engine::{call, Context};
    use std::{collections::BTreeMap, fs, path::Path};
    let manifest =
        Path::new(r"C:\Program Files\AnycubicSlicerNext\resources\profiles\Anycubic.json");
    assert!(
        manifest.is_file(),
        "explicit real OEM acceptance requires installed catalog"
    );
    let mut before = BTreeMap::new();
    before.insert(manifest.to_path_buf(), fs::read(manifest).unwrap());
    let resolve = |category, name| {
        call(
            &Context::local(),
            "profiles_resolve",
            json!({"manifest":manifest,"category":category,"name":name}),
        )
        .unwrap()
    };
    let m = resolve("machine", "Anycubic Kobra 3 0.4 nozzle");
    let p = resolve("process", "0.20mm Standard @Anycubic Kobra 3 0.4 nozzle");
    let f = resolve("filament", "Anycubic PLA @Anycubic Kobra 3 0.4 nozzle");
    let wrong = resolve(
        "process",
        "0.30mm Standard @Anycubic Kobra 3 Max 0.6 nozzle",
    );
    for receipt in [&m, &p, &f, &wrong] {
        for step in receipt["chain"].as_array().unwrap() {
            let path = std::path::PathBuf::from(step["path"].as_str().unwrap());
            before.insert(path.clone(), fs::read(&path).unwrap());
        }
    }
    let report = evaluate(&m, &p, &f, 0.4).unwrap();
    assert_eq!(report.status, Status::DeclaredMatch);
    assert_eq!(
        evaluate(&m, &wrong, &f, 0.4).unwrap().status,
        Status::Mismatch
    );
    assert_eq!(evaluate(&m, &p, &f, 0.6).unwrap().status, Status::Mismatch);
    for (path, bytes) in &before {
        assert_eq!(fs::read(path).unwrap(), *bytes);
    }
    println!("ANYCUBIC_DECLARATIONS_MATCH: {} vendor files unchanged; wrong process and nozzle rejected; conversion not validated",before.len());
    println!("{}", serde_json::to_string(&report).unwrap());
}

#[test]
fn uniform_multi_tool_nozzle_declarations_are_unambiguous() {
    let (mut m, p, f) = matching();
    m["profile"]["nozzle_diameter"] = json!(["0.4", "0.4", "0.4", "0.4"]);
    assert_eq!(
        evaluate(&m, &p, &f, 0.4).unwrap().status,
        Status::DeclaredMatch
    );
    assert_eq!(evaluate(&m, &p, &f, 0.6).unwrap().status, Status::Mismatch);
    for invalid in [json!([]), json!(["0.4", "bad"]), json!(["0.4", "0.6"])] {
        m["profile"]["nozzle_diameter"] = invalid;
        assert_eq!(evaluate(&m, &p, &f, 0.4).unwrap().status, Status::Unknown);
    }
}
