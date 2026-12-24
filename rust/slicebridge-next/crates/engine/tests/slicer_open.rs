#[path = "../src/slicer_open.rs"]
mod slicer_open;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};

static NEXT: AtomicUsize = AtomicUsize::new(0);
struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "slicecraft open {} {}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        Self(dir)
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
fn test_pe(path: &Path) {
    // Deliberately non-runnable synthetic PE signature, never executed.
    let mut bytes = vec![0u8; 68];
    bytes[..2].copy_from_slice(b"MZ");
    bytes[60..64].copy_from_slice(&64u32.to_le_bytes());
    bytes[64..68].copy_from_slice(b"PE\0\0");
    fs::write(path, bytes).unwrap();
}
#[test]
fn open_plan_preserves_space_and_shell_metacharacters_as_one_argument() {
    let dir = Scratch::new();
    let exe = dir.0.join("test slicer.exe");
    let project = dir.0.join("project & draft.3mf");
    test_pe(&exe);
    fs::copy(fixture(), &project).unwrap();
    let before = fs::read(&project).unwrap();
    let plan = slicer_open::prepare(&exe, &project).unwrap();
    let command = plan.command();
    assert_eq!(command.get_program(), plan.executable().as_os_str());
    assert_eq!(command.get_args().collect::<Vec<_>>(), plan.args());
    assert_eq!(plan.project(), project.canonicalize().unwrap());
    assert_eq!(fs::read(project).unwrap(), before);
}
#[test]
fn rejects_non_pe_and_invalid_3mf_before_preparing_command() {
    let dir = Scratch::new();
    let exe = dir.0.join("not-pe.exe");
    fs::write(&exe, [0u8; 68]).unwrap();
    assert_eq!(
        slicer_open::prepare(&exe, &fixture()).unwrap_err().code,
        "invalid_slicer_executable"
    );
    test_pe(&exe);
    let project = dir.0.join("not-a-project.3mf");
    fs::write(&project, b"not a ZIP").unwrap();
    assert_eq!(
        slicer_open::prepare(&exe, &project).unwrap_err().code,
        "invalid_project"
    );
}
#[test]
#[ignore = "manual Windows acceptance requires a real installed executable; never launches it"]
fn installed_slicer_plan() {
    let executable = PathBuf::from(
        std::env::var_os("SLICECRAFT_REAL_SLICER_EXE")
            .expect("set real installed slicer executable"),
    );
    let source = fixture();
    let before = fs::read(&source).unwrap();
    let plan = slicer_open::prepare(&executable, &source).unwrap();
    assert_eq!(plan.executable(), executable.canonicalize().unwrap());
    assert_eq!(plan.project(), source);
    assert_eq!(plan.command().get_args().count(), 1);
    assert_eq!(fs::read(source).unwrap(), before);
    println!(
        "real installed executable {:?}; one project argv; no launch",
        plan.executable()
    );
}
