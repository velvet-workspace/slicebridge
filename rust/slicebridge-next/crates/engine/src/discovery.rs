//! Discover installed OEM manifest roots without launching slicers or modifying presets.
use super::{decode, error, profiles, CommandError, Context};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct DiscoveryInput {
    /// Optional installation parent directories or individual installation directories.
    /// Local mode defaults to Windows installation roots; confined mode defaults to its read root.
    #[serde(default)]
    roots: Vec<PathBuf>,
}

fn directory_within(path: &Path, root: &Path) -> Option<PathBuf> {
    let path = path.canonicalize().ok()?;
    (path.is_dir() && path.starts_with(root)).then_some(path)
}

fn default_roots(ctx: &Context) -> Vec<PathBuf> {
    if let Some(root) = &ctx.read_root {
        return vec![root.clone()];
    }
    let mut roots = Vec::new();
    for key in ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"] {
        if let Some(path) = std::env::var_os(key) {
            roots.push(PathBuf::from(path));
        }
    }
    if let Some(path) = std::env::var_os("LOCALAPPDATA") {
        roots.push(PathBuf::from(path).join("Programs"));
    }
    roots
}

pub(super) fn discover(ctx: &Context, value: Value) -> Result<Value, CommandError> {
    let input: DiscoveryInput = decode(value)?;
    let explicit = !input.roots.is_empty();
    let roots = if explicit {
        input.roots
    } else {
        default_roots(ctx)
    };
    let mut scanned = BTreeSet::new();
    let mut seen = BTreeSet::new();
    let mut installations = Vec::new();
    let mut rejected = Vec::new();
    for requested in roots {
        let root = match requested.canonicalize() {
            Ok(p) if p.is_dir() => p,
            _ if !explicit => continue,
            _ => {
                return Err(error(
                    "invalid_discovery_root",
                    requested.display().to_string(),
                ))
            }
        };
        if ctx.read_root.as_ref().is_some_and(|r| !root.starts_with(r)) {
            return Err(error(
                "outside_read_root",
                "Discovery root is outside the automation read root",
            ));
        }
        if !scanned.insert(root.clone()) {
            continue;
        }
        let children = fs::read_dir(&root).map_err(|e| error("discovery_read", e.to_string()))?;
        let mut candidates = BTreeSet::from([root.clone()]);
        for child in children {
            let child = child.map_err(|e| error("discovery_read", e.to_string()))?;
            if let Some(dir) = directory_within(&child.path(), &root) {
                candidates.insert(dir.clone());
                // Installed applications may sit below a publisher directory.
                // Inspect at most one additional level, never recurse through
                // an existing application's resource tree or leave the root.
                if directory_within(&dir.join("resources").join("profiles"), &dir).is_none() {
                    if let Ok(entries) = fs::read_dir(&dir) {
                        for entry in entries.flatten() {
                            if let Some(nested) = directory_within(&entry.path(), &dir) {
                                candidates.insert(nested);
                            }
                        }
                    }
                }
            }
        }
        for install in candidates {
            let Some(profile_dir) =
                directory_within(&install.join("resources").join("profiles"), &install)
            else {
                continue;
            };
            if !seen.insert(profile_dir.clone()) {
                continue;
            }
            let mut manifests = Vec::new();
            let mut shared_filament_libraries = Vec::new();
            let files =
                fs::read_dir(&profile_dir).map_err(|e| error("discovery_read", e.to_string()))?;
            let mut paths = BTreeSet::new();
            for file in files {
                let file = file
                    .map_err(|e| error("discovery_read", e.to_string()))?
                    .path();
                if !file
                    .extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case("json"))
                {
                    continue;
                }
                if let Ok(path) = file.canonicalize() {
                    if path.starts_with(&profile_dir) && path.is_file() {
                        paths.insert(path);
                    }
                }
            }
            for path in paths {
                // Reuse the same manifest parser and automation boundary as profiles_catalog.
                match profiles::catalog(ctx, json!({"manifest": path})) {
                    Ok(catalog) if catalog["vendor"] == "OrcaFilamentLibrary" => {
                        let directory = path.with_extension("");
                        if directory_within(&directory, &profile_dir).is_some() {
                            shared_filament_libraries.push(json!({
                                "path": path, "directory": directory, "vendor": catalog["vendor"],
                                "version": catalog["version"], "counts": catalog["counts"]
                            }));
                        } else {
                            rejected.push(json!({"path": path, "code": "vendor_dir_missing",
                                "message": "Shared filament library directory missing or outside profile root"}));
                        }
                    }
                    Ok(catalog) => manifests.push(json!({
                        "path": path, "vendor": catalog["vendor"], "version": catalog["version"],
                        "counts": catalog["counts"]
                    })),
                    Err(e) => {
                        rejected.push(json!({"path": path, "code": e.code, "message": e.message}))
                    }
                }
            }
            if !manifests.is_empty() {
                installations.push(json!({
                    "installation_root": install, "profile_root": profile_dir,
                    "manifests": manifests,
                    "shared_filament_libraries": shared_filament_libraries
                }));
            }
        }
    }
    Ok(json!({
        "scanned_roots": scanned,
        "installations": installations,
        "rejected_manifests": rejected,
        "conversion_readiness": "not_validated",
        "executable_readiness": "not_validated"
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovers_nested_publisher_installations_without_recursive_scan() {
        let base = std::env::temp_dir().join(format!(
            "slicecraft-nested-discovery-{}",
            std::process::id()
        ));
        fs::create_dir(&base).unwrap();
        let manifest = r#"{"name":"Vendor","version":"1","machine_model_list":[],"machine_list":[],"process_list":[],"filament_list":[]}"#;
        for path in [
            "Direct App",
            "Publisher/Nested App",
            "Publisher/Other/Too Deep",
        ] {
            let profiles = base.join(path).join("resources").join("profiles");
            fs::create_dir_all(&profiles).unwrap();
            fs::write(profiles.join("Vendor.json"), manifest).unwrap();
        }
        let ctx = Context::confined(&base, &base).unwrap();
        let result = discover(&ctx, json!({})).unwrap();
        let installations = result["installations"].as_array().unwrap();
        assert_eq!(installations.len(), 2);
        let nested = base
            .join("Publisher")
            .join("Nested App")
            .canonicalize()
            .unwrap();
        assert!(installations
            .iter()
            .any(|item| item["installation_root"] == json!(nested)));
        let explicit = discover(&ctx, json!({"roots":[base, nested]})).unwrap();
        assert_eq!(explicit["installations"].as_array().unwrap().len(), 2);
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn finds_only_valid_manifests_in_installation_layout_and_respects_root() {
        let base =
            std::env::temp_dir().join(format!("slicecraft-discovery-{}", std::process::id()));
        fs::create_dir(&base).unwrap();
        let profiles = base.join("Vendor App").join("resources").join("profiles");
        fs::create_dir_all(&profiles).unwrap();
        let good = r#"{"name":"Vendor","version":"1","machine_model_list":[],"machine_list":[],"process_list":[],"filament_list":[]}"#;
        fs::write(profiles.join("Vendor.json"), good).unwrap();
        fs::write(profiles.join("blacklist.json"), "{}").unwrap();
        fs::create_dir_all(profiles.join("OrcaFilamentLibrary/filament")).unwrap();
        fs::write(profiles.join("OrcaFilamentLibrary.json"),
            r#"{"name":"OrcaFilamentLibrary","version":"1","filament_list":[{"name":"PLA","sub_path":"filament/pla.json"}]}"#).unwrap();
        fs::write(
            profiles.join("Incomplete.json"),
            r#"{"name":"Incomplete","version":"1","filament_list":[]}"#,
        )
        .unwrap();
        fs::write(base.join("not_an_installation.json"), good).unwrap();
        let ctx = Context::confined(&base, &base).unwrap();
        let result = discover(&ctx, json!({})).unwrap();
        let denied = discover(&ctx, json!({"roots":[base.parent().unwrap()]})).unwrap_err();
        fs::remove_dir_all(&base).unwrap();
        assert_eq!(result["installations"].as_array().unwrap().len(), 1);
        assert_eq!(
            result["installations"][0]["manifests"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            result["installations"][0]["manifests"][0]["vendor"],
            "Vendor"
        );
        assert_eq!(
            result["installations"][0]["shared_filament_libraries"][0]["counts"]["materials"],
            1
        );
        assert_eq!(
            result["installations"][0]["shared_filament_libraries"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(result["rejected_manifests"].as_array().unwrap().len(), 2);
        assert_eq!(denied.code, "outside_read_root");
    }
}
