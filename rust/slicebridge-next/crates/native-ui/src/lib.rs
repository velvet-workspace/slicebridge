//! UI-facing request state. Business operations remain in the shared engine.
use serde_json::{json, Value};
use slicebridge_next_engine::{call, CommandError, Context};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Inspect,
    Plan,
    Convert,
}

#[derive(Clone, Copy, Debug)]
pub enum Selection {
    Source,
    Bundle,
    Destination,
}

#[derive(Debug)]
pub struct Request {
    action: Action,
    source: PathBuf,
    bundle: Option<PathBuf>,
    destination: Option<PathBuf>,
    installed: Option<InstalledSelection>,
}

impl Request {
    pub fn execute(self) -> Result<Value, CommandError> {
        if let Some(selection) = self.installed {
            match self.action {
                Action::Plan => {
                    return call(
                        &Context::local(),
                        "project_plan_qidi",
                        json!({"source":self.source,"selection":selection.args}),
                    )
                }
                Action::Convert => {
                    return call(
                        &Context::local(),
                        "project_convert_qidi",
                        json!({"source":self.source,"selection":selection.args,"destination":self.destination}),
                    )
                }
                Action::Inspect => {}
            }
        }
        let (id, args) = match self.action {
            Action::Inspect => ("project_inspect", json!({"source": self.source})),
            Action::Plan => (
                "project_plan",
                json!({"source": self.source, "bundle": self.bundle}),
            ),
            Action::Convert => (
                "project_convert",
                json!({"source": self.source, "bundle": self.bundle, "destination": self.destination}),
            ),
        };
        call(&Context::local(), id, args)
    }
}

/// An explicit selection for the currently implemented installed-profile route.
/// This is a transport input only; the shared engine re-resolves and validates it.
#[derive(Clone, Debug)]
pub struct InstalledSelection {
    args: Value,
}
impl InstalledSelection {
    pub fn from_defaults(defaults: &Value) -> Option<Self> {
        if defaults["vendor"].as_str()? != "X-5-Series" {
            return None;
        }
        let machine = defaults["machine"].as_str()?;
        // Existing direct command accepts only this exact OEM identity.
        let nozzle = machine.strip_prefix("X-Plus 5 ")?.strip_suffix(" nozzle")?;
        if defaults["process"]["status"] != "resolved" {
            return None;
        }
        let process = defaults["process"]["name"].as_str()?;
        let slots = defaults["filaments"]["slots"].as_array()?;
        let mut filaments = Vec::new();
        for slot in slots {
            if slot["status"] != "resolved" {
                return None;
            }
            let name = slot["name"].as_str()?;
            if !filaments.contains(&name) {
                filaments.push(name);
            }
        }
        if filaments.is_empty() {
            return None;
        }
        Some(Self {
            args: json!({"manifest":defaults["manifest"].as_str()?,
            "machine":machine,"process":process,"filaments":filaments,"nozzle":nozzle}),
        })
    }
    pub fn process_name(&self) -> &str {
        self.args["process"].as_str().unwrap_or_default()
    }
    /// Catalog membership is not compatibility; the engine validates the selected process.
    pub fn with_catalog_process(mut self, catalog: &Value, name: &str) -> Option<Self> {
        if !catalog["processes"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|entry| entry["name"].as_str() == Some(name))
        {
            return None;
        }
        self.args["process"] = json!(name);
        Some(self)
    }
    pub fn material_names(&self) -> Vec<String> {
        self.args["filaments"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect()
    }
    /// The catalog is a list of names, not a compatibility guarantee.
    /// The engine resolves and validates every chosen name on plan/convert.
    pub fn with_catalog_materials(mut self, catalog: &Value, names: &[String]) -> Option<Self> {
        if names.is_empty()
            || names.len() > 16
            || names
                .iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len()
                != names.len()
            || names.iter().any(|name| {
                !catalog["materials"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|entry| entry["name"].as_str() == Some(name.as_str()))
            })
        {
            return None;
        }
        self.args["filaments"] = json!(names);
        Some(self)
    }
    pub fn label(&self) -> String {
        format!(
            "{} / {} / {}",
            self.args["machine"].as_str().unwrap_or_default(),
            self.args["process"].as_str().unwrap_or_default(),
            self.args["filaments"]
        )
    }
}

/// Ask the shared planner for a free destination beside the source.
/// This is a preview, not a reservation or a write.
pub fn suggest_destination(source: &std::path::Path) -> Result<PathBuf, CommandError> {
    let directory = source
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(std::path::Path::new("."));
    let plan = call(
        &Context::local(),
        "project_output_plan",
        json!({"sources":[source], "output_dir":directory, "target_slug":"converted"}),
    )?;
    let item = &plan["items"][0];
    if item["status"] == "planned" {
        if let Some(path) = item["destination"].as_str() {
            return Ok(PathBuf::from(path));
        }
    }
    Err(CommandError {
        code: "output_suggestion_unavailable",
        message: item["error"]["message"]
            .as_str()
            .unwrap_or("No available output path returned by the shared planner")
            .to_owned(),
    })
}

#[derive(Default)]
pub struct Workspace {
    source: Option<PathBuf>,
    bundle: Option<PathBuf>,
    destination: Option<PathBuf>,
    installed: Option<InstalledSelection>,
    pub feedback: Option<(Action, Result<Value, CommandError>)>,
}

impl Workspace {
    pub fn source(&self) -> Option<&PathBuf> {
        self.source.as_ref()
    }
    pub fn bundle(&self) -> Option<&PathBuf> {
        self.bundle.as_ref()
    }
    pub fn destination(&self) -> Option<&PathBuf> {
        self.destination.as_ref()
    }

    pub fn installed(&self) -> Option<&InstalledSelection> {
        self.installed.as_ref()
    }
    pub fn select_installed(&mut self, selection: InstalledSelection) {
        self.installed = Some(selection);
        self.bundle = None;
        self.destination = None;
        self.feedback = None;
    }
    pub fn clear_installed(&mut self) {
        if self.installed.take().is_some() {
            self.destination = None;
            self.feedback = None;
        }
    }
    pub fn select(&mut self, selection: Selection, path: PathBuf) {
        match selection {
            Selection::Source => {
                self.source = Some(path);
                self.destination = None;
            }
            Selection::Bundle => {
                self.installed = None;
                self.bundle = Some(path);
                self.destination = None;
            }
            Selection::Destination => {
                self.destination = Some(path);
                if matches!(self.feedback.as_ref(), Some((Action::Convert, _))) {
                    self.feedback = None;
                }
                return;
            }
        }
        self.feedback = None;
    }

    pub fn request(&self, action: Action) -> Option<Request> {
        let source = self.source.clone()?;
        let bundle = match action {
            Action::Inspect => None,
            _ if self.installed.is_some() => None,
            _ => Some(self.bundle.clone()?),
        };
        let destination = match action {
            Action::Convert => Some(self.destination.clone()?),
            _ => None,
        };
        Some(Request {
            action,
            source,
            bundle,
            destination,
            installed: self.installed.clone(),
        })
    }

    pub fn finish(&mut self, action: Action, result: Result<Value, CommandError>) {
        self.feedback = Some((action, result));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn source_fixture() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/bambu-one-color.3mf")
            .canonicalize()
            .unwrap()
    }

    #[test]
    fn selecting_new_input_invalidates_old_destination_and_feedback() {
        let mut w = Workspace::default();
        w.select(Selection::Source, source_fixture());
        let inspected = w.request(Action::Inspect).unwrap().execute().unwrap();
        assert_eq!(inspected["triangles"], 4);
        w.finish(Action::Inspect, Ok(inspected));
        w.select(Selection::Bundle, PathBuf::from("first.json"));
        assert!(w.feedback.is_none());
        w.select(Selection::Destination, PathBuf::from("first.3mf"));
        assert!(w.request(Action::Convert).is_some());
        w.select(Selection::Bundle, PathBuf::from("next.json"));
        assert!(w.destination().is_none() && w.request(Action::Convert).is_none());
        w.select(Selection::Destination, PathBuf::from("next.3mf"));
        w.select(Selection::Source, PathBuf::from("next-source.3mf"));
        assert!(w.destination().is_none() && w.request(Action::Convert).is_none());
    }

    #[test]
    #[ignore = "requires an explicitly supplied resolved real OEM test bundle"]
    fn actual_ui_requests_plan_convert_readback_and_refuse_overwrite() {
        let fixture = source_fixture();
        let bundle = PathBuf::from(
            std::env::var_os("SLICECRAFT_UI_SMOKE_BUNDLE").expect("real resolved bundle"),
        );
        let root = std::env::temp_dir().join(format!("slicecraft-ui-smoke-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.3mf");
        fs::copy(&fixture, &source).unwrap();
        let before = fs::read(&source).unwrap();
        let bundle_before = fs::read(&bundle).unwrap();
        let destination = root.join("converted.3mf");
        let mut w = Workspace::default();
        assert!(w.request(Action::Plan).is_none());
        w.select(Selection::Source, source.clone());
        let inspect = w.request(Action::Inspect).unwrap().execute().unwrap();
        w.select(Selection::Bundle, bundle.clone());
        let plan = w.request(Action::Plan).unwrap().execute().unwrap();
        assert_eq!(plan["validation"]["validated_source"], true);
        w.finish(Action::Plan, Ok(plan.clone()));
        w.select(Selection::Destination, destination.clone());
        assert!(matches!(w.feedback.as_ref(), Some((Action::Plan, Ok(_)))));
        let result = w.request(Action::Convert).unwrap().execute().unwrap();
        w.finish(Action::Convert, Ok(result.clone()));
        w.select(Selection::Destination, root.join("other.3mf"));
        assert!(w.feedback.is_none());
        w.select(Selection::Destination, destination.clone());
        assert_eq!(result["readback"]["triangles"], inspect["triangles"]);
        assert_eq!(result["readback"]["slice_caches"], 0);
        assert!(destination.is_file());
        let output = fs::read(&destination).unwrap();
        assert_eq!(
            w.request(Action::Convert)
                .unwrap()
                .execute()
                .unwrap_err()
                .code,
            "destination_exists"
        );
        assert_eq!(fs::read(&destination).unwrap(), output);
        assert_eq!(fs::read(&source).unwrap(), before);
        assert_eq!(fs::read(&bundle).unwrap(), bundle_before);
        println!("validated printer={} nozzle={} triangles={} caches=0; source and bundle unchanged; overwrite refused",
            plan["validation"]["printer"], plan["nozzle"], result["readback"]["triangles"]);
        fs::remove_dir_all(root).unwrap();
    }
}

pub fn discover_installed_profiles() -> Result<Value, CommandError> {
    call(&Context::local(), "slicers_discover", json!({}))
}
pub fn read_installed_catalog(manifest: &std::path::Path) -> Result<Value, CommandError> {
    call(
        &Context::local(),
        "profiles_catalog",
        json!({"manifest":manifest}),
    )
}
pub fn read_machine_defaults(
    manifest: &std::path::Path,
    machine: &str,
) -> Result<Value, CommandError> {
    call(
        &Context::local(),
        "profiles_defaults",
        json!({"manifest":manifest,"machine":machine}),
    )
}

#[cfg(test)]
mod installed_tests {
    use super::*;
    #[test]
    #[ignore = "requires installed OEM profiles"]
    fn installed_catalog_and_defaults() {
        let found = discover_installed_profiles().unwrap();
        for install in found["installations"].as_array().unwrap() {
            for manifest in install["manifests"].as_array().unwrap() {
                let path = PathBuf::from(manifest["path"].as_str().unwrap());
                let catalog = read_installed_catalog(&path).unwrap();
                assert_eq!(catalog["counts"], manifest["counts"]);
                for machine in catalog["machines"].as_array().unwrap() {
                    let name = machine["name"].as_str().unwrap();
                    if let Ok(defaults) = read_machine_defaults(&path, name) {
                        assert_eq!(defaults["machine"], name);
                        assert_eq!(defaults["conversion_readiness"], "not_validated");
                        println!("installed OEM: {} / {}", catalog["vendor"], name);
                        return;
                    }
                }
            }
        }
        panic!("no installed machine defaults resolved");
    }
}

#[cfg(test)]
mod direct_selection_tests {
    use super::*;
    #[test]
    #[ignore = "requires installed X-5-Series OEM profiles"]
    fn installed_default_selection_plans_and_saves() {
        let found = discover_installed_profiles().unwrap();
        let manifest = found["installations"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|i| i["manifests"].as_array().into_iter().flatten())
            .find(|m| m["vendor"] == "X-5-Series")
            .expect("installed manifest");
        let path = PathBuf::from(manifest["path"].as_str().unwrap());
        let defaults = read_machine_defaults(&path, "X-Plus 5 0.4 nozzle").unwrap();
        let selected = InstalledSelection::from_defaults(&defaults).expect("resolved OEM defaults");
        println!("selected: {}", selected.label());
        let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/bambu-one-color.3mf")
            .canonicalize()
            .unwrap();
        let before = std::fs::read(&source).unwrap();
        let manifest_before = std::fs::read(&path).unwrap();
        let root =
            std::env::temp_dir().join(format!("slicecraft-ui-direct-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let destination = root.join("converted.3mf");
        let mut w = Workspace::default();
        w.select(Selection::Source, source.clone());
        w.select(Selection::Bundle, PathBuf::from("old.json"));
        w.select(Selection::Destination, root.join("stale.3mf"));
        w.select_installed(selected);
        assert!(w.bundle().is_none() && w.destination().is_none());
        let plan = w.request(Action::Plan).unwrap().execute().unwrap();
        assert_eq!(plan["profile_source"], "fresh_qidi_selection");
        w.select(Selection::Destination, destination.clone());
        let result = w.request(Action::Convert).unwrap().execute().unwrap();
        assert_eq!(result["readback"]["triangles"], 4);
        assert_eq!(result["readback"]["slice_caches"], 0);
        assert!(destination.is_file());
        assert_eq!(std::fs::read(&source).unwrap(), before);
        assert_eq!(std::fs::read(&path).unwrap(), manifest_before);
        let output = std::fs::read(&destination).unwrap();
        assert_eq!(
            w.request(Action::Convert)
                .unwrap()
                .execute()
                .unwrap_err()
                .code,
            "destination_exists"
        );
        assert_eq!(std::fs::read(&destination).unwrap(), output);
        w.clear_installed();
        assert!(w.request(Action::Plan).is_none() && w.destination().is_none());
        println!("retained output: {}", destination.display());
    }
}

#[cfg(test)]
mod explicit_material_tests {
    use super::*;
    #[test]
    #[ignore = "requires installed X-5-Series OEM profiles"]
    fn explicit_catalog_materials_plan_and_save_mixed_project() {
        let found = discover_installed_profiles().unwrap();
        let manifest = found["installations"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|i| i["manifests"].as_array().into_iter().flatten())
            .find(|m| m["vendor"] == "X-5-Series")
            .unwrap();
        let path = PathBuf::from(manifest["path"].as_str().unwrap());
        let defaults = read_machine_defaults(&path, "X-Plus 5 0.4 nozzle").unwrap();
        let catalog = read_installed_catalog(&path).unwrap();
        let names: Vec<String> = ["PLA", "PETG", "ABS"]
            .iter()
            .map(|m| format!("Generic {m} @Qidi X-Plus 5 0.4 nozzle"))
            .collect();
        let initial = InstalledSelection::from_defaults(&defaults).unwrap();
        assert!(initial
            .clone()
            .with_catalog_materials(&catalog, &[])
            .is_none());
        assert!(initial
            .clone()
            .with_catalog_materials(&catalog, &["not in catalog".into()])
            .is_none());
        let selected = initial.with_catalog_materials(&catalog, &names).unwrap();
        assert_eq!(selected.material_names(), names);
        let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/bambu-mixed-three.3mf")
            .canonicalize()
            .unwrap();
        let before = std::fs::read(&source).unwrap();
        let manifest_before = std::fs::read(&path).unwrap();
        let root =
            std::env::temp_dir().join(format!("slicecraft-ui-materials-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let dest = root.join("converted.3mf");
        let mut w = Workspace::default();
        w.select(Selection::Source, source.clone());
        w.select_installed(selected);
        w.request(Action::Plan).unwrap().execute().unwrap();
        w.select(Selection::Destination, dest.clone());
        let result = w.request(Action::Convert).unwrap().execute().unwrap();
        let types: Vec<_> = result["receipt"]["slots"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["type"].as_str().unwrap())
            .collect();
        assert_eq!(types, ["PLA", "PETG", "ABS"]);
        assert_eq!(result["readback"]["slice_caches"], 0);
        assert!(dest.is_file());
        assert_eq!(std::fs::read(&source).unwrap(), before);
        assert_eq!(std::fs::read(&path).unwrap(), manifest_before);
        w.clear_installed();
        assert!(w.destination().is_none() && w.request(Action::Convert).is_none());
        println!("retained mixed-material output: {}", dest.display());
    }
}

#[cfg(test)]
mod explicit_process_tests {
    use super::*;
    #[test]
    #[ignore = "requires installed X-5-Series OEM profiles"]
    fn explicit_catalog_process_plans_and_saves() {
        let found = discover_installed_profiles().unwrap();
        let manifest = found["installations"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|i| i["manifests"].as_array().into_iter().flatten())
            .find(|m| m["vendor"] == "X-5-Series")
            .unwrap();
        let path = PathBuf::from(manifest["path"].as_str().unwrap());
        let defaults = read_machine_defaults(&path, "X-Plus 5 0.4 nozzle").unwrap();
        let catalog = read_installed_catalog(&path).unwrap();
        let initial = InstalledSelection::from_defaults(&defaults).unwrap();
        assert!(initial
            .clone()
            .with_catalog_process(&catalog, "not in catalog")
            .is_none());
        let name = catalog["processes"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|p| p["name"].as_str())
            .find(|n| n.ends_with("@X-Plus 5") && *n != initial.process_name())
            .expect("installed alternative process for X-Plus 5");
        println!("selected process: {name}");
        let selection = initial.with_catalog_process(&catalog, name).unwrap();
        assert_eq!(selection.process_name(), name);
        let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/bambu-one-color.3mf")
            .canonicalize()
            .unwrap();
        let before = std::fs::read(&source).unwrap();
        let manifest_before = std::fs::read(&path).unwrap();
        let root =
            std::env::temp_dir().join(format!("slicecraft-ui-process-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let dest = root.join("converted.3mf");
        let mut w = Workspace::default();
        w.select(Selection::Source, source.clone());
        w.select_installed(selection);
        let plan = w.request(Action::Plan).unwrap().execute().unwrap();
        println!("plan: {plan}");
        w.select(Selection::Destination, dest.clone());
        let result = w.request(Action::Convert).unwrap().execute().unwrap();
        assert_eq!(result["readback"]["slice_caches"], 0);
        assert!(dest.is_file());
        assert_eq!(std::fs::read(&source).unwrap(), before);
        assert_eq!(std::fs::read(&path).unwrap(), manifest_before);
        println!("retained process-selection output: {}", dest.display());
    }
}

#[cfg(test)]
mod destination_suggestion_tests {
    use super::*;
    #[test]
    #[ignore = "requires installed X-5-Series OEM profiles"]
    fn suggested_destination_avoids_existing_file_and_converts() {
        let found = discover_installed_profiles().unwrap();
        let manifest = found["installations"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|i| i["manifests"].as_array().into_iter().flatten())
            .find(|m| m["vendor"] == "X-5-Series")
            .unwrap();
        let manifest = PathBuf::from(manifest["path"].as_str().unwrap());
        let defaults = read_machine_defaults(&manifest, "X-Plus 5 0.4 nozzle").unwrap();
        let root =
            std::env::temp_dir().join(format!("slicecraft-ui-suggestion-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let source = root.join("project.3mf");
        std::fs::copy(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../../../tests/fixtures/bambu-one-color.3mf"),
            &source,
        )
        .unwrap();
        let before = std::fs::read(&source).unwrap();
        let occupied = suggest_destination(&source).unwrap();
        assert!(!occupied.exists());
        std::fs::write(&occupied, b"existing file").unwrap();
        let suggested = suggest_destination(&source).unwrap();
        assert_ne!(suggested, occupied);
        assert!(!suggested.exists());
        let mut w = Workspace::default();
        w.select(Selection::Source, source.clone());
        w.select_installed(InstalledSelection::from_defaults(&defaults).unwrap());
        w.select(Selection::Destination, suggested.clone());
        let result = w.request(Action::Convert).unwrap().execute().unwrap();
        assert_eq!(result["readback"]["slice_caches"], 0);
        assert!(suggested.is_file());
        assert_eq!(std::fs::read(&source).unwrap(), before);
        assert_eq!(std::fs::read(&occupied).unwrap(), b"existing file");
        println!("retained suggested output: {}", suggested.display());
    }
}
