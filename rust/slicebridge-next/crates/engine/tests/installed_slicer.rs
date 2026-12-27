#[path = "../src/installed_slicer.rs"]
mod installed_slicer;

use installed_slicer::{associate, windows_installation_bases};
use serde_json::json;
use slicebridge_next_engine::{call, Context};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "sc-slicer-association-{}-{nanos}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn manifest(&self, app: &Path, vendor: &str) -> PathBuf {
        let path = self
            .0
            .join(app)
            .join("resources")
            .join("profiles")
            .join("Vendor.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, json!({"name":vendor,"version":"1","machine_model_list":[],"machine_list":[],"process_list":[],"filament_list":[]}).to_string()).unwrap();
        call(
            &Context::local(),
            "profiles_catalog",
            json!({"manifest":path}),
        )
        .unwrap();
        path
    }
    fn exe(&self, app: &Path, name: &str) -> PathBuf {
        let path = self.0.join(app).join(name);
        fs::write(&path, b"association fixture, never executed").unwrap();
        path
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn manifest_vendor_is_not_application_identity() {
    let f = Fixture::new();
    let app = Path::new("OrcaSlicer");
    let manifest = f.manifest(app, "QIDI");
    let executable = f.exe(app, "orca-slicer.exe");
    f.exe(app, "Uninstall.exe");
    let receipt = associate(&manifest, &[f.0.clone()]).unwrap();
    assert_eq!(receipt.slicer_id, "orca-slicer");
    assert_eq!(receipt.executable, executable.canonicalize().unwrap());
    assert_eq!(receipt.manifest, manifest.canonicalize().unwrap());
    assert_eq!(receipt.executable_readiness, "not_validated");
    assert!(!receipt.source_only);
    assert_eq!(
        fs::read(executable).unwrap(),
        b"association fixture, never executed"
    );
}

#[test]
fn nested_installation_and_source_only_identity() {
    let f = Fixture::new();
    let flash = Path::new("Flashforge").join("Flash Studio Desktop");
    let manifest = f.manifest(&flash, "Flashforge");
    let exe = f.exe(&flash, "flash studio.exe");
    let r = associate(&manifest, &[f.0.clone()]).unwrap();
    assert_eq!(r.slicer_id, "flash-studio");
    assert_eq!(r.executable, exe.canonicalize().unwrap());
    let app = Path::new("Bambu Studio");
    let manifest = f.manifest(app, "Bambu Lab");
    f.exe(app, "bambu-studio.exe");
    assert!(associate(&manifest, &[f.0.clone()]).unwrap().source_only);
}

#[test]
fn rejects_missing_ambiguous_and_unrelated_executables() {
    let f = Fixture::new();
    let app = Path::new("QIDIStudio");
    let manifest = f.manifest(app, "QIDI");
    f.exe(app, "Uninstall.exe");
    assert_eq!(
        associate(&manifest, &[f.0.clone()]).unwrap_err().code,
        "executable_missing"
    );
    f.exe(app, "qidi-studio.exe");
    f.exe(app, "QIDIStudio.exe");
    assert_eq!(
        associate(&manifest, &[f.0.clone()]).unwrap_err().code,
        "ambiguous_executable"
    );
    let unknown = Path::new("Unknown App");
    let m = f.manifest(unknown, "QIDI");
    f.exe(unknown, "qidi-studio.exe");
    assert_eq!(
        associate(&m, &[f.0.clone()]).unwrap_err().code,
        "unknown_installation"
    );
}

#[test]
fn rejects_layout_outside_trusted_base_and_directory_in_place_of_exe() {
    let f = Fixture::new();
    let other = Fixture::new();
    let app = Path::new("QIDIStudio");
    let manifest = f.manifest(app, "QIDI");
    let p = f.0.join(app).join("qidi-studio.exe");
    fs::create_dir(&p).unwrap();
    assert_eq!(
        associate(&manifest, &[other.0.clone()]).unwrap_err().code,
        "unknown_installation"
    );
    assert_eq!(
        associate(&manifest, &[f.0.clone()]).unwrap_err().code,
        "invalid_executable_path"
    );
}

#[test]
#[ignore = "requires real installed Windows slicers"]
fn installed_windows_catalogs_associate_with_their_own_executable() {
    let bases = windows_installation_bases();
    let root = std::env::var_os("ProgramW6432")
        .or_else(|| std::env::var_os("ProgramFiles"))
        .expect("Windows installation base");
    let root = PathBuf::from(root);
    for (folder, id, exe) in [
        (
            PathBuf::from("QIDIStudio"),
            "qidi-studio",
            "qidi-studio.exe",
        ),
        (
            PathBuf::from("Snapmaker_Orca"),
            "snapmaker-orca",
            "snapmaker-orca.exe",
        ),
        (
            PathBuf::from("Flashforge").join("Flash Studio Desktop"),
            "flash-studio",
            "flash studio.exe",
        ),
    ] {
        let app = root.join(folder);
        // Existing generic discovery determines the manifest, not a vendor name.
        let report = call(
            &Context::local(),
            "slicers_discover",
            json!({"roots":[app]}),
        )
        .unwrap();
        let install = &report["installations"][0];
        let m = PathBuf::from(
            install["manifests"][0]["path"]
                .as_str()
                .expect("real validated OEM manifest"),
        );
        let before = fs::read(&m).unwrap();
        let receipt = associate(&m, &bases).unwrap();
        assert_eq!(receipt.slicer_id, id);
        assert_eq!(receipt.executable, app.join(exe).canonicalize().unwrap());
        assert_eq!(receipt.installation_root, app.canonicalize().unwrap());
        assert_eq!(fs::read(&m).unwrap(), before);
        assert_eq!(receipt.executable_readiness, "not_validated");
        println!(
            "REAL_ASSOCIATION {} -> {}",
            id,
            receipt.executable.display()
        );
    }
}
