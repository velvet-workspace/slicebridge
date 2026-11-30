//! Test the UI-facing batch adapter without launching a desktop session.
#[path = "../src/batch_workflow.rs"]
mod batch_workflow;
use batch_workflow::{preview, BatchPhase, RowPhase};
use serde_json::json;
use slicebridge_next_engine::{call, Context};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

struct TempTree(PathBuf);
impl TempTree {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!(
            "sc-ui-batch-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&p).unwrap();
        Self(p)
    }
    fn dir(&self, name: &str) -> PathBuf {
        let p = self.0.join(name);
        fs::create_dir_all(&p).unwrap();
        p
    }
    fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let p = self.0.join(name);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, bytes).unwrap();
        p
    }
    fn context(&self) -> Context {
        Context::confined(&self.0, &self.0).unwrap()
    }
}
impl Drop for TempTree {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn preview_preserves_intake_rejections_and_does_not_reserve_names() {
    let tree = TempTree::new();
    let a = tree.file("a/project.3mf", b"intake uses metadata only");
    let b = tree.file("b/project.3mf", b"second");
    let invalid = tree.file("notes.txt", b"unsupported");
    let output = tree.dir("out");
    let existing = tree.file("out/project-converted.3mf", b"keep");
    let p = preview(
        tree.context(),
        vec![a.clone(), a, b, invalid],
        tree.0.join("bundle.json"),
        output.clone(),
        "converted".into(),
    )
    .unwrap();
    assert_eq!(p.intake()["accepted_count"], 2);
    assert_eq!(p.intake()["items"][1]["status"], "duplicate");
    assert_eq!(p.intake()["items"][3]["status"], "unsupported");
    assert_eq!(p.output_plan().unwrap()["planned"], 2);
    assert_eq!(
        p.planned()[0].destination.file_name().unwrap(),
        "project-converted-2.3mf"
    );
    assert_eq!(
        p.planned()[1].destination.file_name().unwrap(),
        "project-converted-3.3mf"
    );
    assert_eq!(fs::read_dir(output).unwrap().count(), 1);
    assert_eq!(fs::read(existing).unwrap(), b"keep");
    let before_intake = p.intake().clone();
    let before_plan = p.output_plan().unwrap().clone();
    let (ticket, worker) = p.into_planned_worker().unwrap();
    assert_eq!(ticket.intake(), &before_intake);
    assert_eq!(ticket.output_plan(), Some(&before_plan));
    ticket.request_cancel().unwrap();
    assert_eq!(
        worker.execute().unwrap_err().code,
        "batch_cancelled_before_start"
    );
    assert_eq!(ticket.intake(), &before_intake);
    assert_eq!(ticket.output_plan(), Some(&before_plan));
}

#[test]
fn no_accepted_or_planned_sources_cannot_be_submitted() {
    let tree = TempTree::new();
    let invalid = tree.file("notes.txt", b"unsupported");
    let output = tree.dir("out");
    let p = preview(
        tree.context(),
        vec![invalid],
        tree.0.join("bundle.json"),
        output.clone(),
        "qidi".into(),
    )
    .unwrap();
    assert_eq!(p.intake()["accepted_count"], 0);
    assert!(p.output_plan().is_none());
    assert_eq!(
        p.into_planned_worker().err().unwrap().code,
        "no_planned_conversions"
    );
    assert_eq!(fs::read_dir(output).unwrap().count(), 0);
}

#[test]
fn cancellation_before_executor_starts_prevents_all_writes() {
    let tree = TempTree::new();
    let a = tree.file("a.3mf", b"unreadable data intentionally");
    let b = tree.file("b.3mf", b"unreadable data intentionally");
    let output = tree.dir("out");
    let p = preview(
        tree.context(),
        vec![a, b],
        tree.0.join("not-created.json"),
        output.clone(),
        "converted".into(),
    )
    .unwrap();
    let (ticket, worker) = p.into_planned_worker().unwrap();
    assert_eq!(ticket.snapshot().unwrap().phase, BatchPhase::Queued);
    ticket.request_cancel().unwrap();
    let cancelled = ticket.snapshot().unwrap();
    assert!(cancelled.terminal());
    assert_eq!(cancelled.phase, BatchPhase::Cancelled);
    assert_eq!(cancelled.not_started(), 2);
    assert_eq!(cancelled.completed, 0);
    assert!(cancelled.rows.iter().all(|r| r.receipt.is_none()));
    let err = std::thread::spawn(move || worker.execute())
        .join()
        .unwrap()
        .unwrap_err();
    assert_eq!(err.code, "batch_cancelled_before_start");
    assert_eq!(ticket.snapshot().unwrap(), cancelled);
    assert_eq!(fs::read_dir(output).unwrap().count(), 0);
}

#[test]
fn actual_failed_item_report_does_not_claim_batch_files_succeeded() {
    let tree = TempTree::new();
    let a = tree.file("a.3mf", b"not a 3MF");
    let output = tree.dir("out");
    let p = preview(
        tree.context(),
        vec![a],
        tree.0.join("missing.json"),
        output.clone(),
        "converted".into(),
    )
    .unwrap();
    let (ticket, worker) = p.into_planned_worker().unwrap();
    let result = std::thread::spawn(move || worker.execute())
        .join()
        .unwrap()
        .unwrap();
    let view = ticket.snapshot().unwrap();
    assert_eq!(view.phase, BatchPhase::Complete);
    assert!(view.terminal());
    assert_eq!(view.completed, 1);
    assert_eq!(view.succeeded(), 0);
    assert_eq!(view.failed(), 1);
    assert_eq!(view.rows[0].receipt.as_ref(), Some(&result["items"][0]));
    assert_eq!(fs::read_dir(output).unwrap().count(), 0);
}

#[test]
#[ignore = "explicit installed OEM acceptance on Windows; set SLICECRAFT_QIDI_MANIFEST"]
fn real_fresh_oem_preview_and_worker_preserve_completed_and_stale_outputs() {
    let manifest = PathBuf::from(
        std::env::var_os("SLICECRAFT_QIDI_MANIFEST").expect("installed OEM manifest"),
    );
    let manifest_before = fs::read(&manifest).unwrap();
    let bundle=call(&Context::local(),"profiles_assemble_qidi",json!({
        "manifest":manifest,"machine":"X-Plus 5 0.4 nozzle","process":"0.20mm Standard @X-Plus 5",
        "filaments":["Generic PLA @Qidi X-Plus 5 0.4 nozzle","Generic PETG @Qidi X-Plus 5 0.4 nozzle","Generic ABS @Qidi X-Plus 5 0.4 nozzle"],"nozzle":"0.4"
    })).unwrap();
    let tree = TempTree::new();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../tests/fixtures/bambu-mixed-three.3mf");
    let bytes = fs::read(fixture).unwrap();
    let a = tree.file("a/project.3mf", &bytes);
    let b = tree.file("b/project.3mf", &bytes);
    let bundle_bytes = serde_json::to_vec(&bundle).unwrap();
    let profile = tree.file("bundle.json", &bundle_bytes);
    let output = tree.dir("out");
    let preview = preview(
        tree.context(),
        vec![a.clone(), b.clone()],
        profile.clone(),
        output.clone(),
        "qidi".into(),
    )
    .unwrap();
    assert_eq!(preview.planned().len(), 2);
    assert_eq!(fs::read_dir(&output).unwrap().count(), 0);
    let first = preview.planned()[0].destination.clone();
    let second = preview.planned()[1].destination.clone();
    assert_ne!(first, second);
    // The plan was not a reservation: another file appeared before execution.
    fs::write(&second, b"existing output").unwrap();
    let (ticket, worker) = preview.into_planned_worker().unwrap();
    assert_eq!(ticket.snapshot().unwrap().phase, BatchPhase::Queued);
    let result = std::thread::spawn(move || worker.execute())
        .join()
        .unwrap()
        .unwrap();
    let view = ticket.snapshot().unwrap();
    assert_eq!(view.phase, BatchPhase::Complete);
    assert_eq!(view.completed, 2);
    assert_eq!(view.succeeded(), 1);
    assert_eq!(view.failed(), 1);
    assert_eq!(view.rows[0].phase, RowPhase::Succeeded);
    assert_eq!(view.rows[1].phase, RowPhase::Failed);
    assert_eq!(view.rows[0].receipt.as_ref(), Some(&result["items"][0]));
    assert_eq!(view.rows[1].receipt.as_ref(), Some(&result["items"][1]));
    assert_eq!(result["items"][1]["error"]["code"], "destination_exists");
    let src = call(&tree.context(), "project_inspect", json!({"source":a})).unwrap();
    let reopened = call(&tree.context(), "project_inspect", json!({"source":first})).unwrap();
    for key in ["vertices", "triangles", "objects", "instances"] {
        assert_eq!(src[key], reopened[key]);
    }
    assert_eq!(reopened["slice_caches"], 0);
    assert_eq!(fs::read(&second).unwrap(), b"existing output");
    assert_eq!(fs::read(&a).unwrap(), bytes);
    assert_eq!(fs::read(&b).unwrap(), bytes);
    assert_eq!(fs::read(&profile).unwrap(), bundle_bytes);
    assert_eq!(fs::read(&manifest).unwrap(), manifest_before);
    assert_eq!(fs::read_dir(output).unwrap().count(), 2);
    eprintln!("ACTUAL_NATIVE_UI_BATCH_WORKER_VERIFIED: fresh installed OEM, one real converted and reopened, one preserved stale destination, exact row receipts");
}
