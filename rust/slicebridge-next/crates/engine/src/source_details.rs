//! Read-only projection of the proven 3MF source inspection APIs.
//! The registry handler must validate the path with Context::read_file first.
//! Source metadata is descriptive, not OEM compatibility or measured usage.
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Serialize)]
pub struct SourceGeometry {
    pub vertices: u64,
    pub triangles: u64,
    pub objects: u64,
    pub instances: u64,
    pub slice_caches: u64,
    pub printer_model: String,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct SourceFilament {
    pub id: u32,
    pub color: String,
    #[serde(rename = "type")]
    pub material: String,
    pub used_m: f64,
    pub used_g: f64,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct SourceMetadata {
    pub plates: u64,
    pub filaments: Vec<SourceFilament>,
    pub printer_model_id: String,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct SourceNozzle {
    pub source_nozzle: String,
    pub source_nozzle_source: String,
    pub source_nozzle_assumed: bool,
}

#[derive(Debug, Serialize)]
pub struct SourceDetails {
    pub geometry: SourceGeometry,
    pub metadata: SourceMetadata,
    pub nozzle: SourceNozzle,
    pub metadata_kind: &'static str,
    pub metadata_note: &'static str,
}

/// Inspect an editable 3MF after caller-side read-root validation.
/// This does not write files or verify target printer/material compatibility.
/// Basic geometry-only inspection remains available for files without material metadata.
pub fn inspect_source(path: &Path) -> Result<SourceDetails, String> {
    if !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("3mf"))
    {
        return Err("Expected a .3mf file".into());
    }
    let (facts, summary) = slicebridge_3mf_probe::inspect_source_details(path)
        .map_err(|e| format!("Source details: {e}"))?;
    let metadata = serde_json::from_value::<SourceMetadata>(summary)
        .map_err(|e| format!("Source metadata contract: {e}"))?;
    let nozzle = slicebridge_3mf_probe::inspect_source_nozzle(path)
        .map_err(|e| format!("Source nozzle: {e}"))?;
    let nozzle = serde_json::from_value::<SourceNozzle>(nozzle)
        .map_err(|e| format!("Source nozzle contract: {e}"))?;
    Ok(SourceDetails {
        geometry: SourceGeometry {
            vertices: facts.vertices,
            triangles: facts.triangles,
            objects: facts.objects,
            instances: facts.instances,
            slice_caches: facts.slice_caches,
            printer_model: facts.printer_model,
        },
        metadata,
        nozzle,
        metadata_kind: "normalized_source_metadata",
        metadata_note: "Source metadata may contain probe defaults for missing color, material or usage. Plate count zero may mean unavailable. Usage is source-reported, not measured or reserved inventory. No target compatibility is implied.",
    })
}
