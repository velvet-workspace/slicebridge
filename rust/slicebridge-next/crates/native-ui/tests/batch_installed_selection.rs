//! Windows product-path acceptance: select installed OEM profiles once, then
//! preview and convert through the shared engine without an intermediate bundle.
#[path = "../src/batch_workflow.rs"]
mod batch_workflow;
use batch_workflow::{preview_ready_installed, BatchPhase, RowPhase};
use serde_json::json;
use slicebridge_next_engine::{batch_preview::InstalledSelection, call, Context};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

#[test]
#[ignore = "requires actual installed QIDI OEM profiles on Windows"]
fn installed_selection_preview_executes_without_bundle() {
    assert!(cfg!(windows), "Windows acceptance only");
    let manifest = PathBuf::from(
        std::env::var_os("SLICECRAFT_QIDI_MANIFEST").expect("installed QIDI manifest"),
    );
    let manifest_bytes = fs::read(&manifest).unwrap();
    let selection = InstalledSelection {
        manifest: manifest.clone(),
        machine: "X-Plus 5 0.4 nozzle".into(),
        process: "0.20mm Standard @X-Plus 5".into(),
        filaments: vec!["QIDI PLA Rapido @Qidi X-Plus 5 0.4 nozzle".into()],
        nozzle: "0.4".into(),
    };
    let root = std::env::temp_dir().join(format!(
        "sc-ui-installed-batch-{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    let out = root.join("out");
    fs::create_dir(&out).unwrap();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../tests/fixtures/bambu-one-color.3mf");
    let bytes = fs::read(fixture).unwrap();
    let source = root.join("source.3mf");
    let bad = root.join("bad.3mf");
    fs::write(&source, &bytes).unwrap();
    fs::write(&bad, b"not a 3mf archive").unwrap();

    let preview = preview_ready_installed(
        Context::local(),
        vec![source.clone(), bad.clone()],
        selection,
        out.clone(),
        "qidi".into(),
    )
    .unwrap();
    let report = preview.preflight().unwrap().clone();
    assert_eq!(report["total"], 2);
    assert_eq!(report["ready"], 1);
    assert_eq!(report["rejected"], 1);
    assert_eq!(preview.planned()[0].plan_index, 0);
    assert_eq!(fs::read_dir(&out).unwrap().count(), 0);
    let destination = preview.planned()[0].destination.clone();
    let (ticket, worker) = preview.into_planned_worker().unwrap();
    assert_eq!(ticket.snapshot().unwrap().phase, BatchPhase::Queued);
    let result = worker.execute().unwrap();
    assert_eq!(result["succeeded"], 1, "{result}");
    let view = ticket.snapshot().unwrap();
    assert_eq!(view.phase, BatchPhase::Complete);
    assert_eq!(view.rows[0].phase, RowPhase::Succeeded);
    assert_eq!(ticket.preflight(), Some(&report));

    let ctx = Context::local();
    let original = call(&ctx, "project_inspect", json!({"source":source})).unwrap();
    let reopened = call(&ctx, "project_inspect", json!({"source":destination})).unwrap();
    for k in ["vertices", "triangles", "objects", "instances"] {
        assert_eq!(original[k], reopened[k]);
    }
    assert_eq!(reopened["slice_caches"], 0);
    assert_eq!(fs::read(&source).unwrap(), bytes);
    assert_eq!(fs::read(&bad).unwrap(), b"not a 3mf archive");
    assert_eq!(fs::read(&manifest).unwrap(), manifest_bytes);
    assert_eq!(fs::read_dir(&root).unwrap().count(), 3);
    assert_eq!(fs::read_dir(&out).unwrap().count(), 1);
    eprintln!("SC_UI_INSTALLED_BATCH_PASS retained={}", destination.display());
}
