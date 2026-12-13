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
            "nozzle_volume_type",
            "default_nozzle_volume_type",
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

// Flash Studio's installed 02.04.00.10 catalog omits these two values in
// its Generic PLA Creator 5 leaves. The native config schema defines 40 C
// for each, and isolated native save confirmed that exact value for both
// models. Preserve explicit values (including PETG's 0 = unsupported).
// Source: FlashForge/Orca-Flashforge c45cc8216c184574c36873314ae7ca67c7a1ad,
// src/libslic3r/PrintConfig.cpp, textured_cool_plate_temp[_initial_layer].
// Do not apply to other missing temperatures, materials or catalog versions.
fn flash_creator_material_defaults(target: &str, receipt: &Value, preset: &mut Map<String, Value>) {
    let expected = match target {
        "c5" => "Generic PLA @FF C5",
        "c5p" => "Generic PLA @FF C5P",
        _ => return,
    };
    if receipt["vendor"] != "Flashforge"
        || receipt["vendor_version"] != "02.04.00.10"
        || receipt["name"] != expected
        || receipt["profile"]["filament_type"] != json!(["PLA"])
    {
        return;
    }
    for key in [
        "textured_cool_plate_temp",
        "textured_cool_plate_temp_initial_layer",
    ] {
        preset
            .entry(key.to_owned())
            .or_insert_with(|| json!(["40"]));
    }
}

// A project needs the actual volume type for each physical tool, not
// merely the machine preset's default vector. Native --info on C5 showed
// invalid enum reads when absent or singleton; the exact four OEM values
// resolve that error. Never infer or pad unknown hardware types.
fn flash_creator_nozzle_volume_types(
    machine: &Map<String, Value>,
    project: &mut Map<String, Value>,
) -> Result<(), String> {
    let values = machine
        .get("nozzle_volume_type")
        .or_else(|| machine.get("default_nozzle_volume_type"))
        .and_then(Value::as_array)
        .filter(|values| values.len() == 4 && values.iter().all(|v| v.as_str() == Some("Standard")))
        .ok_or("Flash Studio Creator 5 requires four explicit Standard nozzle volume types")?;
    project.insert("nozzle_volume_type".into(), Value::Array(values.clone()));
    Ok(())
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
        let mut preset = settings(filament)?;
        flash_creator_material_defaults(target, filament, &mut preset);
        materials.insert(material.into(), Value::Object(preset));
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
    if matches!(target, "c5" | "c5p") {
        flash_creator_nozzle_volume_types(&machine_settings, &mut project)?;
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

#[cfg(test)]
mod flash_projection_tests {
    use super::*;

    #[test]
    fn creator_uses_machine_volume_vector_and_never_guesses_hardware() {
        let mut machine =
            json!({"default_nozzle_volume_type":["Standard","Standard","Standard","Standard"]})
                .as_object()
                .unwrap()
                .clone();
        let mut project = Map::new();
        flash_creator_nozzle_volume_types(&machine, &mut project).unwrap();
        assert_eq!(
            project["nozzle_volume_type"],
            machine["default_nozzle_volume_type"]
        );
        machine.insert("nozzle_volume_type".into(), json!(["Standard"]));
        assert!(flash_creator_nozzle_volume_types(&machine, &mut project).is_err());
        machine.remove("nozzle_volume_type");
        machine.remove("default_nozzle_volume_type");
        assert!(flash_creator_nozzle_volume_types(&machine, &mut project).is_err());
    }

    #[test]
    fn creator_fills_only_native_verified_missing_generic_pla_defaults() {
        let mut receipt = json!({"vendor":"Flashforge","vendor_version":"02.04.00.10",
            "name":"Generic PLA @FF C5","profile":{"filament_type":["PLA"]}});
        let mut preset = json!({"textured_cool_plate_temp":["35"]})
            .as_object()
            .unwrap()
            .clone();
        flash_creator_material_defaults("c5", &receipt, &mut preset);
        assert_eq!(preset["textured_cool_plate_temp"], json!(["35"]));
        assert_eq!(
            preset["textured_cool_plate_temp_initial_layer"],
            json!(["40"])
        );
        assert_eq!(preset.len(), 2);
        receipt["vendor_version"] = json!("99");
        let mut other = Map::new();
        flash_creator_material_defaults("c5", &receipt, &mut other);
        assert!(other.is_empty());
        receipt["vendor_version"] = json!("02.04.00.10");
        receipt["name"] = json!("Generic PETG @FF C5");
        receipt["profile"]["filament_type"] = json!(["PETG"]);
        other.insert("textured_cool_plate_temp".into(), json!(["0"]));
        flash_creator_material_defaults("c5", &receipt, &mut other);
        assert_eq!(other["textured_cool_plate_temp"], json!(["0"]));
        assert_eq!(other.len(), 1);
    }
}
