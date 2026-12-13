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
        if self.action == Action::Inspect {
            return inspect_with_source_details(&self.source);
        }
        if let Some(selection) = self.installed {
            match self.action {
                Action::Plan => {
                    return call(
                        &Context::local(),
                        if selection.generic {
                            "project_plan_installed"
                        } else {
                            "project_plan_qidi"
                        },
                        json!({"source":self.source,"selection":selection.args}),
                    )
                }
                Action::Convert => {
                    return call(
                        &Context::local(),
                        if selection.generic {
                            "project_convert_installed"
                        } else {
                            "project_convert_qidi"
                        },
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

/// Keep basic geometry usable when the richer source metadata is unavailable.
/// The shared engine is the sole authority for both results.
fn inspect_with_source_details(source: &std::path::Path) -> Result<Value, CommandError> {
    let ctx = Context::local();
    match call(&ctx, "project_source_details", json!({"source":source})) {
        Ok(details) => {
            let mut geometry = details["geometry"].clone();
            geometry["source_details"] = details;
            Ok(geometry)
        }
        Err(detail_error) => {
            let mut geometry = call(&ctx, "project_inspect", json!({"source":source}))?;
            geometry["source_details_error"] =
                json!({"code":detail_error.code,"message":detail_error.message});
            Ok(geometry)
        }
    }
}

/// Render only virtual project slots explicitly returned by the conversion engine.
/// These slots are not physical printer tool assignments.
pub fn converted_material_rows(data: &Value) -> Vec<String> {
    data["receipt"]["slots"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .filter_map(|(index, slot)| {
            let material = slot["type"].as_str()?;
            let color = slot["color"].as_str()?;
            Some(format!("#{} | {} | {}", index + 1, material, color))
        })
        .collect()
}
/// An explicit selection for the currently implemented installed-profile route.
/// This is a transport input only; the shared engine re-resolves and validates it.
#[derive(Clone, Debug)]
pub struct InstalledSelection {
    args: Value,
    generic: bool,
}
impl InstalledSelection {
    pub fn from_defaults(defaults: &Value) -> Option<Self> {
        let machine = defaults["machine"].as_str()?;
        // These are the exact identities supported by the shared assembler.
        let (nozzle, generic) = match defaults["vendor"].as_str()? {
            "X-5-Series" => (
                machine.strip_prefix("X-Plus 5 ")?.strip_suffix(" nozzle")?,
                false,
            ),
            "Snapmaker" if machine == "Snapmaker U1 (0.4 nozzle)" => ("0.4", true),
            "Elegoo" if machine == "Elegoo Centauri Carbon 2 0.4 nozzle" => ("0.4", true),
            "Flashforge"
                if matches!(
                    machine,
                    "Flashforge Creator 5 0.4 nozzle" | "Flashforge Creator 5 Pro 0.4 nozzle"
                ) =>
            {
                ("0.4", true)
            }
            _ => return None,
        };
        // Installed Flash Studio 02.04.00.10 declares Adventurer defaults on
        // these Creator machines. Keep the literal defaults visible in the UI,
        // but start the editable selection with the exact Creator presets
        // independently accepted by the shared engine. Catalog membership is
        // checked when the user confirms; the engine re-resolves each choice.
        if defaults["vendor"] == "Flashforge" && defaults["vendor_version"] == "02.04.00.10" {
            let material = match machine {
                "Flashforge Creator 5 0.4 nozzle" => "Generic PLA @FF C5",
                "Flashforge Creator 5 Pro 0.4 nozzle" => "Generic PLA @FF C5P",
                _ => return None,
            };
            return Some(Self {
                generic,
                args: json!({"manifest":defaults["manifest"].as_str()?,
                    "machine":machine,"process":"0.20mm Standard @FF C5",
                    "filaments":[material],"nozzle":nozzle}),
            });
        }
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
            generic,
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
    source_inspection: Option<Value>,
    pub feedback: Option<(Action, Result<Value, CommandError>)>,
}

impl Workspace {
    pub fn source(&self) -> Option<&PathBuf> {
        self.source.as_ref()
    }
    pub fn source_inspection(&self) -> Option<&Value> {
        self.source_inspection.as_ref()
    }
    pub fn bundle(&self) -> Option<&PathBuf> {
        self.bundle.as_ref()
    }
    pub fn destination(&self) -> Option<&PathBuf> {
        self.destination.as_ref()
    }

    /// Only a successful conversion receipt can be reopened; selection changes invalidate it.
    pub fn saved_project(&self) -> Option<PathBuf> {
        let Some((Action::Convert, Ok(result))) = self.feedback.as_ref() else {
            return None;
        };
        let saved = PathBuf::from(result["destination"].as_str()?);
        // The engine normalizes the output path (including Windows verbatim paths).
        // Any destination/source/target change already invalidates conversion feedback.
        (self.destination.is_some() && saved.is_absolute()).then_some(saved)
    }

    /// Only the successfully saved project and its committed installed OEM selection
    /// can be handed to the local target application. A bundle alone has no
    /// trusted installation association.
    pub fn saved_installed_target(&self) -> Option<(PathBuf, PathBuf)> {
        let saved = self.saved_project()?;
        let manifest = PathBuf::from(self.installed.as_ref()?.args["manifest"].as_str()?);
        Some((manifest, saved))
    }

    pub fn open_saved_in_target(
        &self,
    ) -> Result<slicebridge_next_engine::OpenReceipt, CommandError> {
        let (manifest, saved) = self.saved_installed_target().ok_or_else(|| CommandError {
            code: "no_saved_installed_target",
            message: "Convert with an installed target before opening its slicer".to_owned(),
        })?;
        slicebridge_next_engine::launch_from_local_selection(&Context::local(), &manifest, &saved)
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
    /// Editing the target invalidates either committed target route.
    /// Keep the source preview, but require a new explicit target and destination.
    pub fn clear_target(&mut self) {
        let installed = self.installed.take().is_some();
        let bundle = self.bundle.take().is_some();
        if installed || bundle {
            self.destination = None;
            self.feedback = None;
        }
    }
    pub fn select(&mut self, selection: Selection, path: PathBuf) {
        match selection {
            Selection::Source => {
                self.source = Some(path);
                self.source_inspection = None;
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

    pub fn begin(&mut self, action: Action) {
        if action == Action::Inspect {
            self.source_inspection = None;
        }
        self.feedback = None;
    }

    pub fn finish(&mut self, action: Action, result: Result<Value, CommandError>) {
        if action == Action::Inspect {
            self.source_inspection = result.as_ref().ok().cloned();
        }
        self.feedback = Some((action, result));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_open_requires_current_successful_installed_conversion() {
        let mut w = Workspace::default();
        let root = std::env::temp_dir();
        let source = root.join("source.3mf");
        let output = root.join("output.3mf");
        let manifest = root.join("OEM.json");
        w.select(Selection::Source, source);
        w.select_installed(InstalledSelection {
            args: json!({"manifest":manifest}),
            generic: true,
        });
        w.select(Selection::Destination, output.clone());
        assert!(w.saved_installed_target().is_none());
        w.finish(Action::Convert, Ok(json!({"destination":output})));
        assert_eq!(w.saved_installed_target(), Some((manifest, output.clone())));
        w.select(Selection::Destination, root.join("another.3mf"));
        assert!(w.saved_installed_target().is_none());
        w.select(Selection::Bundle, root.join("bundle.json"));
        w.select(Selection::Destination, output.clone());
        w.finish(Action::Convert, Ok(json!({"destination":output})));
        assert!(w.saved_installed_target().is_none());
        assert_eq!(
            w.open_saved_in_target().unwrap_err().code,
            "no_saved_installed_target"
        );
    }
    use std::fs;

    fn source_fixture() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/bambu-one-color.3mf")
            .canonicalize()
            .unwrap()
    }

    #[test]
    fn native_inspection_exposes_source_materials_and_nozzle() {
        let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/bambu-mixed-three.3mf")
            .canonicalize()
            .unwrap();
        let before = fs::read(&source).unwrap();
        let mut w = Workspace::default();
        w.select(Selection::Source, source.clone());
        let inspected = w.request(Action::Inspect).unwrap().execute().unwrap();
        assert_eq!(inspected["triangles"], 4);
        let details = &inspected["source_details"];
        assert_eq!(details["metadata_kind"], "normalized_source_metadata");
        let materials = details["metadata"]["filaments"].as_array().unwrap();
        assert_eq!(materials.len(), 3);
        assert!(details["nozzle"]["source_nozzle"].is_string());
        assert_eq!(fs::read(&source).unwrap(), before);
        println!("SOURCE_DETAILS={}", details);
    }

    #[test]
    fn geometry_only_source_preserves_inspection_and_diagnostic() {
        let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/native-geometry-only.3mf")
            .canonicalize()
            .unwrap();
        let before = fs::read(&source).unwrap();
        let mut w = Workspace::default();
        w.select(Selection::Source, source.clone());
        let inspected = w.request(Action::Inspect).unwrap().execute().unwrap();
        assert_eq!(inspected["vertices"], 4);
        assert_eq!(inspected["triangles"], 4);
        assert!(inspected["source_details"].is_null());
        let diagnostic = &inspected["source_details_error"];
        assert!(diagnostic["code"].as_str().is_some_and(|s| !s.is_empty()));
        assert!(diagnostic["message"]
            .as_str()
            .unwrap()
            .contains("no filament information"));
        assert_eq!(fs::read(&source).unwrap(), before);
        w.finish(Action::Inspect, Ok(inspected.clone()));
        println!("GEOMETRY_ONLY={}", inspected);
    }

    #[test]
    fn source_preview_survives_target_selection_and_plan_but_not_source_change() {
        let source = source_fixture();
        let before = fs::read(&source).unwrap();
        let mut w = Workspace::default();
        w.select(Selection::Source, source.clone());
        w.begin(Action::Inspect);
        let result = w.request(Action::Inspect).unwrap().execute().unwrap();
        w.finish(Action::Inspect, Ok(result.clone()));
        assert_eq!(w.source_inspection(), Some(&result));
        w.select(Selection::Bundle, PathBuf::from("target.json"));
        assert_eq!(w.source_inspection(), Some(&result));
        w.begin(Action::Plan);
        assert_eq!(w.source_inspection(), Some(&result));
        w.finish(
            Action::Plan,
            Err(CommandError {
                code: "test_plan_failure",
                message: "fixture".into(),
            }),
        );
        assert_eq!(w.source_inspection(), Some(&result));
        w.select(Selection::Destination, PathBuf::from("output.3mf"));
        assert_eq!(w.source_inspection(), Some(&result));
        w.begin(Action::Inspect);
        assert!(w.source_inspection().is_none());
        w.finish(Action::Inspect, Ok(result));
        w.select(Selection::Source, PathBuf::from("missing-source.3mf"));
        assert!(w.source_inspection().is_none());
        let failed = w.request(Action::Inspect).unwrap().execute();
        assert!(failed.is_err());
        w.finish(Action::Inspect, failed);
        assert!(w.source_inspection().is_none());
        assert_eq!(fs::read(&source).unwrap(), before);
    }

    #[test]
    fn changing_installed_target_clears_previous_bundle_and_output() {
        let mut w = Workspace::default();
        let source = source_fixture();
        w.select(Selection::Source, source.clone());
        let inspected = w.request(Action::Inspect).unwrap().execute().unwrap();
        w.finish(Action::Inspect, Ok(inspected.clone()));
        w.select(Selection::Bundle, PathBuf::from("previous-bundle.json"));
        w.select(Selection::Destination, PathBuf::from("previous-output.3mf"));
        assert!(w.request(Action::Convert).is_some());
        w.clear_target();
        assert!(w.bundle().is_none());
        assert!(w.destination().is_none());
        assert!(w.request(Action::Plan).is_none());
        assert!(w.request(Action::Convert).is_none());
        assert_eq!(w.source(), Some(&source));
        assert_eq!(w.source_inspection(), Some(&inspected));
        w.select(Selection::Bundle, PathBuf::from("new-bundle.json"));
        assert!(w.request(Action::Plan).is_some());
        assert!(w.request(Action::Convert).is_none());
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
        w.clear_target();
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
        let rows = converted_material_rows(&result);
        assert_eq!(rows.len(), 3);
        for (index, slot) in result["receipt"]["slots"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
        {
            assert_eq!(
                rows[index],
                format!(
                    "#{} | {} | {}",
                    index + 1,
                    slot["type"].as_str().unwrap(),
                    slot["color"].as_str().unwrap()
                )
            );
        }
        assert!(converted_material_rows(&json!({})).is_empty());
        println!("UI_MATERIAL_ROWS={}", rows.join("; "));
        assert_eq!(result["readback"]["slice_caches"], 0);
        assert!(dest.is_file());
        assert_eq!(std::fs::read(&source).unwrap(), before);
        assert_eq!(std::fs::read(&path).unwrap(), manifest_before);
        // Reuse the actual saved result, not a guessed name or the original source.
        assert!(w.saved_project().is_none());
        w.finish(Action::Convert, Ok(result.clone()));
        let saved = w.saved_project().expect("successful receipt path");
        assert_eq!(saved.canonicalize().unwrap(), dest.canonicalize().unwrap());
        let saved_before = std::fs::read(&saved).unwrap();
        w.select(Selection::Source, saved.clone());
        assert_eq!(w.source(), Some(&saved));
        assert!(w.destination().is_none() && w.request(Action::Convert).is_none());
        assert!(w.saved_project().is_none() && w.source_inspection().is_none());
        w.begin(Action::Inspect);
        let reopened = w.request(Action::Inspect).unwrap().execute().unwrap();
        assert_eq!(reopened["triangles"], result["readback"]["triangles"]);
        w.finish(Action::Inspect, Ok(reopened.clone()));
        assert_eq!(w.source_inspection(), Some(&reopened));
        assert_eq!(std::fs::read(&saved).unwrap(), saved_before);
        assert_eq!(std::fs::read(&source).unwrap(), before);
        println!(
            "REOPENED_SAVED_PROJECT={} triangles={}",
            saved.display(),
            reopened["triangles"]
        );
        w.clear_target();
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

#[cfg(test)]
mod snapmaker_installed_selection_tests {
    use super::*;

    #[test]
    #[ignore = "requires installed Snapmaker U1 profiles and private real MakerWorld source"]
    fn real_u1_ui_request_matches_native_accepted_output() {
        let path = PathBuf::from(std::env::var_os("SLICECRAFT_U1_MANIFEST").unwrap());
        let source = PathBuf::from(std::env::var_os("SLICECRAFT_REAL_SOURCE").unwrap());
        let root = PathBuf::from(std::env::var_os("SLICECRAFT_U1_OUTPUT").unwrap());
        let expected = PathBuf::from(std::env::var_os("SLICECRAFT_U1_REFERENCE").unwrap());
        let before = std::fs::read(&source).unwrap();
        let defaults = read_machine_defaults(&path, "Snapmaker U1 (0.4 nozzle)").unwrap();
        let catalog = read_installed_catalog(&path).unwrap();
        let selected = InstalledSelection::from_defaults(&defaults)
            .unwrap()
            .with_catalog_materials(
                &catalog,
                &[
                    "Generic PLA @U1 0.4 nozzle".to_string(),
                    "Generic PETG @U1 0.4 nozzle".to_string(),
                ],
            )
            .unwrap();
        let mut workspace = Workspace::default();
        workspace.select(Selection::Source, source.clone());
        workspace.select_installed(selected);
        let plan = workspace.request(Action::Plan).unwrap().execute().unwrap();
        assert_eq!(plan["profile_source"], "fresh_installed_selection");
        let destination = root.join("direct-ui-semantic.3mf");
        workspace.select(Selection::Destination, destination.clone());
        let result = workspace
            .request(Action::Convert)
            .unwrap()
            .execute()
            .unwrap();
        assert_eq!(result["target"], "u1");
        // GPUI enables serde_json/preserve_order transitively. Compare the
        // complete archive, allowing only JSON object member ordering.
        use std::io::Read;
        let mut actual = zip::ZipArchive::new(std::fs::File::open(destination).unwrap()).unwrap();
        let mut reference = zip::ZipArchive::new(std::fs::File::open(expected).unwrap()).unwrap();
        assert_eq!(actual.len(), reference.len());
        for index in 0..reference.len() {
            let mut entry = reference.by_index(index).unwrap();
            let name = entry.name().unwrap().into_owned();
            let mut expected_bytes = Vec::new();
            entry.read_to_end(&mut expected_bytes).unwrap();
            let mut other = actual.by_index(index).unwrap();
            assert_eq!(other.name().unwrap().as_ref(), name.as_str());
            let mut actual_bytes = Vec::new();
            other.read_to_end(&mut actual_bytes).unwrap();
            if name == "Metadata/project_settings.config" {
                let mut a: serde_json::Value = serde_json::from_slice(&actual_bytes).unwrap();
                let mut b: serde_json::Value = serde_json::from_slice(&expected_bytes).unwrap();
                a.sort_all_objects();
                b.sort_all_objects();
                assert!(a == b, "project settings differ");
            } else {
                assert!(
                    actual_bytes == expected_bytes,
                    "archive member differs: {name}"
                );
            }
        }
        assert_eq!(std::fs::read(source).unwrap(), before);
    }
}

#[cfg(test)]
mod verified_target_selection_tests {
    use super::*;

    #[test]
    fn new_targets_use_the_same_installed_command_path() {
        let mut defaults = json!({
            "vendor":"Flashforge","vendor_version":"02.04.00.10",
            "machine":"Flashforge Creator 5 0.4 nozzle","manifest":"Flashforge.json",
            "process":{"status":"resolved","name":"Adventurer default"},
            "filaments":{"slots":[{"status":"resolved","name":"Adventurer PLA"}]}
        });
        for (machine, material) in [
            ("Flashforge Creator 5 0.4 nozzle", "Generic PLA @FF C5"),
            ("Flashforge Creator 5 Pro 0.4 nozzle", "Generic PLA @FF C5P"),
        ] {
            defaults["machine"] = json!(machine);
            let selection = InstalledSelection::from_defaults(&defaults).unwrap();
            assert!(selection.generic);
            assert_eq!(selection.process_name(), "0.20mm Standard @FF C5");
            assert_eq!(selection.material_names(), vec![material.to_owned()]);
            assert_eq!(defaults["process"]["name"], "Adventurer default");
        }
        defaults["machine"] = json!("Flashforge Creator 5 Pro 0.6 nozzle");
        assert!(InstalledSelection::from_defaults(&defaults).is_none());
        let defaults = json!({
            "vendor":"Elegoo","machine":"Elegoo Centauri Carbon 2 0.4 nozzle","manifest":"Elegoo.json",
            "process":{"status":"resolved","name":"0.20mm Standard @Elegoo CC2 0.4 nozzle"},
            "filaments":{"slots":[{"status":"resolved","name":"Elegoo PLA @ECC2"}]}
        });
        let selection = InstalledSelection::from_defaults(&defaults).unwrap();
        assert!(selection.generic);
        assert_eq!(
            selection.material_names(),
            vec!["Elegoo PLA @ECC2".to_owned()]
        );
    }

    #[test]
    #[ignore = "requires exact installed Flash Studio and ElegooSlicer profiles and retained real source"]
    fn real_new_target_ui_requests_plan_convert_and_readback() {
        let source = PathBuf::from(std::env::var_os("SLICECRAFT_REAL_SOURCE").unwrap());
        let root = PathBuf::from(std::env::var_os("SLICECRAFT_NEW_TARGET_OUTPUT").unwrap());
        let flash = PathBuf::from(std::env::var_os("SLICECRAFT_FLASH_MANIFEST").unwrap());
        let elegoo = PathBuf::from(std::env::var_os("SLICECRAFT_ELEGOO_MANIFEST").unwrap());
        let before = std::fs::read(&source).unwrap();
        for (manifest, machine, target, petg) in [
            (
                &flash,
                "Flashforge Creator 5 0.4 nozzle",
                "c5",
                "Generic PETG @FF C5",
            ),
            (
                &flash,
                "Flashforge Creator 5 Pro 0.4 nozzle",
                "c5p",
                "Generic PETG @FF C5P",
            ),
            (
                &elegoo,
                "Elegoo Centauri Carbon 2 0.4 nozzle",
                "cc2",
                "Elegoo PETG @ECC2",
            ),
        ] {
            let defaults = read_machine_defaults(manifest, machine).unwrap();
            let catalog = read_installed_catalog(manifest).unwrap();
            let selection = InstalledSelection::from_defaults(&defaults).unwrap();
            let process = selection.process_name().to_owned();
            let mut materials = selection.material_names();
            materials.push(petg.to_owned());
            let selection = selection
                .with_catalog_process(&catalog, &process)
                .unwrap()
                .with_catalog_materials(&catalog, &materials)
                .unwrap();
            let mut w = Workspace::default();
            w.select(Selection::Source, source.clone());
            w.select_installed(selection);
            let plan = w.request(Action::Plan).unwrap().execute().unwrap();
            assert_eq!(plan["validation"]["target"], target);
            let destination = root.join(format!("{target}-ui-state.3mf"));
            w.select(Selection::Destination, destination.clone());
            let result = w.request(Action::Convert).unwrap().execute().unwrap();
            assert_eq!(result["target"], target);
            assert_eq!(result["readback"]["triangles"], 56090);
            assert_eq!(result["readback"]["slice_caches"], 0);
            w.finish(Action::Convert, Ok(result));
            assert!(w.saved_installed_target().is_some());
            assert!(destination.is_file());
            assert_eq!(std::fs::read(&source).unwrap(), before);
            println!(
                "accepted installed UI-state route {target}: {}",
                destination.display()
            );
        }
    }
}
