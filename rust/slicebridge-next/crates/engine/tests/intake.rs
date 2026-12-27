#[path = "../src/intake.rs"]
mod intake;

use intake::*;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

static NEXT: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);
impl TempDir {
    fn new() -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "slicecraft-intake-{}-{}-{}",
            std::process::id(),
            stamp,
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(fs::canonicalize(path).unwrap())
    }

    fn file(&self, name: &str) -> PathBuf {
        let file = self.0.join(name);
        fs::write(&file, b"intake fixture, not a 3MF parser test").unwrap();
        file
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn collect(paths: Vec<PathBuf>) -> IntakeResult {
    collect_sources(IntakeInput { selections: paths }).unwrap()
}

#[test]
fn direct_and_folder_selection_preserve_order_and_deduplicate() {
    let temp = TempDir::new();
    let b = temp.file("b.3MF");
    let a = temp.file("a.3mf");
    let other = temp.file("other.txt");
    let nested = temp.0.join("nested");
    fs::create_dir(&nested).unwrap();
    fs::write(nested.join("not-recursed.3mf"), b"nested").unwrap();
    let before = fs::read(&b).unwrap();

    let result = collect(vec![b.clone(), temp.0.clone()]);
    assert_eq!(result.accepted_count, 2);
    assert_eq!(
        result
            .items
            .iter()
            .map(|entry| entry.status)
            .collect::<Vec<_>>(),
        vec![
            IntakeStatus::Accepted,
            IntakeStatus::Accepted,
            IntakeStatus::Duplicate,
            IntakeStatus::Unsupported,
            IntakeStatus::Unsupported
        ]
    );
    assert_eq!(result.items[0].candidate, b);
    assert_eq!(result.items[1].candidate, a);
    assert_eq!(result.items[3].candidate, nested);
    assert_eq!(result.items[4].candidate, other);
    assert_eq!(fs::read(&b).unwrap(), before);
}

#[test]
fn individual_invalid_selections_do_not_stop_valid_sources() {
    let temp = TempDir::new();
    let missing = temp.0.join("missing.3mf");
    let bad = temp.file("bad.txt");
    let good = temp.file("good.3mf");
    let result = collect(vec![Path::new("relative.3mf").into(), missing, bad, good]);
    assert_eq!(result.accepted_count, 1);
    assert_eq!(
        result
            .items
            .iter()
            .map(|entry| entry.status)
            .collect::<Vec<_>>(),
        vec![
            IntakeStatus::InvalidPath,
            IntakeStatus::Missing,
            IntakeStatus::Unsupported,
            IntakeStatus::Accepted
        ]
    );
}

#[test]
fn selection_count_is_bounded_before_io() {
    assert!(matches!(
        collect_sources(IntakeInput { selections: vec![] }),
        Err(IntakeError::InvalidSelectionCount)
    ));
    assert!(matches!(
        collect_sources(IntakeInput {
            selections: vec![PathBuf::from("unused"); MAX_SELECTIONS + 1]
        }),
        Err(IntakeError::InvalidSelectionCount)
    ));
}

#[test]
fn oversized_folder_is_rejected_without_partial_candidates() {
    let temp = TempDir::new();
    for index in 0..=MAX_DIRECTORY_ENTRIES {
        temp.file(&format!("{index:04}.3mf"));
    }
    let result = collect(vec![temp.0.clone()]);
    assert_eq!(result.accepted_count, 0);
    assert_eq!(result.items.len(), 1);
    assert_eq!(result.items[0].status, IntakeStatus::LimitExceeded);
}

#[test]
fn accepted_source_limit_has_explicit_rejections() {
    let temp = TempDir::new();
    for index in 0..=MAX_SOURCES {
        temp.file(&format!("{index:04}.3mf"));
    }
    let result = collect(vec![temp.0.clone()]);
    assert_eq!(result.accepted_count, MAX_SOURCES);
    assert_eq!(result.items.len(), MAX_SOURCES + 1);
    assert_eq!(
        result.items.last().unwrap().status,
        IntakeStatus::LimitExceeded
    );
}

// This test uses only a disposable directory. Hosts without symlink creation
// privilege report the missing capability explicitly rather than modifying policy.
#[cfg(windows)]
#[test]
fn directory_reparse_point_and_its_descendants_are_rejected() {
    use std::os::windows::fs::symlink_dir;
    let temp = TempDir::new();
    let target = temp.0.join("actual");
    fs::create_dir(&target).unwrap();
    fs::write(target.join("source.3mf"), b"unchanged").unwrap();
    let link = temp.0.join("linked");
    match symlink_dir(&target, &link) {
        Ok(()) => {}
        Err(error) if error.raw_os_error() == Some(1314) => {
            eprintln!("Windows reparse fixture unavailable: symlink privilege not held");
            return;
        }
        Err(error) => panic!("reparse fixture creation failed: {error}"),
    }
    let result = collect(vec![link.clone(), link.join("source.3mf")]);
    fs::remove_dir(&link).unwrap();
    assert_eq!(result.accepted_count, 0);
    assert_eq!(result.items.len(), 2);
    assert!(result
        .items
        .iter()
        .all(|entry| entry.status == IntakeStatus::ReparsePoint));
    assert_eq!(fs::read(target.join("source.3mf")).unwrap(), b"unchanged");
    eprintln!("ACTUAL_WINDOWS_REPARSE_FIXTURE_VERIFIED");
}
