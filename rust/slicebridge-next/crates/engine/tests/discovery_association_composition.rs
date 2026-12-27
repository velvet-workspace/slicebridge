//! Opt-in Windows smoke: default discovery -> installed association -> read-only open plan.
//! Set SLICECRAFT_OPEN_PROJECT to an existing editable QIDI-converted .3mf.
//! Requires the installed Flash Studio and QIDIStudio layouts; never launches a process.
#[path = "../src/installed_slicer.rs"]
mod installed_slicer;
#[path = "../src/slicer_open.rs"]
mod slicer_open;
use serde_json::json;
use slicebridge_next_engine::{call, Context};
use std::{ffi::OsStr, fs, path::PathBuf};

#[test]
#[ignore = "requires installed Windows slicers and SLICECRAFT_OPEN_PROJECT"]
fn automatic_discovery_to_installed_executable_and_open_plan() {
    let project = PathBuf::from(
        std::env::var_os("SLICECRAFT_OPEN_PROJECT").expect("set existing editable 3MF path"),
    );
    let bases = installed_slicer::windows_installation_bases();
    let result = call(&Context::local(), "slicers_discover", json!({})).unwrap();
    let mut flash = None;
    let mut qidi = None;
    for item in result["installations"].as_array().unwrap() {
        for manifest in item["manifests"].as_array().unwrap() {
            let path = PathBuf::from(manifest["path"].as_str().unwrap());
            if let Ok(a) = installed_slicer::associate(&path, &bases) {
                if a.slicer_id == "flash-studio" {
                    flash = Some(a);
                } else if a.slicer_id == "qidi-studio" {
                    qidi = Some(a);
                }
            }
        }
    }
    let flash =
        flash.expect("default discovery must expose Flash Studio without a manually supplied root");
    assert!(flash.executable.is_file());
    assert_eq!(flash.executable_readiness, "not_validated");
    println!(
        "DISCOVERED_FLASH {} -> {}",
        flash.manifest.display(),
        flash.executable.display()
    );
    let qidi = qidi.expect("default discovery must preserve QIDI association");
    let before = fs::read(&project).unwrap();
    let plan = slicer_open::prepare(&qidi.executable, &project).unwrap();
    assert_eq!(plan.project(), project.canonicalize().unwrap());
    assert_eq!(plan.executable(), qidi.executable);
    let argv = plan.command();
    assert_eq!(argv.get_program(), qidi.executable.as_os_str());
    assert_eq!(
        argv.get_args().collect::<Vec<&OsStr>>(),
        vec![plan.project().as_os_str()]
    );
    assert_eq!(fs::read(&project).unwrap(), before);
    println!(
        "DEFAULT_DISCOVERY_OPEN_PLAN {} -> {}",
        plan.executable().display(),
        plan.project().display()
    );
}
