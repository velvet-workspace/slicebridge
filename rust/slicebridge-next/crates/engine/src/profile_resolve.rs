//! Resolves one explicit OEM profile through its `inherits` chain. Reads only the
//! vendor JSON named by an installed manifest and local or declared bases, and reports where
//! each key came from. It judges neither printer compatibility nor conversion readiness.
use super::{decode, error, profiles, CommandError, Context};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

/// Most profiles followed in one chain, counting the requested profile itself.
const MAX_DEPTH: usize = 8;
const MAX_PROFILE_BYTES: u64 = 4 * 1024 * 1024;
/// Most sibling JSON files searched for a declared name, and the most bytes read doing so.
const MAX_SIBLINGS: usize = 2048;
const MAX_SCAN_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Deserialize, Serialize, JsonSchema, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum Category {
    Machine,
    Process,
    Filament,
}

impl Category {
    /// The list key `profiles::catalog` reports this category under.
    fn catalog_key(self) -> &'static str {
        match self {
            Category::Machine => "machines",
            Category::Process => "processes",
            Category::Filament => "materials",
        }
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ResolveInput {
    /// Explicit installed vendor manifest JSON within the permitted read root.
    manifest: PathBuf,
    /// Which manifest list declares the profile.
    category: Category,
    /// Exact profile name as the manifest lists it; inheritance is applied afterwards.
    name: String,
}

#[derive(Deserialize)]
struct Listed {
    name: String,
    sub_path: String,
}

struct Loaded {
    path: PathBuf,
    name: String,
    inherits: Option<String>,
    object: Map<String, Value>,
}

pub(super) fn resolve(ctx: &Context, input: Value) -> Result<Value, CommandError> {
    let input: ResolveInput = decode(input)?;
    if input.name.trim().is_empty() {
        return Err(error("invalid_input", "Profile name is empty"));
    }
    let manifest = ctx.read_file(&input.manifest)?;
    // The catalog owns manifest validation: identity, unique names and safe sub_paths.
    let catalog = profiles::catalog(ctx, json!({ "manifest": manifest.display().to_string() }))?;
    let listed: Vec<Listed> = serde_json::from_value(catalog[input.category.catalog_key()].clone())
        .map_err(|e| error("invalid_catalog", e.to_string()))?;
    let matches: Vec<&Listed> = listed.iter().filter(|e| e.name == input.name).collect();
    let entry = match matches.as_slice() {
        [] => {
            return Err(error(
                "unknown_profile",
                "Manifest does not list this profile",
            ))
        }
        [entry] => *entry,
        _ => {
            return Err(error(
                "ambiguous_profile",
                "Manifest lists this profile name more than once",
            ))
        }
    };

    let vendor_dir = vendor_directory(&manifest)?;
    let leaf = vendor_file(ctx, &vendor_dir, &vendor_dir.join(&entry.sub_path))?;
    let flash_filament = matches!(input.category, Category::Filament)
        && catalog["vendor"].as_str() == Some("Flashforge");
    let chain = inheritance_chain(
        ctx,
        &vendor_dir,
        leaf,
        &listed,
        input.category,
        flash_filament,
    )?;
    if chain
        .first()
        .and_then(|leaf| leaf.object.get("name"))
        .and_then(Value::as_str)
        != Some(entry.name.as_str())
    {
        return Err(error(
            "profile_identity_mismatch",
            "Leaf name does not match the manifest entry",
        ));
    }

    // Parent first, then child: a later (more derived) file replaces each top-level key,
    // so arrays and nested objects are replaced whole, never merged.
    let mut profile = Map::new();
    let mut key_origin = Map::new();
    for (index, loaded) in chain.iter().enumerate().rev() {
        for (key, value) in &loaded.object {
            if key == "inherits" {
                continue;
            }
            profile.insert(key.clone(), value.clone());
            key_origin.insert(key.clone(), json!(index));
        }
    }

    Ok(json!({
        "vendor": catalog["vendor"],
        "vendor_version": catalog["version"],
        "category": input.category,
        "name": entry.name,
        "manifest": manifest.display().to_string(),
        "chain": chain.iter().enumerate().map(|(index, loaded)| json!({
            "index": index,
            "name": loaded.name,
            "path": loaded.path.display().to_string(),
            "inherits": loaded.inherits,
        })).collect::<Vec<_>>(),
        "key_origin": key_origin,
        "profile": profile,
        "compatibility": "not_evaluated",
        "conversion_readiness": "not_validated"
    }))
}

/// The directory holding a manifest's profiles, `<dir>/<manifest stem>/`, which is how the
/// installed vendor tree is laid out. Canonical, so every profile can be checked against it.
fn vendor_directory(manifest: &Path) -> Result<PathBuf, CommandError> {
    let dir = manifest
        .with_extension("")
        .canonicalize()
        .map_err(|e| error("vendor_dir_missing", e.to_string()))?;
    if !manifest
        .parent()
        .is_some_and(|parent| dir.starts_with(parent) && dir != parent)
    {
        return Err(error(
            "outside_vendor_dir",
            "Vendor directory is outside the manifest directory",
        ));
    }
    if !dir.is_dir() {
        return Err(error(
            "vendor_dir_missing",
            "Vendor profile directory is missing",
        ));
    }
    Ok(dir)
}

/// A profile file, read through the context's read root and confined to the vendor directory.
fn vendor_file(ctx: &Context, vendor_dir: &Path, path: &Path) -> Result<PathBuf, CommandError> {
    let file = ctx.read_file(path)?;
    if !file.starts_with(vendor_dir) {
        return Err(error(
            "outside_vendor_dir",
            "Profile file is outside the vendor directory",
        ));
    }
    Ok(file)
}

/// Follows `inherits` from the leaf until a profile names no base, leaf first.
fn inheritance_chain(
    ctx: &Context,
    vendor_dir: &Path,
    leaf: PathBuf,
    listed: &[Listed],
    category: Category,
    flash_filament: bool,
) -> Result<Vec<Loaded>, CommandError> {
    let mut chain: Vec<Loaded> = Vec::new();
    let mut path = leaf;
    let mut active_vendor = vendor_dir.to_path_buf();
    let mut shared_manifest: Option<PathBuf> = None;
    loop {
        if chain.iter().any(|loaded| loaded.path == path) {
            return Err(error(
                "inherits_cycle",
                "Profile inheritance loops back on itself",
            ));
        }
        if chain.len() == MAX_DEPTH {
            return Err(error(
                "inherits_too_deep",
                format!("Inheritance chain is deeper than {MAX_DEPTH} profiles"),
            ));
        }
        let loaded = load(&path)?;
        let base = loaded.inherits.clone();
        chain.push(loaded);
        match base {
            Some(base) => {
                if let Some(manifest) = &shared_manifest {
                    path = shared_filament_base(ctx, manifest, &active_vendor, &base)?;
                } else if let Some(entry) = listed.iter().find(|entry| entry.name == base) {
                    // The validated manifest is the authority for explicitly named
                    // profiles. Real OEMs place base presets in other subdirectories.
                    let category_dir = match category {
                        Category::Machine => "machine/",
                        Category::Process => "process/",
                        Category::Filament => "filament/",
                    };
                    if !entry.sub_path.starts_with(category_dir) {
                        return Err(error(
                            "profile_identity_mismatch",
                            "Declared base is outside its profile category",
                        ));
                    }
                    path = vendor_file(ctx, &active_vendor, &active_vendor.join(&entry.sub_path))?;
                    let base_profile = load(&path)?;
                    if base_profile.object.get("name").and_then(Value::as_str)
                        != Some(base.as_str())
                    {
                        return Err(error(
                            "profile_identity_mismatch",
                            "Base name does not match its manifest entry",
                        ));
                    }
                } else {
                    match base_profile(ctx, &active_vendor, &path, &base) {
                        Ok(local) => path = local,
                        Err(err)
                            if flash_filament
                                && err.code == "missing_base"
                                && base.ends_with(" @System") =>
                        {
                            let root = vendor_dir.parent().ok_or_else(|| {
                                error("missing_base", "Missing installed profiles root")
                            })?;
                            let manifest = ctx
                                .read_file(&root.join("OrcaFilamentLibrary.json"))
                                .map_err(|err| {
                                    if err.code == "file" {
                                        error(
                                            "shared_filament_manifest_unavailable",
                                            format!("OrcaFilamentLibrary.json required for {base:?}: {}", err.message),
                                        )
                                    } else {
                                        err
                                    }
                                })?;
                            if manifest.parent() != Some(root) {
                                return Err(error(
                                    "outside_vendor_dir",
                                    "Shared manifest is outside the OEM profiles root",
                                ));
                            }
                            active_vendor = vendor_directory(&manifest).map_err(|err| {
                                if err.code == "vendor_dir_missing" {
                                    error(
                                        "shared_filament_directory_unavailable",
                                        format!("OrcaFilamentLibrary directory required for {base:?}: {}", err.message),
                                    )
                                } else {
                                    err
                                }
                            })?;
                            path = shared_filament_base(ctx, &manifest, &active_vendor, &base)?;
                            shared_manifest = Some(manifest);
                        }
                        Err(err) => return Err(err),
                    }
                }
            }
            None => return Ok(chain),
        }
    }
}

// Flash Studio declares inherited system filaments in its sibling OrcaFilamentLibrary
// manifest. The manifest has only a filament_list (not a printer/process catalog).
// Resolve exact declared entries, including its base/ directory; never search other vendors.
fn shared_filament_base(
    ctx: &Context,
    manifest: &Path,
    directory: &Path,
    name: &str,
) -> Result<PathBuf, CommandError> {
    if name.contains(['/', '\\', ':']) || name == "." || name == ".." {
        return Err(error(
            "unsafe_name",
            "Shared inheritance must name a profile",
        ));
    }
    let library = load(manifest)?;
    if library.object.get("name").and_then(Value::as_str) != Some("OrcaFilamentLibrary")
        || library
            .object
            .get("version")
            .and_then(Value::as_str)
            .is_none_or(str::is_empty)
    {
        return Err(error(
            "invalid_catalog",
            "Invalid installed shared filament library identity",
        ));
    }
    let entries: Vec<Listed> = serde_json::from_value(
        library
            .object
            .get("filament_list")
            .cloned()
            .unwrap_or(Value::Null),
    )
    .map_err(|e| error("invalid_catalog", e.to_string()))?;
    let matching: Vec<_> = entries.iter().filter(|entry| entry.name == name).collect();
    let [entry] = matching.as_slice() else {
        return Err(error(
            if matching.is_empty() {
                "missing_base"
            } else {
                "ambiguous_base"
            },
            format!("Expected exactly one shared filament entry {name:?}"),
        ));
    };
    let relative = &entry.sub_path;
    if !relative.starts_with("filament/")
        || relative.contains(['\\', ':'])
        || relative
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
        || !relative.ends_with(".json")
    {
        return Err(error("unsafe_name", "Invalid shared filament entry path"));
    }
    let path = vendor_file(ctx, directory, &directory.join(relative)).map_err(|err| {
        if err.code == "file" {
            error(
                "shared_filament_profile_unavailable",
                format!("OrcaFilamentLibrary profile {name:?}: {}", err.message),
            )
        } else {
            err
        }
    })?;
    let loaded = load(&path)?;
    if loaded.object.get("name").and_then(Value::as_str) != Some(name)
        || loaded.object.get("type").and_then(Value::as_str) != Some("filament")
    {
        return Err(error(
            "profile_identity_mismatch",
            "Shared base identity does not match its manifest",
        ));
    }
    Ok(path)
}

fn load(path: &Path) -> Result<Loaded, CommandError> {
    let file = File::open(path).map_err(|e| error("profile_read", e.to_string()))?;
    let mut bytes = Vec::new();
    file.take(MAX_PROFILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| error("profile_read", e.to_string()))?;
    if bytes.len() as u64 > MAX_PROFILE_BYTES {
        return Err(error("profile_read", "Profile exceeds 4 MiB"));
    }
    let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
    let value: Value =
        serde_json::from_slice(bytes).map_err(|e| error("invalid_profile", e.to_string()))?;
    let Value::Object(object) = value else {
        return Err(error("invalid_profile", "Profile is not a JSON object"));
    };
    let inherits = match object.get("inherits") {
        None => None,
        Some(Value::String(base)) if base.trim().is_empty() => None,
        Some(Value::String(base)) => Some(base.clone()),
        Some(_) => return Err(error("invalid_profile", "inherits must be a string")),
    };
    let name = match object.get("name").and_then(Value::as_str) {
        Some(name) => name.to_owned(),
        None => path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default()
            .to_owned(),
    };
    Ok(Loaded {
        path: path.to_path_buf(),
        name,
        inherits,
        object,
    })
}

/// The base named by `inherits`: the profile in the child's own directory whose file name is
/// exactly that name. Names are never joined into a path, so they cannot leave that directory.
fn base_profile(
    ctx: &Context,
    vendor_dir: &Path,
    child: &Path,
    base: &str,
) -> Result<PathBuf, CommandError> {
    if base.contains(['/', '\\', ':']) || base == "." || base == ".." {
        return Err(error(
            "unsafe_name",
            "inherits must name a profile, not a path",
        ));
    }
    let Some(directory) = child.parent() else {
        return Err(error("missing_base", "Child profile has no directory"));
    };
    let mut matches = Vec::new();
    let mut siblings = Vec::new();
    let mut siblings_truncated = false;
    for entry in std::fs::read_dir(directory).map_err(|e| error("profile_read", e.to_string()))? {
        let path = entry
            .map_err(|e| error("profile_read", e.to_string()))?
            .path();
        let is_json = path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("json"));
        if !is_json {
            continue;
        }
        if path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .is_some_and(|stem| stem.eq_ignore_ascii_case(base))
        {
            matches.push(path.clone());
        }
        if siblings.len() < MAX_SIBLINGS {
            siblings.push(path);
        } else {
            siblings_truncated = true;
        }
    }
    match matches.as_slice() {
        [] => declared_name_base(
            ctx,
            vendor_dir,
            directory,
            base,
            &siblings,
            siblings_truncated,
        ),
        [path] if path.file_stem().and_then(|stem| stem.to_str()) == Some(base) => {
            vendor_file(ctx, vendor_dir, path)
        }
        [_] => Err(error(
            "missing_base",
            format!("No base profile named {base:?}; only a name differing in letter case exists"),
        )),
        _ => Err(error(
            "ambiguous_base",
            format!("More than one base profile matches {base:?}"),
        )),
    }
}

/// Fallback when no file is named `base`: the one sibling JSON that declares exactly
/// `"name": base`. Only the child's own directory is searched, every candidate goes through
/// `vendor_file` before it is opened, and the scan is bounded in files and bytes. A sibling
/// is parsed as JSON (including escaped name strings); malformed siblings that mention
/// the requested name and oversized candidates fail rather than guessing.
fn declared_name_base(
    ctx: &Context,
    vendor_dir: &Path,
    directory: &Path,
    base: &str,
    siblings: &[PathBuf],
    truncated: bool,
) -> Result<PathBuf, CommandError> {
    let missing = || {
        error(
            "missing_base",
            format!("No base profile named {base:?} beside its child"),
        )
    };
    if truncated {
        return Err(error(
            "base_scan_too_large",
            format!("More than {MAX_SIBLINGS} sibling profiles to search for {base:?}"),
        ));
    }
    let needle = serde_json::to_string(base)
        .map_err(|e| error("invalid_profile", e.to_string()))?
        .trim_matches('"')
        .to_ascii_lowercase()
        .into_bytes();
    let mut budget = MAX_SCAN_BYTES;
    let mut exact = Vec::new();
    let mut case_conflicts = 0usize;
    for path in siblings {
        // Anything outside the vendor directory or the read root cannot be a base: skip it.
        let Ok(path) = vendor_file(ctx, vendor_dir, path) else {
            continue;
        };
        if path.parent() != Some(directory) || !path.is_file() {
            continue;
        }
        let file = File::open(&path).map_err(|e| error("profile_read", e.to_string()))?;
        let mut bytes = Vec::new();
        file.take(MAX_PROFILE_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| error("profile_read", e.to_string()))?;
        budget = budget.checked_sub(bytes.len() as u64).ok_or_else(|| {
            error(
                "base_scan_too_large",
                format!("Searching for {base:?} exceeds the read budget"),
            )
        })?;
        if bytes.len() as u64 > MAX_PROFILE_BYTES {
            return Err(error("profile_read", "Profile exceeds 4 MiB"));
        }
        let text = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
        let value: Value = match serde_json::from_slice(text) {
            Ok(value) => value,
            Err(e)
                if bytes
                    .to_ascii_lowercase()
                    .windows(needle.len().max(1))
                    .any(|window| window == needle.as_slice()) =>
            {
                return Err(error("invalid_profile", e.to_string()));
            }
            Err(_) => continue,
        };
        match value.get("name").and_then(Value::as_str) {
            Some(name) if name == base => exact.push(path),
            Some(name) if name.eq_ignore_ascii_case(base) => case_conflicts += 1,
            _ => {}
        }
    }
    match exact.len() {
        0 => Err(missing()),
        1 if case_conflicts == 0 => Ok(exact.remove(0)),
        _ => Err(error(
            "ambiguous_base",
            format!("More than one base profile declares the name {base:?}"),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// A temporary vendor tree: `<root>/Vendor.json` plus `<root>/Vendor/process/`.
    struct Tree {
        root: PathBuf,
    }

    impl Tree {
        fn new(tag: &str) -> Self {
            let root = std::env::temp_dir()
                .join(format!("slicecraft-resolve-{tag}-{}", std::process::id()));
            fs::create_dir(&root).unwrap();
            fs::create_dir_all(root.join("Vendor").join("process")).unwrap();
            Self { root }
        }

        fn profile(&self, name: &str, body: &str) {
            let path = self
                .root
                .join("Vendor")
                .join("process")
                .join(format!("{name}.json"));
            fs::write(path, body).unwrap();
        }

        /// Writes a manifest listing `names` as process profiles and returns its path.
        fn manifest(&self, names: &[&str]) -> PathBuf {
            let entries: Vec<Value> = names
                .iter()
                .map(|name| json!({ "name": name, "sub_path": format!("process/{name}.json") }))
                .collect();
            let manifest = json!({
                "name": "Vendor", "version": "1", "machine_model_list": [],
                "machine_list": [], "process_list": entries, "filament_list": []
            });
            let path = self.root.join("Vendor.json");
            fs::write(&path, manifest.to_string()).unwrap();
            path
        }
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn resolve_process(ctx: &Context, manifest: &Path, name: &str) -> Result<Value, CommandError> {
        resolve(
            ctx,
            json!({ "manifest": manifest, "category": "process", "name": name }),
        )
    }

    fn code<T: std::fmt::Debug>(result: Result<T, CommandError>) -> &'static str {
        result.unwrap_err().code
    }

    #[test]
    fn child_overrides_parent_by_top_level_key_and_arrays_replace() {
        let tree = Tree::new("precedence");
        tree.profile(
            "Root",
            r#"{"name":"Root","a":"root-a","b":"root-b","c":"root-c","list":[1,2,3],"nested":{"x":1,"y":2}}"#,
        );
        tree.profile(
            "Mid",
            r#"{"name":"Mid","inherits":"Root","b":"mid-b","c":"mid-c"}"#,
        );
        tree.profile(
            "Leaf",
            r#"{"name":"Leaf","inherits":"Mid","c":"leaf-c","list":[9],"nested":{"z":3}}"#,
        );
        let manifest = tree.manifest(&["Leaf"]);
        let value = resolve_process(&Context::local(), &manifest, "Leaf").unwrap();

        let profile = &value["profile"];
        assert_eq!(profile["a"], "root-a");
        assert_eq!(profile["b"], "mid-b");
        assert_eq!(profile["c"], "leaf-c");
        assert_eq!(profile["list"], json!([9]));
        assert_eq!(profile["nested"], json!({ "z": 3 }));
        assert!(profile.get("inherits").is_none());
        assert_eq!(value["key_origin"]["a"], 2);
        assert_eq!(value["key_origin"]["b"], 1);
        assert_eq!(value["key_origin"]["c"], 0);
        let names: Vec<&str> = value["chain"]
            .as_array()
            .unwrap()
            .iter()
            .map(|link| link["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["Leaf", "Mid", "Root"]);
        assert_eq!(value["compatibility"], "not_evaluated");
        assert_eq!(value["conversion_readiness"], "not_validated");
    }

    #[test]
    fn flashforge_inherits_exact_declared_system_filament_and_nested_base() {
        let tree = Tree::new("flash-system");
        let vendor = tree.root.join("Flashforge/filament");
        let system = tree.root.join("OrcaFilamentLibrary/filament");
        fs::create_dir_all(&vendor).unwrap();
        fs::create_dir_all(system.join("base")).unwrap();
        let manifest = tree.root.join("Flashforge.json");
        fs::write(
            &manifest,
            json!({
                "name":"Flashforge","version":"1","machine_model_list":[],
                "machine_list":[],"process_list":[],
                "filament_list":[{"name":"PLA @FF C5","sub_path":"filament/leaf.json"}]
            })
            .to_string(),
        )
        .unwrap();
        fs::write(
            vendor.join("leaf.json"),
            json!({
                "name":"PLA @FF C5","inherits":"PLA @System","speed":["20"]
            })
            .to_string(),
        )
        .unwrap();
        let library = tree.root.join("OrcaFilamentLibrary.json");
        let mut entries = json!({"name":"OrcaFilamentLibrary","version":"1","filament_list":[
            {"name":"PLA @System","sub_path":"filament/pla.json"},
            {"name":"fdm_filament_pla","sub_path":"filament/base/pla.json"}
        ]});
        fs::write(&library, entries.to_string()).unwrap();
        fs::write(
            system.join("pla.json"),
            json!({
                "name":"PLA @System","type":"filament","inherits":"fdm_filament_pla","speed":["10"]
            })
            .to_string(),
        )
        .unwrap();
        fs::write(
            system.join("base/pla.json"),
            json!({
                "name":"fdm_filament_pla","type":"filament","filament_type":["PLA"]
            })
            .to_string(),
        )
        .unwrap();
        let input = json!({"manifest":manifest,"category":"filament","name":"PLA @FF C5"});
        let value = resolve(&Context::local(), input.clone()).unwrap();
        assert_eq!(value["profile"]["speed"], json!(["20"]));
        assert_eq!(value["profile"]["filament_type"], json!(["PLA"]));
        assert_eq!(value["key_origin"]["filament_type"], 2);
        assert_eq!(value["chain"][2]["name"], "fdm_filament_pla");
        fs::remove_file(&library).unwrap();
        assert_eq!(
            code(resolve(&Context::local(), input.clone())),
            "shared_filament_manifest_unavailable"
        );
        fs::write(&library, entries.to_string()).unwrap();
        fs::rename(
            tree.root.join("OrcaFilamentLibrary"),
            tree.root.join("unavailable"),
        )
        .unwrap();
        assert_eq!(
            code(resolve(&Context::local(), input.clone())),
            "shared_filament_directory_unavailable"
        );
        fs::rename(
            tree.root.join("unavailable"),
            tree.root.join("OrcaFilamentLibrary"),
        )
        .unwrap();
        let base_path = system.join("base/pla.json");
        let base_bytes = fs::read(&base_path).unwrap();
        fs::remove_file(&base_path).unwrap();
        assert_eq!(
            code(resolve(&Context::local(), input.clone())),
            "shared_filament_profile_unavailable"
        );
        fs::write(&base_path, base_bytes).unwrap();
        entries["filament_list"][1]["sub_path"] =
            json!("filament/../../Flashforge/filament/leaf.json");
        fs::write(&library, entries.to_string()).unwrap();
        assert_eq!(code(resolve(&Context::local(), input)), "unsafe_name");
    }

    #[test]
    fn declared_base_in_other_same_category_directory_is_resolved() {
        let tree = Tree::new("manifest-nested");
        let dir = tree.root.join("Vendor/process");
        fs::create_dir_all(dir.join("Nested")).unwrap();
        fs::write(
            dir.join("Nested/leaf.json"),
            r#"{"name":"Leaf","inherits":"Base","b":2}"#,
        )
        .unwrap();
        fs::write(dir.join("base.json"), r#"{"name":"Base","a":1,"b":1}"#).unwrap();
        let manifest = tree.root.join("Vendor.json");
        let mut catalog = json!({
            "name":"Vendor","version":"1","machine_model_list":[],"machine_list":[],
            "process_list":[{"name":"Leaf","sub_path":"process/Nested/leaf.json"},
                {"name":"Base","sub_path":"process/base.json"}],"filament_list":[]
        });
        fs::write(&manifest, catalog.to_string()).unwrap();
        let result = resolve_process(&Context::local(), &manifest, "Leaf").unwrap();
        assert_eq!(result["profile"]["a"], 1);
        assert_eq!(result["profile"]["b"], 2);
        assert_eq!(result["chain"][1]["name"], "Base");
        catalog["process_list"][1]["sub_path"] = json!("filament/base.json");
        fs::write(&manifest, catalog.to_string()).unwrap();
        assert_eq!(
            code(resolve_process(&Context::local(), &manifest, "Leaf")),
            "profile_identity_mismatch"
        );
        catalog["process_list"] = json!([{"name":"Leaf","sub_path":"process/Nested/leaf.json"}]);
        fs::write(&manifest, catalog.to_string()).unwrap();
        assert_eq!(
            code(resolve_process(&Context::local(), &manifest, "Leaf")),
            "missing_base"
        );
    }

    #[test]
    fn a_manifest_cannot_claim_a_different_leaf_identity() {
        let tree = Tree::new("identity");
        tree.profile("Named", r#"{"name":"Different"}"#);
        let manifest = tree.manifest(&["Named"]);
        assert_eq!(
            code(resolve_process(&Context::local(), &manifest, "Named")),
            "profile_identity_mismatch"
        );
    }

    #[test]
    fn missing_and_unknown_profiles_are_reported() {
        let tree = Tree::new("missing");
        tree.profile("Orphan", r#"{"name":"Orphan","inherits":"Nowhere"}"#);
        let manifest = tree.manifest(&["Orphan"]);
        let ctx = Context::local();
        assert_eq!(
            code(resolve_process(&ctx, &manifest, "Orphan")),
            "missing_base"
        );
        assert_eq!(
            code(resolve_process(&ctx, &manifest, "Absent")),
            "unknown_profile"
        );
    }

    #[test]
    fn inheritance_cycles_are_rejected() {
        let tree = Tree::new("cycles");
        tree.profile("Ping", r#"{"name":"Ping","inherits":"Pong"}"#);
        tree.profile("Pong", r#"{"name":"Pong","inherits":"Ping"}"#);
        tree.profile("Self", r#"{"name":"Self","inherits":"Self"}"#);
        let manifest = tree.manifest(&["Ping", "Pong", "Self"]);
        let ctx = Context::local();
        assert_eq!(
            code(resolve_process(&ctx, &manifest, "Ping")),
            "inherits_cycle"
        );
        assert_eq!(
            code(resolve_process(&ctx, &manifest, "Self")),
            "inherits_cycle"
        );
    }

    #[test]
    fn inheritance_depth_is_bounded() {
        let tree = Tree::new("depth");
        // Deep0 -> Deep1 -> ... -> Deep8: nine profiles, one more than the limit.
        let names: Vec<String> = (0..=MAX_DEPTH).map(|i| format!("Deep{i}")).collect();
        for (i, name) in names.iter().enumerate() {
            let body = match names.get(i + 1) {
                Some(base) => format!(r#"{{"name":"{name}","inherits":"{base}"}}"#),
                None => format!(r#"{{"name":"{name}"}}"#),
            };
            tree.profile(name, &body);
        }
        let manifest = tree.manifest(&names.iter().map(String::as_str).collect::<Vec<_>>());
        let ctx = Context::local();
        let value = resolve_process(&ctx, &manifest, "Deep1").unwrap();
        assert_eq!(value["chain"].as_array().unwrap().len(), MAX_DEPTH);
        assert_eq!(
            code(resolve_process(&ctx, &manifest, "Deep0")),
            "inherits_too_deep"
        );
    }

    #[test]
    fn unsafe_base_names_and_malformed_bases_are_rejected() {
        let tree = Tree::new("unsafe");
        tree.profile(
            "Escapee",
            r#"{"name":"Escapee","inherits":"../Vendor/process/Root"}"#,
        );
        tree.profile("Broken", r#"{"name":"Broken","inherits":"Torn"}"#);
        tree.profile("Torn", "{ not json");
        let manifest = tree.manifest(&["Escapee", "Broken"]);
        let ctx = Context::local();
        assert_eq!(
            code(resolve_process(&ctx, &manifest, "Escapee")),
            "unsafe_name"
        );
        assert_eq!(
            code(resolve_process(&ctx, &manifest, "Broken")),
            "invalid_profile"
        );
    }

    #[test]
    fn a_base_is_found_by_its_declared_name_beside_the_child() {
        let tree = Tree::new("declared");
        tree.profile(
            "Generic PLA",
            r#"{"name":"Generic \u0050LA@X5","a":"base","b":"base"}"#,
        );
        tree.profile("Unrelated", "{ not json");
        tree.profile(
            "Mid",
            r#"{"name":"Mid","inherits":"Generic PLA@X5","b":"mid"}"#,
        );
        tree.profile("Leaf", r#"{"name":"Leaf","inherits":"Mid"}"#);
        let manifest = tree.manifest(&["Leaf"]);
        let value = resolve_process(&Context::local(), &manifest, "Leaf").unwrap();
        let names: Vec<&str> = value["chain"]
            .as_array()
            .unwrap()
            .iter()
            .map(|link| link["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["Leaf", "Mid", "Generic PLA@X5"]);
        assert!(value["chain"][2]["path"]
            .as_str()
            .unwrap()
            .ends_with("Generic PLA.json"));
        assert_eq!(value["profile"]["a"], "base");
        assert_eq!(value["profile"]["b"], "mid");
        assert_eq!(value["key_origin"]["a"], 2);
    }

    #[test]
    fn declared_name_aliases_reject_duplicates_case_conflicts_and_other_directories() {
        let tree = Tree::new("alias-reject");
        tree.profile("One", r#"{"name":"Twin@X5"}"#);
        tree.profile("Two", r#"{"name":"Twin@X5"}"#);
        tree.profile("Lower", r#"{"name":"solo@x5"}"#);
        tree.profile("Both", r#"{"name":"Mixed@X5"}"#);
        tree.profile("BothLower", r#"{"name":"mixed@x5"}"#);
        tree.profile("Torn", r#"{"name":"Torn@X5""#);
        fs::create_dir_all(tree.root.join("Vendor").join("filament")).unwrap();
        fs::write(
            tree.root.join("Vendor").join("filament").join("Far.json"),
            r#"{"name":"Far@X5"}"#,
        )
        .unwrap();
        for (leaf, base) in [
            ("ChildTwin", "Twin@X5"),
            ("ChildSolo", "Solo@X5"),
            ("ChildMixed", "Mixed@X5"),
            ("ChildFar", "Far@X5"),
            ("ChildTorn", "Torn@X5"),
        ] {
            tree.profile(leaf, &format!(r#"{{"name":"{leaf}","inherits":"{base}"}}"#));
        }
        let manifest = tree.manifest(&[
            "ChildTwin",
            "ChildSolo",
            "ChildMixed",
            "ChildFar",
            "ChildTorn",
        ]);
        let ctx = Context::local();
        assert_eq!(
            code(resolve_process(&ctx, &manifest, "ChildTwin")),
            "ambiguous_base"
        );
        assert_eq!(
            code(resolve_process(&ctx, &manifest, "ChildSolo")),
            "missing_base"
        );
        assert_eq!(
            code(resolve_process(&ctx, &manifest, "ChildMixed")),
            "ambiguous_base"
        );
        assert_eq!(
            code(resolve_process(&ctx, &manifest, "ChildFar")),
            "missing_base"
        );
        assert_eq!(
            code(resolve_process(&ctx, &manifest, "ChildTorn")),
            "invalid_profile"
        );
    }

    #[test]
    fn manifest_traversal_and_outside_files_are_refused() {
        let tree = Tree::new("escape");
        fs::write(tree.root.join("Outside.json"), r#"{"name":"Outside"}"#).unwrap();
        let manifest = json!({
            "name": "Vendor", "version": "1", "machine_model_list": [], "machine_list": [],
            "process_list": [{ "name": "Outside", "sub_path": "../Outside.json" }],
            "filament_list": []
        });
        let path = tree.root.join("Vendor.json");
        fs::write(&path, manifest.to_string()).unwrap();
        assert_eq!(
            code(resolve_process(&Context::local(), &path, "Outside")),
            "invalid_catalog"
        );

        // A file that exists but sits outside the vendor directory is refused directly.
        let vendor_dir = tree.root.join("Vendor").canonicalize().unwrap();
        let outside = tree.root.join("Outside.json");
        assert_eq!(
            code(vendor_file(&Context::local(), &vendor_dir, &outside)),
            "outside_vendor_dir"
        );
    }

    #[test]
    fn confined_read_root_blocks_manifests_outside_it() {
        let tree = Tree::new("confined");
        tree.profile("Solo", r#"{"name":"Solo"}"#);
        let manifest = tree.manifest(&["Solo"]);
        let allowed = tree.root.join("Vendor");
        let narrow = Context::confined(&allowed, &allowed).unwrap();
        assert_eq!(
            code(resolve_process(&narrow, &manifest, "Solo")),
            "outside_read_root"
        );
        let wide = Context::confined(&tree.root, &tree.root).unwrap();
        assert!(resolve_process(&wide, &manifest, "Solo").is_ok());
    }

    #[test]
    fn unknown_input_fields_are_rejected() {
        let tree = Tree::new("input");
        tree.profile("Solo", r#"{"name":"Solo"}"#);
        let manifest = tree.manifest(&["Solo"]);
        let result = resolve(
            &Context::local(),
            json!({ "manifest": manifest, "category": "process", "name": "Solo", "extra": true }),
        );
        assert_eq!(code(result), "invalid_input");
    }

    /// Reads the installed Anycubic tree when it is present; skipped otherwise.
    #[test]
    fn installed_anycubic_examples_resolve_their_inheritance() {
        let manifest =
            Path::new(r"C:\Program Files\AnycubicSlicerNext\resources\profiles\Anycubic.json");
        if !manifest.is_file() {
            return;
        }
        let ctx = Context::local();
        let process = resolve(
            &ctx,
            json!({
                "manifest": manifest, "category": "process",
                "name": "0.20mm Standard @Anycubic Kobra 3 0.4 nozzle"
            }),
        )
        .unwrap();
        let names: Vec<&str> = process["chain"]
            .as_array()
            .unwrap()
            .iter()
            .map(|link| link["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            &names[..2],
            [
                "0.20mm Standard @Anycubic Kobra 3 0.4 nozzle",
                "fdm_process_common"
            ]
        );
        assert_eq!(process["profile"]["layer_height"], "0.2");

        let filament = resolve(
            &ctx,
            json!({
                "manifest": manifest, "category": "filament",
                "name": "Anycubic PLA @Anycubic Kobra 3 0.4 nozzle"
            }),
        )
        .unwrap();
        let names: Vec<&str> = filament["chain"]
            .as_array()
            .unwrap()
            .iter()
            .map(|link| link["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            &names[..2],
            [
                "Anycubic PLA @Anycubic Kobra 3 0.4 nozzle",
                "Anycubic PLA @acbase"
            ]
        );
        assert_eq!(filament["profile"]["filament_type"], json!(["PLA"]));
    }
}
