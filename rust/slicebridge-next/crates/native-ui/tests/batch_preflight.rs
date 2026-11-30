//! Windows integration: shared readiness preview drives only ready native batch worker rows.
#[path = "../src/batch_workflow.rs"]
mod batch_workflow;
use batch_workflow::{preview_ready, BatchPhase, RowPhase};
use serde_json::json;
use slicebridge_next_engine::{call, Context};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
#[test]
#[ignore = "requires actual installed QIDI OEM profiles on Windows"]
fn ready_subset_preserves_rejected_receipts_and_worker_index_mapping() {
    let manifest = PathBuf::from(
        std::env::var_os("SLICECRAFT_QIDI_MANIFEST").expect("installed QIDI manifest"),
    );
    let original_manifest = fs::read(&manifest).unwrap();
    let bundle = call(&Context::local(), "profiles_assemble_qidi", json!({
        "manifest": manifest, "machine":"X-Plus 5 0.4 nozzle", "process":"0.20mm Standard @X-Plus 5",
        "filaments":["Generic PLA @Qidi X-Plus 5 0.4 nozzle","Generic PETG @Qidi X-Plus 5 0.4 nozzle","Generic ABS @Qidi X-Plus 5 0.4 nozzle"],"nozzle":"0.4"
    })).unwrap();
    let root = Scratch(std::env::temp_dir().join(format!(
            "sc-preflight-ui-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        )));
    fs::create_dir(&root.0).unwrap();
    let out = root.0.join("out");
    fs::create_dir(&out).unwrap();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../tests/fixtures/bambu-mixed-three.3mf");
    let bytes = fs::read(fixture).unwrap();
    let a = root.0.join("a.3mf");
    let bad = root.0.join("broken.3mf");
    let b = root.0.join("b.3mf");
    let unsupported = root.0.join("notes.txt");
    let bundle_path = root.0.join("bundle.json");
    fs::write(&a, &bytes).unwrap();
    fs::write(&bad, b"not a 3mf archive").unwrap();
    fs::write(&b, &bytes).unwrap();
    fs::write(&unsupported, b"unsupported").unwrap();
    let bundle_bytes = serde_json::to_vec(&bundle).unwrap();
    fs::write(&bundle_path, &bundle_bytes).unwrap();
    let ctx = Context::confined(&root.0, &root.0).unwrap();
    let preview = preview_ready(
        Context::confined(&root.0, &root.0).unwrap(),
        vec![a.clone(), bad.clone(), b.clone(), unsupported.clone()],
        bundle_path.clone(),
        out.clone(),
        "qidi".into(),
    )
    .unwrap();
    assert_eq!(preview.intake()["accepted_count"], 3);
    assert_eq!(preview.intake()["items"][3]["status"], "unsupported");
    let report = preview.preflight().unwrap().clone();
    assert_eq!(report["total"], 3);
    assert_eq!(report["ready"], 2);
    assert_eq!(report["rejected"], 1);
    assert_eq!(report["items"][1]["status"], "rejected");
    assert_eq!(report["items"][1]["stage"], "conversion_plan");
    assert_eq!(
        preview
            .planned()
            .iter()
            .map(|x| x.plan_index)
            .collect::<Vec<_>>(),
        vec![0, 2]
    );
    assert_eq!(fs::read_dir(&out).unwrap().count(), 0);
    let first = preview.planned()[0].destination.clone();
    let second = preview.planned()[1].destination.clone();
    fs::write(&second, b"keep existing").unwrap();
    let (ticket, worker) = preview.into_planned_worker().unwrap();
    assert_eq!(ticket.preflight(), Some(&report));
    assert_eq!(ticket.snapshot().unwrap().phase, BatchPhase::Queued);
    let result = worker.execute().unwrap();
    let view = ticket.snapshot().unwrap();
    assert_eq!(view.completed, 2);
    assert_eq!(view.succeeded(), 1);
    assert_eq!(view.failed(), 1);
    assert_eq!(view.rows[0].planned.plan_index, 0);
    assert_eq!(view.rows[1].planned.plan_index, 2);
    assert_eq!(view.rows[1].phase, RowPhase::Failed);
    assert_eq!(result["items"][1]["error"]["code"], "destination_exists");
    assert_eq!(ticket.preflight(), Some(&report));
    assert_eq!(fs::read(&second).unwrap(), b"keep existing");
    let original = call(&ctx, "project_inspect", json!({"source":a})).unwrap();
    let reopened = call(&ctx, "project_inspect", json!({"source":first})).unwrap();
    for k in ["vertices", "triangles", "objects", "instances"] {
        assert_eq!(original[k], reopened[k]);
    }
    assert_eq!(reopened["slice_caches"], 0);
    assert_eq!(fs::read(&a).unwrap(), bytes);
    assert_eq!(fs::read(&b).unwrap(), bytes);
    assert_eq!(fs::read(&bad).unwrap(), b"not a 3mf archive");
    assert_eq!(fs::read(&bundle_path).unwrap(), bundle_bytes);
    assert_eq!(fs::read(&manifest).unwrap(), original_manifest);
    assert_eq!(fs::read_dir(&out).unwrap().count(), 2);
    eprintln!("SC_BATCH_PREFLIGHT_READY_SUBSET_PASS");
}
