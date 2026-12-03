//! Integration tests for the read-only output planner. The module is compiled
//! straight from src so it can be verified before registry wiring exists.
#[path = "../src/output_plan.rs"]
mod output_plan;

use output_plan::{
    check_output_file_name, plan_outputs, validate_target_slug, OutputPlanInput, PlanItem,
    PlanOutcome, MAX_SOURCES, PREVIEW_NOTICE,
};
use std::fs;
use std::path::{Path, PathBuf};

/// Unique temp tree removed on drop, even when an assertion fails.
struct TempTree(PathBuf);

impl TempTree {
    fn new(label: &str) -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        use std::time::{SystemTime, UNIX_EPOCH};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "sc-output-plan-{}-{}-{}-{}",
            std::process::id(),
            nonce,
            NEXT.fetch_add(1, Ordering::Relaxed),
            label
        ));
        fs::create_dir(&root).unwrap();
        TempTree(root)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn file(&self, rel: &str, bytes: &[u8]) -> PathBuf {
        let path = self.0.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
        path
    }

    fn dir(&self, rel: &str) -> PathBuf {
        let path = self.0.join(rel);
        fs::create_dir_all(&path).unwrap();
        path
    }
}

impl Drop for TempTree {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn input(sources: Vec<PathBuf>, dir: &Path, slug: &str) -> OutputPlanInput {
    OutputPlanInput {
        sources,
        output_dir: dir.to_path_buf(),
        target_slug: slug.to_owned(),
    }
}

fn planned_name(item: &PlanItem) -> String {
    match &item.outcome {
        PlanOutcome::Planned { file_name, .. } => file_name.clone(),
        other => panic!("expected planned item, got {other:?}"),
    }
}

fn rejected_code(item: &PlanItem) -> &'static str {
    match &item.outcome {
        PlanOutcome::Rejected { error } => error.code,
        other => panic!("expected rejected item, got {other:?}"),
    }
}

/// Sorted directory listing, used to prove planning created nothing.
fn listing(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn same_basename_in_different_folders_gets_ordinal_suffix() {
    let t = TempTree::new("same-basename");
    let a = t.file("a/x.3mf", b"a");
    let b = t.file("b/x.3mf", b"b");
    let out = t.dir("out");

    let plan = plan_outputs(&input(vec![a, b], &out, "v1")).unwrap();

    assert_eq!(plan.total, 2);
    assert_eq!(plan.planned, 2);
    assert_eq!(plan.rejected, 0);
    assert_eq!(planned_name(&plan.items[0]), "x-v1.3mf");
    assert_eq!(planned_name(&plan.items[1]), "x-v1-2.3mf");
}

#[test]
fn existing_output_and_case_collisions_are_disambiguated() {
    let t = TempTree::new("existing-case");
    let out = t.dir("out");
    let existing = t.file("out/x-v1.3mf", b"existing output");
    let src_x = t.file("src/x.3mf", b"x");
    let src_doc = t.file("src/Doc.3mf", b"doc");
    let src_lower = t.file("other/doc.3mf", b"doc lower");

    let plan = plan_outputs(&input(vec![src_x, src_doc, src_lower], &out, "v1")).unwrap();

    assert_eq!(planned_name(&plan.items[0]), "x-v1-2.3mf");
    assert_eq!(planned_name(&plan.items[1]), "Doc-v1.3mf");
    // Same name ignoring case within one batch must not produce a second candidate.
    assert_eq!(planned_name(&plan.items[2]), "doc-v1-2.3mf");
    assert_eq!(fs::read(&existing).unwrap(), b"existing output");
    assert_eq!(listing(&out), vec!["x-v1.3mf"]);
}

#[test]
fn source_is_never_planned_as_its_own_output_alias() {
    let t = TempTree::new("alias");
    let both = t.dir("both");
    let first = t.file("both/x.3mf", b"first");
    let second = t.file("both/x-v1.3mf", b"second");

    let plan = plan_outputs(&input(vec![first, second], &both, "v1")).unwrap();

    // "x-v1.3mf" is the second selected source itself, so it cannot be an output.
    assert_eq!(planned_name(&plan.items[0]), "x-v1-2.3mf");
    assert_eq!(planned_name(&plan.items[1]), "x-v1-v1.3mf");
    assert_eq!(fs::read(both.join("x-v1.3mf")).unwrap(), b"second");
}

#[test]
fn unsafe_and_malformed_slugs_are_typed_errors() {
    let t = TempTree::new("slugs");
    let out = t.dir("out");
    let src = t.file("src/x.3mf", b"x");
    let bad = [
        String::new(),
        "a/b".to_owned(),
        "..".to_owned(),
        "a\\b".to_owned(),
        "a b".to_owned(),
        "ümlaut".to_owned(),
        "dot.dot".to_owned(),
        "x".repeat(49),
    ];
    for slug in &bad {
        assert_eq!(
            validate_target_slug(slug).unwrap_err().code,
            "invalid_target_slug",
            "slug {slug:?}"
        );
        let err = plan_outputs(&input(vec![src.clone()], &out, slug)).unwrap_err();
        assert_eq!(err.code, "invalid_target_slug", "slug {slug:?}");
    }
    validate_target_slug(&"x".repeat(48)).unwrap();
    validate_target_slug("a-B_9").unwrap();
    assert_eq!(listing(&out), Vec::<String>::new());
}

#[test]
fn overall_list_and_directory_errors_are_typed() {
    let t = TempTree::new("overall");
    let out = t.dir("out");
    let src = t.file("src/x.3mf", b"x");
    let file_as_dir = t.file("plain.txt", b"not a directory");

    let empty = plan_outputs(&input(Vec::new(), &out, "v1")).unwrap_err();
    assert_eq!(empty.code, "invalid_source_list");

    let too_many: Vec<PathBuf> = (0..=MAX_SOURCES)
        .map(|i| PathBuf::from(format!("missing-{i}.3mf")))
        .collect();
    let err = plan_outputs(&input(too_many, &out, "v1")).unwrap_err();
    assert_eq!(err.code, "invalid_source_list");

    let missing_dir = t.path().join("no-such-output");
    let err = plan_outputs(&input(vec![src.clone()], &missing_dir, "v1")).unwrap_err();
    assert_eq!(err.code, "invalid_output_dir");

    let err = plan_outputs(&input(vec![src], &file_as_dir, "v1")).unwrap_err();
    assert_eq!(err.code, "invalid_output_dir");
}

#[test]
fn exactly_max_sources_is_accepted_and_repeats_are_duplicates() {
    let t = TempTree::new("max-sources");
    let out = t.dir("out");
    let src = t.file("src/x.3mf", b"x");

    let plan = plan_outputs(&input(vec![src; MAX_SOURCES], &out, "v1")).unwrap();

    assert_eq!(plan.total, MAX_SOURCES);
    assert_eq!(plan.planned, 1);
    assert_eq!(plan.rejected, MAX_SOURCES - 1);
    assert_eq!(rejected_code(&plan.items[1]), "duplicate_source");
    assert_eq!(listing(&out), Vec::<String>::new());
}

#[test]
fn per_source_receipts_keep_order_and_explain_each_rejection() {
    let t = TempTree::new("receipts");
    let out = t.dir("out");
    let good = t.file("src/x.3mf", b"x");
    let notes = t.file("src/notes.txt", b"text");
    let folder = t.dir("src/folder.3mf");
    let missing = t.path().join("absent.3mf");

    let plan = plan_outputs(&input(
        vec![missing, good.clone(), notes, folder, good],
        &out,
        "v1",
    ))
    .unwrap();

    let codes: Vec<&str> = plan
        .items
        .iter()
        .map(|item| match &item.outcome {
            PlanOutcome::Planned { .. } => "planned",
            PlanOutcome::Rejected { error } => error.code,
        })
        .collect();
    assert_eq!(
        codes,
        vec![
            "source_missing",
            "planned",
            "source_wrong_extension",
            "source_not_regular_file",
            "duplicate_source",
        ]
    );
    for (i, item) in plan.items.iter().enumerate() {
        assert_eq!(item.index, i);
    }
    assert_eq!(plan.planned, 1);
    assert_eq!(plan.rejected, 4);
}

#[test]
fn unicode_stem_is_kept_and_extension_is_normalized() {
    let t = TempTree::new("unicode");
    let out = t.dir("out");
    let src = t.file("src/Жук-日本.3MF", b"x");

    let plan = plan_outputs(&input(vec![src], &out, "v1")).unwrap();

    assert_eq!(planned_name(&plan.items[0]), "Жук-日本-v1.3mf");
}

#[test]
fn unsafe_output_names_are_rejected_by_the_name_check() {
    for name in [
        "con.3mf",
        "aux.dot-v1.3mf",
        "LPT1.x.3mf",
        "COM\u{00b9}.3mf",
        "LPT\u{00b2}.x.3mf",
        "a:b-v1.3mf",
        "a\u{7}-v1.3mf",
        "x.3mf.",
        "x.3mf ",
        "a/b.3mf",
    ] {
        assert_eq!(
            check_output_file_name(name).unwrap_err().code,
            "invalid_output_name",
            "name {name:?}"
        );
    }
    check_output_file_name("CON-v1.3mf").unwrap();
    check_output_file_name("Жук-日本-v1.3mf").unwrap();
}

#[test]
fn component_length_limit_is_enforced() {
    let at_limit = format!("{}.3mf", "a".repeat(251));
    let over_limit = format!("{}.3mf", "a".repeat(252));
    check_output_file_name(&at_limit).unwrap();
    assert_eq!(
        check_output_file_name(&over_limit).unwrap_err().code,
        "name_too_long"
    );
}

#[cfg(windows)]
#[test]
fn long_legal_source_names_get_unique_bounded_output_names() {
    let t = TempTree::new("long-source");
    let out = t.dir("out");
    // 255 UTF-16 units including extension; the target suffix would overflow.
    let stem = format!("{}\u{1f680}{}", "a".repeat(240), "b".repeat(9));
    let name = format!("{stem}.3mf");
    assert_eq!(name.encode_utf16().count(), 255);
    let a = t.file(&format!("a/{name}"), b"first");
    let b = t.file(&format!("b/{name}"), b"second");
    let request = input(vec![a.clone(), b.clone()], &out, "target-v1");
    let plan = plan_outputs(&request).unwrap();
    assert_eq!(plan.planned, 2, "{plan:?}");
    let first = planned_name(&plan.items[0]);
    let second = planned_name(&plan.items[1]);
    assert!(first.ends_with("-target-v1.3mf"));
    assert!(second.ends_with("-target-v1-2.3mf"));
    for name in [&first, &second] {
        assert!(name.encode_utf16().count() <= 255);
        check_output_file_name(name).unwrap();
    }
    assert_eq!(listing(&out), Vec::<String>::new());
    assert_eq!(fs::read(&a).unwrap(), b"first");
    assert_eq!(fs::read(&b).unwrap(), b"second");
    assert_eq!(plan, plan_outputs(&request).unwrap());
    // A later plan must disambiguate against an existing file, too.
    let existing = t.file(&format!("out/{first}"), b"keep");
    let next = plan_outputs(&request).unwrap();
    assert_eq!(next.planned, 2);
    assert_eq!(planned_name(&next.items[0]), second);
    assert!(planned_name(&next.items[1]).ends_with("-target-v1-3.3mf"));
    assert_eq!(fs::read(existing).unwrap(), b"keep");
}

#[test]
fn reserved_device_stem_is_rejected_per_source() {
    let t = TempTree::new("reserved");
    let out = t.dir("out");
    let src = t.file("src/aux.dot.3mf", b"x");

    let plan = plan_outputs(&input(vec![src], &out, "v1")).unwrap();

    assert_eq!(rejected_code(&plan.items[0]), "invalid_output_name");
}

#[test]
fn sources_and_output_directory_are_untouched_and_no_files_appear() {
    let t = TempTree::new("untouched");
    let out = t.dir("out");
    let keep = t.file("out/keep.txt", b"unrelated");
    let a = t.file("src/a.3mf", b"source a bytes");
    let b = t.file("src/b.3mf", b"source b bytes");
    let before_out = listing(&out);
    let before_src = listing(&t.path().join("src"));

    let plan = plan_outputs(&input(vec![a.clone(), b.clone()], &out, "v1")).unwrap();

    assert_eq!(plan.notice, PREVIEW_NOTICE);
    assert_eq!(planned_name(&plan.items[0]), "a-v1.3mf");
    assert_eq!(listing(&out), before_out);
    assert_eq!(listing(&t.path().join("src")), before_src);
    assert_eq!(fs::read(&a).unwrap(), b"source a bytes");
    assert_eq!(fs::read(&b).unwrap(), b"source b bytes");
    assert_eq!(fs::read(&keep).unwrap(), b"unrelated");
}

#[test]
fn repeated_plan_is_byte_identical() {
    let t = TempTree::new("deterministic");
    let out = t.dir("out");
    t.file("out/x-v1.3mf", b"existing");
    let a = t.file("a/x.3mf", b"a");
    let b = t.file("b/x.3mf", b"b");
    let request = input(vec![a, b], &out, "v1");

    let first = serde_json::to_string(&plan_outputs(&request).unwrap()).unwrap();
    let before = listing(&out);
    let second = serde_json::to_string(&plan_outputs(&request).unwrap()).unwrap();

    assert_eq!(first, second);
    assert_eq!(listing(&out), before);
    let value: serde_json::Value = serde_json::from_str(&first).unwrap();
    assert_eq!(value["items"][0]["status"], "planned");
    assert_eq!(value["items"][0]["file_name"], "x-v1-2.3mf");
}

#[cfg(windows)]
#[test]
fn canonical_source_must_still_be_3mf() {
    use std::os::windows::fs::symlink_file;
    let t = TempTree::new("canonical-ext");
    let out = t.dir("out");
    let target = t.file("not-project.txt", b"unchanged");
    let alias = t.path().join("alias.3mf");
    match symlink_file(&target, &alias) {
        Ok(()) => {}
        Err(e) if e.raw_os_error() == Some(1314) => {
            eprintln!("SYMLINK_FIXTURE_SKIPPED_PRIVILEGE");
            return;
        }
        Err(e) => panic!("Cannot create disposable symlink: {e}"),
    }
    let plan = plan_outputs(&input(vec![alias.clone()], &out, "qidi")).unwrap();
    fs::remove_file(alias).unwrap();
    assert_eq!(plan.planned, 0);
    assert_eq!(rejected_code(&plan.items[0]), "source_wrong_extension");
    assert_eq!(fs::read(target).unwrap(), b"unchanged");
    eprintln!("CANONICAL_EXTENSION_FIXTURE_VERIFIED");
}

#[test]
fn planned_outputs_drive_real_batch_conversion() {
    use serde_json::json;
    use slicebridge_next_engine::{call, Context};
    let Some(bundle) = std::env::var_os("SLICECRAFT_TEST_OEM_BUNDLE") else {
        eprintln!("REAL_OEM_PLAN_BATCH_NOT_SELECTED");
        return;
    };
    let t = TempTree::new("real-batch");
    let out = t.dir("out");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../tests/fixtures/bambu-one-color.3mf");
    let source_bytes = fs::read(fixture).unwrap();
    let bundle_bytes = fs::read(bundle).unwrap();
    let a = t.file("one/project.3mf", &source_bytes);
    let b = t.file("two/project.3mf", &source_bytes);
    let profile = t.file("profile.json", &bundle_bytes);
    let plan = plan_outputs(&input(vec![a.clone(), b.clone()], &out, "qidi")).unwrap();
    assert_eq!(plan.planned, 2);
    assert!(listing(&out).is_empty());
    let items: Vec<_> = plan
        .items
        .iter()
        .map(|item| {
            let PlanOutcome::Planned { destination, .. } = &item.outcome else {
                panic!("unplanned");
            };
            json!({"source":item.source,"bundle":profile,"destination":destination})
        })
        .collect();
    let ctx = Context::confined(t.path(), t.path()).unwrap();
    let result = call(&ctx, "project_convert_batch", json!({"items":items})).unwrap();
    assert_eq!(result["succeeded"], 2);
    assert_eq!(result["failed"], 0);
    let original = call(&ctx, "project_inspect", json!({"source":a})).unwrap();
    for item in &plan.items {
        let PlanOutcome::Planned { destination, .. } = &item.outcome else {
            panic!("unplanned");
        };
        let output = call(&ctx, "project_inspect", json!({"source":destination})).unwrap();
        assert_eq!(output["vertices"], original["vertices"]);
        assert_eq!(output["triangles"], original["triangles"]);
    }
    assert_eq!(
        listing(&out),
        vec!["project-qidi-2.3mf", "project-qidi.3mf"]
    );
    assert_eq!(fs::read(&a).unwrap(), source_bytes);
    assert_eq!(fs::read(&b).unwrap(), source_bytes);
    assert_eq!(fs::read(&profile).unwrap(), bundle_bytes);
    eprintln!("ACTUAL_PLANNER_TO_BATCH_TWO_OUTPUTS_VERIFIED");
}
