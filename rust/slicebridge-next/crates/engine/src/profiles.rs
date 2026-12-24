//! Read-only OEM manifest catalog. Discovery is not proof of conversion support.
use super::{decode, error, CommandError, Context};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct CatalogInput {
    /// Explicit installed vendor manifest JSON within the permitted read root.
    manifest: PathBuf,
}

#[derive(Deserialize, Serialize)]
struct Entry {
    name: String,
    sub_path: String,
}

#[derive(Deserialize, Serialize)]
struct Manifest {
    name: String,
    version: String,
    machine_model_list: Vec<Entry>,
    machine_list: Vec<Entry>,
    process_list: Vec<Entry>,
    filament_list: Vec<Entry>,
}

fn load(path: &Path) -> Result<Manifest, CommandError> {
    let file = File::open(path).map_err(|e| error("catalog_read", e.to_string()))?;
    const LIMIT: u64 = 8 * 1024 * 1024;
    let mut bytes = Vec::new();
    file.take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| error("catalog_read", e.to_string()))?;
    if bytes.len() as u64 > LIMIT {
        return Err(error("catalog_read", "Manifest exceeds 8 MiB"));
    }
    let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
    let mut value: Value =
        serde_json::from_slice(bytes).map_err(|e| error("invalid_catalog", e.to_string()))?;
    // Orca's shared filament library is a dependency, not a printer vendor.
    // Only this exact identity permits a filament-only manifest.
    if value["name"].as_str() == Some("OrcaFilamentLibrary") {
        let object = value.as_object_mut().expect("named JSON object");
        for key in ["machine_model_list", "machine_list", "process_list"] {
            object.entry(key).or_insert_with(|| json!([]));
        }
    }
    let catalog: Manifest =
        serde_json::from_value(value).map_err(|e| error("invalid_catalog", e.to_string()))?;
    if catalog.name == "OrcaFilamentLibrary"
        && (!catalog.machine_model_list.is_empty()
            || !catalog.machine_list.is_empty()
            || !catalog.process_list.is_empty()
            || catalog.filament_list.is_empty()
            || catalog
                .filament_list
                .iter()
                .any(|entry| !entry.sub_path.starts_with("filament/")))
    {
        return Err(error(
            "invalid_catalog",
            "Invalid shared filament library entries",
        ));
    }
    if catalog.name.trim().is_empty() || catalog.version.trim().is_empty() {
        return Err(error(
            "invalid_catalog",
            "Missing vendor identity or version",
        ));
    }
    for entries in [
        &catalog.machine_model_list,
        &catalog.machine_list,
        &catalog.process_list,
        &catalog.filament_list,
    ] {
        let mut names = BTreeSet::new();
        for entry in entries {
            // Do not follow paths at discovery time. Reject absolute, traversal,
            // ADS and Windows backslash paths rather than advertise unsafe entries.
            if entry.name.trim().is_empty()
                || !names.insert(&entry.name)
                || entry.sub_path.contains('\\')
                || entry.sub_path.contains(':')
                || entry
                    .sub_path
                    .split('/')
                    .any(|s| s.is_empty() || s == "." || s == "..")
                || !entry.sub_path.to_ascii_lowercase().ends_with(".json")
            {
                return Err(error(
                    "invalid_catalog",
                    "Invalid or duplicate catalog entry",
                ));
            }
        }
    }
    Ok(catalog)
}

pub(super) fn catalog(ctx: &Context, input: Value) -> Result<Value, CommandError> {
    let input: CatalogInput = decode(input)?;
    let path = ctx.read_file(&input.manifest)?;
    let m = load(&path)?;
    Ok(json!({
        "vendor": m.name, "version": m.version,
        "counts": { "models": m.machine_model_list.len(), "machines": m.machine_list.len(),
                    "processes": m.process_list.len(), "materials": m.filament_list.len() },
        "models": m.machine_model_list, "machines": m.machine_list,
        "processes": m.process_list, "materials": m.filament_list,
        "conversion_readiness": "not_validated"
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn traversal_entries_are_rejected() {
        let dir = std::env::temp_dir().join(format!("slicecraft-catalog-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let p = dir.join("test.json");
        std::fs::write(&p, r#"{"name":"Vendor","version":"1","machine_model_list":[],"machine_list":[{"name":"bad","sub_path":"../private.json"}],"process_list":[],"filament_list":[]}"#).unwrap();
        let result = load(&p);
        std::fs::remove_file(&p).unwrap();
        std::fs::remove_dir(&dir).unwrap();
        assert_eq!(result.err().unwrap().code, "invalid_catalog");
    }
}
