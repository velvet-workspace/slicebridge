//! QIDI X-Plus 5 adapter for the existing native conversion bundle contract.
//! Only fresh, trusted resolver receipts may reach this module. The compatibility
//! evaluator owns declaration checks; this adapter owns the target-specific projection.
//! Successful assembly is not source validation or native slicer import acceptance.
use super::profile_compatibility::{evaluate, Status};
use serde_json::{json, Map, Value};
use std::path::Path;

const METADATA: [&str; 12] = [
    "type",
    "name",
    "from",
    "inherits",
    "setting_id",
    "instantiation",
    "renamed_from",
    "compatible_printers",
    "compatible_printers_condition",
    "compatible_prints",
    "compatible_prints_condition",
    "upward_compatible_machine",
];

fn settings(receipt: &Value) -> Result<Map<String, Value>, String> {
    let profile = receipt["profile"]
        .as_object()
        .ok_or("Missing resolved profile object")?;
    Ok(profile
        .iter()
        .filter(|(key, _)| !METADATA.contains(&key.as_str()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect())
}

fn required_str<'a>(value: &'a Value, key: &str) -> Result<&'a str, String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| format!("Missing resolver receipt field {key}"))
}

fn machine_owned(key: &str) -> bool {
    key.starts_with("machine_")
        || [
            "nozzle_diameter",
            "extruder_offset",
            "printer_variant",
            "printable_area",
            "printable_height",
            "bed_exclude_area",
            "change_filament_gcode",
            "layer_change_gcode",
            "before_layer_change_gcode",
        ]
        .contains(&key)
}

/// Assemble only the native engine's established qidi/X-Plus 5 contract.
/// Inputs come from fresh profiles_resolve calls, not caller-supplied assertions.
/// Source-dependent material mapping, settings preservation and validation remain
/// the existing project_plan/project_convert handlers' responsibility.
pub fn assemble(
    machine: &Value,
    process: &Value,
    filaments: &[Value],
    nozzle: &str,
) -> Result<Value, String> {
    if !["0.2", "0.4", "0.6", "0.8"].contains(&nozzle) {
        return Err("Unsupported canonical X-Plus 5 nozzle".into());
    }
    if required_str(machine, "vendor")? != "X-5-Series"
        || machine["profile"]["printer_model"].as_str() != Some("X-Plus 5")
        || required_str(machine, "name")? != format!("X-Plus 5 {nozzle} nozzle")
    {
        return Err("Expected an explicit QIDI X-Plus 5 machine profile".into());
    }
    assemble_installed(machine, process, filaments, nozzle)
}

/// Shared Orca-family projection for exact, verified OEM models. The existing
/// QIDI command keeps its original strict identity contract; integration may
/// expose this generic entry through the shared registry.
pub fn assemble_installed(
    machine: &Value,
    process: &Value,
    filaments: &[Value],
    nozzle: &str,
) -> Result<Value, String> {
    let (target, slicer, slicer_id, model) = match (
        required_str(machine, "vendor")?,
        machine["profile"]["printer_model"].as_str(),
    ) {
        ("X-5-Series", Some("X-Plus 5"))
            if ["0.2", "0.4", "0.6", "0.8"].contains(&nozzle)
                && required_str(machine, "name")? == format!("X-Plus 5 {nozzle} nozzle") =>
        {
            ("qidi", "QIDIStudio", "qidi-studio", "X-Plus 5")
        }
        ("Snapmaker", Some("Snapmaker U1"))
            if nozzle == "0.4"
                && required_str(machine, "name")? == "Snapmaker U1 (0.4 nozzle)"
                && machine["profile"]["nozzle_diameter"] == json!(["0.4", "0.4", "0.4", "0.4"]) =>
        {
            ("u1", "Snapmaker Orca", "snapmaker-orca", "Snapmaker U1")
        }
        ("Flashforge", Some(model @ ("Flashforge Creator 5" | "Flashforge Creator 5 Pro")))
            if nozzle == "0.4"
                && required_str(machine, "name")? == format!("{model} {nozzle} nozzle")
                && machine["profile"]["nozzle_diameter"] == json!(["0.4", "0.4", "0.4", "0.4"]) =>
        {
            (
                if model == "Flashforge Creator 5" {
                    "c5"
                } else {
                    "c5p"
                },
                "Flash Studio Desktop",
                "flash-studio",
                model,
            )
        }
        ("Elegoo", Some("Elegoo Centauri Carbon 2"))
            if nozzle == "0.4"
                && required_str(machine, "name")? == "Elegoo Centauri Carbon 2 0.4 nozzle"
                && machine["profile"]["nozzle_diameter"] == json!(["0.4"]) =>
        {
            (
                "cc2",
                "ElegooSlicer",
                "elegoo-slicer",
                "Elegoo Centauri Carbon 2",
            )
        }
        _ => return Err("Unsupported or inconsistent installed OEM machine identity".into()),
    };
    if filaments.is_empty() || filaments.len() > 16 {
        return Err("Select 1..16 distinct material types".into());
    }
    let diameter: f64 = nozzle.parse().map_err(|_| "Invalid nozzle")?;
    let mut profiles = Map::new();
    let mut materials = Map::new();
    for filament in filaments {
        let report = evaluate(machine, process, filament, diameter)?;
        if report.status != Status::DeclaredMatch {
            return Err(format!(
                "Compatibility not established for {}: {:?}",
                required_str(filament, "name")?,
                report.status
            ));
        }
        let profile = &filament["profile"];
        let types = profile["filament_type"]
            .as_array()
            .ok_or("Missing filament type")?;
        let material = match types.as_slice() {
            [one] => one
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .ok_or("Invalid filament type")?,
            _ => return Err("Expected one declared material type per preset".into()),
        };
        let id = profile["filament_id"].as_str().filter(|s| {
            !s.is_empty()
                && s.len() <= 64
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        });
        if target == "qidi" && id.is_none() {
            return Err(format!("Missing verified QIDI filament_id for {material}"));
        }
        if profiles.contains_key(material) {
            return Err(format!("More than one preset for material type {material}"));
        }
        profiles.insert(material.into(), json!(required_str(filament, "name")?));
        materials.insert(material.into(), Value::Object(settings(filament)?));
    }
    let pla_name = profiles
        .get("PLA")
        .and_then(Value::as_str)
        .ok_or("An explicit compatible PLA baseline is required by the existing bundle contract")?
        .to_owned();
    let pla = materials["PLA"].as_object().ok_or("Invalid PLA baseline")?;
    let machine_settings = settings(machine)?;
    let process_settings = settings(process)?;
    let mut project = machine_settings.clone();
    project.extend(process_settings);
    project.extend(pla.clone());
    for (key, value) in &machine_settings {
        if machine_owned(key) {
            project.insert(key.clone(), value.clone());
        }
    }
    project.insert("printer_model".into(), json!(model));
    project.insert(
        "printer_settings_id".into(),
        json!(required_str(machine, "name")?),
    );
    project.insert(
        "print_settings_id".into(),
        json!(required_str(process, "name")?),
    );
    project.insert("filament_settings_id".into(), json!([pla_name]));
    project.insert("filament_type".into(), json!(["PLA"]));
    // Source colors are owned by the conversion planner, not guessed here.
    if target == "u1" {
        project.insert("filament_colour".into(), json!(["#FFFFFF"]));
    }
    let manifest = Path::new(required_str(machine, "manifest")?);
    let root = manifest
        .parent()
        .ok_or("Manifest lacks a parent directory")?;
    Ok(json!({
        "target": target, "slicer": slicer, "slicer_id": slicer_id,
        "root": root, "nozzle": nozzle,
        "profile": {
            "name": target, "display_name": model, "printer_model_id": model,
            // Existing converter's raw virtual-palette baseline, not physical tool count.
            "filament_slots": 4, "filament_profiles": profiles,
            "default_filament_profile": pla_name, "project_settings": project
        },
        "material_settings": materials
    }))
}
