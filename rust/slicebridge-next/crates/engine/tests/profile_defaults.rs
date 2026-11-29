//! Profile default resolution, checked through the same registry command the engine uses.
//! Fixtures are synthetic trees written beneath an owned temp directory. The opt-in Kobra 3
//! check reads only the manifest named by SLICECRAFT_TEST_OEM_MANIFEST and commits no vendor data.
#[path = "../src/profile_defaults.rs"]
mod profile_defaults;

use profile_defaults::resolve_defaults;
use serde_json::{json, Value};
use slicebridge_next_engine::{call, CommandError, Context};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

const MACHINE: &str = "Synthetic Kobra 3";
const PROCESS: &str = "Std Process";

/// Owned temp tree: `<root>/Vendor.json` beside `<root>/Vendor/{machine,process,filament}/`.
struct Fixture(PathBuf);

impl Fixture {
    fn new(tag: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "slicecraft-defaults-{tag}-{}-{nanos}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        let fixture = Self(path);
        fs::create_dir(fixture.0.join("Vendor")).unwrap();
        for dir in ["machine", "process", "filament"] {
            fs::create_dir(fixture.0.join("Vendor").join(dir)).unwrap();
        }
        fixture
    }

    fn write(&self, dir: &str, name: &str, body: Value) {
        let path = self.0.join("Vendor").join(dir).join(format!("{name}.json"));
        fs::write(path, body.to_string()).unwrap();
    }

    /// Writes `Vendor.json` listing the given names; each entry points at `<dir>/<name>.json`.
    fn manifest(&self, machines: &[&str], processes: &[&str], materials: &[&str]) -> PathBuf {
        let entries = |names: &[&str], dir: &str| -> Vec<Value> {
            names
                .iter()
                .map(|name| json!({ "name": name, "sub_path": format!("{dir}/{name}.json") }))
                .collect()
        };
        let manifest = json!({
            "name": "Vendor", "version": "1", "machine_model_list": [],
            "machine_list": entries(machines, "machine"),
            "process_list": entries(processes, "process"),
            "filament_list": entries(materials, "filament"),
        });
        let path = self.0.join("Vendor.json");
        fs::write(&path, manifest.to_string()).unwrap();
        path
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A valid tree with one process and two materials; the machine body is chosen per test.
fn oem_tree(tag: &str, machine: Value) -> (Fixture, PathBuf) {
    let tree = Fixture::new(tag);
    tree.write(
        "process",
        PROCESS,
        json!({ "name": PROCESS, "layer_height": "0.2" }),
    );
    tree.write(
        "filament",
        "PLA Red",
        json!({ "name": "PLA Red", "filament_type": ["PLA"] }),
    );
    tree.write(
        "filament",
        "PLA Blue",
        json!({ "name": "PLA Blue", "filament_type": ["PLA"] }),
    );
    tree.write("machine", MACHINE, machine);
    let manifest = tree.manifest(&[MACHINE], &[PROCESS], &["PLA Red", "PLA Blue"]);
    (tree, manifest)
}

fn machine(print: Value, filaments: Value) -> Value {
    json!({
        "name": MACHINE,
        "default_print_profile": print,
        "default_filament_profile": filaments,
    })
}

fn defaults(ctx: &Context, manifest: &Path, machine: &str) -> Result<Value, CommandError> {
    resolve_defaults(ctx, json!({ "manifest": manifest, "machine": machine }))
}

fn receipt(ctx: &Context, manifest: &Path, category: &str, name: &str) -> Value {
    call(
        ctx,
        "profiles_resolve",
        json!({ "manifest": manifest, "category": category, "name": name }),
    )
    .unwrap()
}

fn keys(value: &Value) -> Vec<&str> {
    let mut keys: Vec<&str> = value
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    keys
}

#[test]
fn valid_defaults_resolve_process_and_repeated_slots_in_order() {
    let (_tree, manifest) = oem_tree(
        "valid",
        machine(json!(PROCESS), json!(["PLA Red", "PLA Blue", "PLA Red"])),
    );
    let ctx = Context::local();
    let value = defaults(&ctx, &manifest, MACHINE).unwrap();

    assert_eq!(
        keys(&value),
        [
            "compatibility",
            "conversion_readiness",
            "filaments",
            "machine",
            "manifest",
            "process",
            "vendor",
            "vendor_version",
        ]
    );
    assert_eq!(value["machine"], MACHINE);
    assert_eq!(
        value["manifest"],
        receipt(&ctx, &manifest, "machine", MACHINE)["manifest"]
    );
    assert_eq!(value["vendor"], "Vendor");
    assert_eq!(value["vendor_version"], "1");
    assert_eq!(value["compatibility"], "not_evaluated");
    assert_eq!(value["conversion_readiness"], "not_validated");

    let process = &value["process"];
    assert_eq!(process["name"], PROCESS);
    assert_eq!(process["status"], "resolved");
    assert_eq!(
        process["resolution"],
        receipt(&ctx, &manifest, "process", PROCESS)
    );
    assert!(process["error"].is_null());

    assert_eq!(value["filaments"]["status"], "declared");
    let slots = value["filaments"]["slots"].as_array().unwrap();
    let expected = ["PLA Red", "PLA Blue", "PLA Red"];
    assert_eq!(slots.len(), expected.len());
    for (index, (slot, name)) in slots.iter().zip(expected).enumerate() {
        assert_eq!(slot["index"], index);
        assert_eq!(slot["name"], name);
        assert_eq!(slot["status"], "resolved");
        assert_eq!(
            slot["resolution"],
            receipt(&ctx, &manifest, "filament", name)
        );
        assert!(slot["error"].is_null());
    }
}

#[test]
fn absent_null_and_empty_defaults_are_missing() {
    let bodies = [
        json!({ "name": MACHINE }),
        json!({ "name": MACHINE, "default_print_profile": null, "default_filament_profile": null }),
        json!({ "name": MACHINE, "default_print_profile": "", "default_filament_profile": [] }),
    ];
    for body in bodies {
        let (_tree, manifest) = oem_tree("missing", body);
        let value = defaults(&Context::local(), &manifest, MACHINE).unwrap();
        assert_eq!(value["process"]["status"], "missing");
        assert!(value["process"]["name"].is_null());
        assert!(value["process"]["resolution"].is_null());
        assert!(value["process"]["error"].is_null());
        assert_eq!(value["filaments"]["status"], "missing");
        assert_eq!(value["filaments"]["slots"], json!([]));
    }
}

#[test]
fn wrong_process_field_type_is_invalid_not_missing() {
    for print in [json!(7), json!([PROCESS])] {
        let (_tree, manifest) = oem_tree("print-type", machine(print, json!(["PLA Red"])));
        let value = defaults(&Context::local(), &manifest, MACHINE).unwrap();
        assert_eq!(value["process"]["status"], "invalid");
        assert!(value["process"]["name"].is_null());
        assert!(value["process"]["resolution"].is_null());
        assert!(value["process"]["error"].is_object());
    }
}

#[test]
fn wrong_filament_container_type_is_invalid_while_process_still_resolves() {
    let (_tree, manifest) = oem_tree("filament-type", machine(json!(PROCESS), json!("PLA Red")));
    let value = defaults(&Context::local(), &manifest, MACHINE).unwrap();
    assert_eq!(value["process"]["status"], "resolved");
    assert_eq!(value["filaments"]["status"], "invalid");
}

#[test]
fn bad_slot_entries_keep_their_positions() {
    let (_tree, manifest) = oem_tree(
        "slots",
        machine(json!(PROCESS), json!(["PLA Red", 5, "", null, "PLA Blue"])),
    );
    let value = defaults(&Context::local(), &manifest, MACHINE).unwrap();
    let slots = value["filaments"]["slots"].as_array().unwrap();
    assert_eq!(slots.len(), 5);
    for (index, slot) in slots.iter().enumerate() {
        assert_eq!(slot["index"], index);
    }

    assert_eq!(slots[0]["status"], "resolved");
    assert_eq!(slots[0]["name"], "PLA Red");
    assert_eq!(slots[1]["status"], "invalid");
    assert!(slots[1]["name"].is_null());
    assert!(slots[1]["resolution"].is_null());
    assert!(slots[1]["error"].is_object());
    assert_eq!(slots[2]["status"], "missing");
    assert!(slots[2]["name"].is_null());
    assert_eq!(slots[3]["status"], "missing");
    assert!(slots[3]["name"].is_null());
    assert_eq!(slots[4]["status"], "resolved");
    assert_eq!(slots[4]["name"], "PLA Blue");
}

#[test]
fn unlisted_names_are_unresolved_and_kept_exact() {
    let (_tree, manifest) = oem_tree(
        "unresolved",
        machine(json!(" Std Process "), json!(["PLA Red", "PLA Green"])),
    );
    let value = defaults(&Context::local(), &manifest, MACHINE).unwrap();

    let process = &value["process"];
    assert_eq!(process["status"], "unresolved");
    assert_eq!(process["name"], " Std Process ");
    assert!(process["resolution"].is_null());
    assert_eq!(process["error"]["code"], "unknown_profile");

    let slots = value["filaments"]["slots"].as_array().unwrap();
    assert_eq!(slots[0]["status"], "resolved");
    assert_eq!(slots[1]["status"], "unresolved");
    assert_eq!(slots[1]["name"], "PLA Green");
    assert!(slots[1]["resolution"].is_null());
    assert_eq!(slots[1]["error"]["code"], "unknown_profile");
}

#[test]
fn material_lists_above_64_are_invalid_without_slots() {
    let oversized: Vec<&str> = vec!["PLA Red"; 65];
    let (_tree, manifest) = oem_tree("oversize", machine(json!(PROCESS), json!(oversized)));
    let value = defaults(&Context::local(), &manifest, MACHINE).unwrap();
    assert_eq!(value["filaments"]["status"], "invalid");
    assert_eq!(value["filaments"]["slots"], json!([]));
}

#[test]
fn exactly_64_material_slots_are_all_resolved() {
    let full: Vec<&str> = vec!["PLA Red"; 64];
    let (_tree, manifest) = oem_tree("boundary", machine(json!(PROCESS), json!(full)));
    let value = defaults(&Context::local(), &manifest, MACHINE).unwrap();
    assert_eq!(value["filaments"]["status"], "declared");
    let slots = value["filaments"]["slots"].as_array().unwrap();
    assert_eq!(slots.len(), 64);
    for (index, slot) in slots.iter().enumerate() {
        assert_eq!(slot["index"], index);
        assert_eq!(slot["name"], "PLA Red");
        assert_eq!(slot["status"], "resolved");
    }
}

#[test]
fn unlisted_machine_and_unreadable_machine_file_are_errors() {
    let (tree, manifest) = oem_tree("machine", machine(json!(PROCESS), json!(["PLA Red"])));
    let ctx = Context::local();
    assert_eq!(
        defaults(&ctx, &manifest, "Other Printer").unwrap_err().code,
        "unknown_profile"
    );

    // Listed by the manifest but never written to disk.
    let ghost = tree.manifest(&[MACHINE, "Ghost Printer"], &[PROCESS], &[]);
    assert_eq!(
        defaults(&ctx, &ghost, "Ghost Printer").unwrap_err().code,
        "file"
    );
}

#[test]
fn confined_read_root_must_contain_the_manifest() {
    let (tree, manifest) = oem_tree("confined", machine(json!(PROCESS), json!(["PLA Red"])));
    let vendor = tree.0.join("Vendor");
    let narrow = Context::confined(&vendor, &vendor).unwrap();
    assert_eq!(
        defaults(&narrow, &manifest, MACHINE).unwrap_err().code,
        "outside_read_root"
    );

    let wide = Context::confined(&tree.0, &tree.0).unwrap();
    let value = defaults(&wide, &manifest, MACHINE).unwrap();
    assert_eq!(value["process"]["status"], "resolved");
}

#[test]
fn unknown_or_missing_input_fields_are_rejected() {
    let (_tree, manifest) = oem_tree("input", machine(json!(PROCESS), json!(["PLA Red"])));
    let ctx = Context::local();
    let extra = resolve_defaults(
        &ctx,
        json!({ "manifest": manifest, "machine": MACHINE, "category": "machine" }),
    );
    assert_eq!(extra.unwrap_err().code, "invalid_input");
    let missing = resolve_defaults(&ctx, json!({ "manifest": manifest }));
    assert_eq!(missing.unwrap_err().code, "invalid_input");
}

/// Opt-in: the installed Anycubic Kobra 3 tree named by SLICECRAFT_TEST_OEM_MANIFEST.
/// Skipped when the variable is unset; nothing vendor-owned is copied into the repo.
#[test]
fn opt_in_kobra_3_defaults_resolve_from_installed_manifest() {
    let Some(manifest) = std::env::var_os("SLICECRAFT_TEST_OEM_MANIFEST") else {
        eprintln!("SLICECRAFT_TEST_OEM_MANIFEST is unset; Kobra 3 defaults check skipped");
        return;
    };
    let manifest = PathBuf::from(manifest);
    let ctx = Context::local();
    let catalog = call(&ctx, "profiles_catalog", json!({ "manifest": manifest })).unwrap();
    let machine = catalog["machines"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|entry| entry["name"].as_str())
        .find(|name| *name == "Anycubic Kobra 3 0.4 nozzle")
        .expect("manifest lists an Anycubic Kobra 3 machine");

    let value = defaults(&ctx, &manifest, machine).unwrap();
    assert_eq!(value["machine"], machine);
    assert_eq!(value["vendor"], catalog["vendor"]);
    assert_eq!(value["process"]["status"], "resolved");
    assert_eq!(value["filaments"]["status"], "declared");
    for slot in value["filaments"]["slots"].as_array().unwrap() {
        assert_eq!(slot["status"], "resolved");
    }
}
