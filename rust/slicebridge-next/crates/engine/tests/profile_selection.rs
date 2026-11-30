#[path = "../src/profile_compatibility.rs"]
mod profile_compatibility;
#[path = "../src/profile_selection.rs"]
mod profile_selection;

use profile_selection::preview;
use serde_json::{json, Value};
use slicebridge_next_engine::{call, CommandError, Context};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static ID: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "slicecraft-selection-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let fixture = Self(root);
        for category in ["machine", "process", "filament"] {
            fs::create_dir_all(fixture.0.join("OEM").join(category)).unwrap();
        }
        let entries = |category: &str, names: &[&str]| -> Vec<Value> {
            names
                .iter()
                .map(|n| json!({"name": n, "sub_path":format!("{category}/{n}.json")}))
                .collect()
        };
        fs::write(
            fixture.manifest(),
            json!({"name":"OEM","version":"1","machine_model_list":[],
                "machine_list":entries("machine",&["Model 0.4"]),
                "process_list":entries("process",&["Standard","Wrong"]),
                "filament_list":entries("filament",&["PLA","PETG","Unknown","Missing"])
            })
            .to_string(),
        )
        .unwrap();
        fixture.write("machine", "Model 0.4", json!({"nozzle_diameter":["0.4"]}));
        fixture.write(
            "process",
            "Standard",
            json!({"compatible_printers":["Model 0.4"]}),
        );
        fixture.write("process", "Wrong", json!({"compatible_printers":["Other"]}));
        fixture.write(
            "filament",
            "PLA",
            json!({"compatible_printers":["Model 0.4"]}),
        );
        fixture.write("filament", "PETG", json!({"compatible_printers":["Other"]}));
        fixture.write("filament","Unknown",json!({"compatible_printers":["Model 0.4"],"compatible_printers_condition":"vendor_expression"}));
        fixture
    }
    fn manifest(&self) -> PathBuf {
        self.0.join("OEM.json")
    }
    fn write(&self, category: &str, name: &str, mut v: Value) {
        v["name"] = json!(name);
        v["type"] = json!(category);
        fs::write(
            self.0
                .join("OEM")
                .join(category)
                .join(format!("{name}.json")),
            v.to_string(),
        )
        .unwrap();
    }
    fn args(&self, names: &[&str]) -> Value {
        json!({"manifest":self.manifest(),"machine":"Model 0.4","process":"Standard","nozzle":"0.4","filaments":names})
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn positive_selection_keeps_order_and_repeated_names_without_capacity_claim() {
    let f = Fixture::new();
    let r = preview(&Context::local(), f.args(&["PLA", "PLA"])).unwrap();
    assert_eq!(r["status"], "declared_match");
    assert_eq!(r["conversion_readiness"], "not_validated");
    assert_eq!(r["filaments"][0]["index"], 0);
    assert_eq!(r["filaments"][1]["index"], 1);
    assert_eq!(r["filaments"][0]["name"], "PLA");
    assert_eq!(r["filaments"][0]["report"], r["filaments"][1]["report"]);
    assert_eq!(
        r["filaments"][0]["report"]["conversion_readiness"],
        "not_validated"
    );
}

#[test]
fn mismatch_unknown_and_unresolved_do_not_hide_positive_rows() {
    let f = Fixture::new();
    let r = preview(
        &Context::local(),
        f.args(&["Unknown", "PLA", "Missing", "PETG", "not listed"]),
    )
    .unwrap();
    assert_eq!(r["status"], "mismatch");
    let rows = r["filaments"].as_array().unwrap();
    assert_eq!(
        rows.iter()
            .map(|r| r["status"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "unknown",
            "declared_match",
            "unresolved",
            "mismatch",
            "unresolved"
        ]
    );
    assert!(rows[2]["error"].is_object());
    assert!(rows[2]["report"].is_null());
    assert_eq!(rows[4]["error"]["code"], "unknown_profile");
    let u = preview(&Context::local(), f.args(&["PLA", "Unknown", "Missing"])).unwrap();
    assert_eq!(u["status"], "unknown");
}

#[test]
fn process_and_nozzle_mismatch_come_from_existing_evaluator() {
    let f = Fixture::new();
    let mut args = f.args(&["PLA"]);
    args["nozzle"] = json!("0.6");
    let r = preview(&Context::local(), args.clone()).unwrap();
    assert_eq!(r["status"], "mismatch");
    assert_eq!(
        r["filaments"][0]["report"]["checks"][0]["status"],
        "mismatch"
    );
    args["nozzle"] = json!("0.4");
    args["process"] = json!("Wrong");
    let r = preview(&Context::local(), args.clone()).unwrap();
    assert_eq!(
        r["filaments"][0]["report"]["checks"][1]["status"],
        "mismatch"
    );
    args["process"] = json!("Not listed");
    assert_eq!(
        preview(&Context::local(), args).unwrap_err().code,
        "unknown_profile"
    );
}

#[test]
fn request_validation_and_scope_are_enforced() {
    let f = Fixture::new();
    let ctx = Context::local();
    for (key, v) in [
        ("nozzle", json!("NaN")),
        ("nozzle", json!("0")),
        ("filaments", json!([])),
        ("filaments", json!(vec!["PLA"; 65])),
        ("filaments", json!([" "])),
        ("report", json!({})),
    ] {
        let mut args = f.args(&["PLA"]);
        args[key] = v;
        assert_eq!(preview(&ctx, args).unwrap_err().code, "invalid_input");
    }
    let narrow = f.0.join("OEM");
    let ctx = Context::confined(&narrow, &narrow).unwrap();
    assert_eq!(
        preview(&ctx, f.args(&["PLA"])).unwrap_err().code,
        "outside_read_root"
    );
    let ctx = Context::confined(&f.0, &f.0).unwrap();
    assert_eq!(
        preview(&ctx, f.args(&["PLA"])).unwrap()["status"],
        "declared_match"
    );
}

#[test]
#[ignore = "explicit Windows installed QIDI acceptance"]
fn installed_qidi_selection_matches_and_wrong_nozzle_refused() {
    let manifest = Path::new(r"C:\Program Files\QIDIStudio\resources\profiles\X 5 Series.json");
    assert!(manifest.is_file());
    let ctx = Context::local();
    let machine = "X-Plus 5 0.4 nozzle";
    let process = "0.20mm Standard @X-Plus 5";
    let names = [
        "Generic PLA @Qidi X-Plus 5 0.4 nozzle",
        "Generic PETG @Qidi X-Plus 5 0.4 nozzle",
        "Generic ABS @Qidi X-Plus 5 0.4 nozzle",
    ];
    let mut before = BTreeMap::new();
    before.insert(manifest.to_owned(), fs::read(manifest).unwrap());
    for (category, name) in [("machine", machine), ("process", process)]
        .into_iter()
        .chain(names.iter().map(|n| ("filament", *n)))
    {
        let r = call(
            &ctx,
            "profiles_resolve",
            json!({"manifest":manifest,"category":category,"name":name}),
        )
        .unwrap();
        for step in r["chain"].as_array().unwrap() {
            let p = PathBuf::from(step["path"].as_str().unwrap());
            before.insert(p.clone(), fs::read(&p).unwrap());
        }
    }
    let mut args = json!({"manifest":manifest,"machine":machine,"process":process,"filaments":names,"nozzle":"0.4"});
    let r = preview(&ctx, args.clone()).unwrap();
    assert_eq!(r["status"], "declared_match");
    assert_eq!(r["filaments"].as_array().unwrap().len(), 3);
    assert!(r["filaments"]
        .as_array()
        .unwrap()
        .iter()
        .all(|v| v["status"] == "declared_match"));
    args["nozzle"] = json!("0.6");
    assert_eq!(preview(&ctx, args.clone()).unwrap()["status"], "mismatch");
    args["nozzle"] = json!("0.4");
    args["filaments"] = json!([names[0], "not an installed profile", names[1]]);
    let mixed = preview(&ctx, args).unwrap();
    assert_eq!(mixed["status"], "unknown");
    assert_eq!(mixed["filaments"][1]["status"], "unresolved");
    for (p, b) in &before {
        assert_eq!(fs::read(p).unwrap(), *b);
    }
    println!("REAL_QIDI_SELECTION_PREVIEW_PASS: 3 declared matches, wrong nozzle mismatch, missing profile unresolved; {} vendor files unchanged",before.len());
}
