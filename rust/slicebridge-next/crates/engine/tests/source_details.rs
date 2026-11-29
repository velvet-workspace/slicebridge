#[path = "../src/source_details.rs"]
mod source_details;

use source_details::inspect_source;
use std::path::{Path, PathBuf};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../tests/fixtures")
        .join(name)
}

#[test]
fn one_color_reports_source_metadata_and_assumed_nozzle_without_writes() {
    let path = fixture("bambu-one-color.3mf");
    let before = std::fs::read(&path).unwrap();
    let details = inspect_source(&path).unwrap();
    assert_eq!(details.geometry.vertices, 4);
    assert_eq!(details.geometry.triangles, 4);
    assert_eq!(details.geometry.printer_model, "Bambu Lab A1");
    assert_eq!(details.metadata.plates, 1);
    assert_eq!(details.metadata.printer_model_id, "C13");
    assert_eq!(details.metadata.filaments.len(), 1);
    let filament = &details.metadata.filaments[0];
    assert_eq!(filament.id, 1);
    assert_eq!(filament.color, "#FF0000");
    assert_eq!(filament.material, "PLA");
    assert_eq!(filament.used_m, 1.0);
    assert_eq!(filament.used_g, 3.0);
    assert_eq!(details.nozzle.source_nozzle, "0.4");
    assert_eq!(details.nozzle.source_nozzle_source, "assumed_default");
    assert!(details.nozzle.source_nozzle_assumed);
    assert_eq!(details.metadata_kind, "normalized_source_metadata");
    assert!(details.metadata_note.contains("not measured"));
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn explicit_nozzle_and_mixed_materials_keep_provenance_and_order() {
    let details = inspect_source(&fixture("bambu-mixed-nozzle-0.2.3mf")).unwrap();
    assert_eq!(details.nozzle.source_nozzle, "0.2");
    assert_eq!(details.nozzle.source_nozzle_source, "nozzle_diameter");
    assert!(!details.nozzle.source_nozzle_assumed);
    let materials = details
        .metadata
        .filaments
        .iter()
        .map(|f| (f.id, f.material.as_str(), f.color.as_str()))
        .collect::<Vec<_>>();
    assert_eq!(
        materials,
        vec![
            (1, "PLA", "#FF0000"),
            (2, "PETG", "#00FF00"),
            (3, "ABS", "#0000FF")
        ]
    );
    let wire = serde_json::to_value(&details).unwrap();
    assert_eq!(wire["metadata"]["filaments"][1]["type"], "PETG");
    assert_eq!(wire["nozzle"]["source_nozzle_assumed"], false);
}

#[test]
fn bad_paths_are_rejected() {
    let wrong = fixture("not-a-project.txt");
    assert!(inspect_source(&wrong).unwrap_err().contains(".3mf"));
    let missing = fixture("nonexistent-slicecraft-source-details.3mf");
    assert!(inspect_source(&missing)
        .unwrap_err()
        .starts_with("Source details:"));
}
