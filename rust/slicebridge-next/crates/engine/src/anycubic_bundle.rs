//! Anycubic Kobra 3 candidate metadata for the native conversion contract.
//! Only fresh, trusted resolver receipts may reach this module. Declared
//! compatibility is necessary but is not conversion safety, slicer import
//! acceptance, or G-code generation. The output is candidate metadata only;
//! native routing remains unsupported and conversion is not validated.
use super::profile_compatibility::{evaluate, Status};
use serde_json::{json, Map, Value};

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

const CANDIDATE_TARGET: &str = "anycubic-kobra-3-candidate";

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

fn provenance(receipt: &Value) -> Result<Value, String> {
    let chain = receipt
        .get("chain")
        .filter(|v| v.is_array())
        .ok_or("Missing resolver receipt chain")?;
    let key_origin = receipt
        .get("key_origin")
        .filter(|v| v.is_object())
        .ok_or("Missing resolver receipt key_origin")?;
    Ok(json!({
        "name": required_str(receipt, "name")?,
        "vendor": required_str(receipt, "vendor")?,
        "vendor_version": required_str(receipt, "vendor_version")?,
        "manifest": required_str(receipt, "manifest")?,
        "chain": chain,
        "key_origin": key_origin,
    }))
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

/// The nozzle must be a canonical decimal string (no padding or trailing zeros),
/// so that it can be compared exactly against the machine profile name.
fn canonical_nozzle(nozzle: &str) -> Result<f64, String> {
    let diameter: f64 = nozzle
        .parse()
        .map_err(|_| "Unsupported canonical Kobra 3 nozzle".to_owned())?;
    if !diameter.is_finite() || diameter <= 0.0 || diameter.to_string() != nozzle {
        return Err("Unsupported canonical Kobra 3 nozzle".into());
    }
    Ok(diameter)
}

/// Routes the candidate through the probe's validator with a deliberately
/// non-routable target. Success here would mean the backend accepted an
/// unvalidated Anycubic bundle, so that outcome is returned as an error.
fn native_backend(
    nozzle: &str,
    project: &Map<String, Value>,
    materials: &Map<String, Value>,
    material_types: &[&str],
) -> Result<Value, String> {
    let filaments: Vec<Value> = material_types
        .iter()
        .enumerate()
        .map(|(index, material)| json!({"id": index + 1, "type": material}))
        .collect();
    let request = json!({
        "bundle": {
            "target": CANDIDATE_TARGET,
            "slicer": "Anycubic Slicer Next",
            "nozzle": nozzle,
            "profile": {
                "name": CANDIDATE_TARGET,
                "display_name": "Anycubic Kobra 3",
                "printer_model_id": "Anycubic Kobra 3",
                "project_settings": project,
            },
            "material_settings": materials,
        },
        "filaments": filaments,
    });
    match slicebridge_3mf_probe::validate_native_bundle(&request) {
        Ok(_) => {
            Err("Native backend unexpectedly accepted the non-routable Anycubic candidate".into())
        }
        Err(error) if error.starts_with("unsupported native target ") => {
            Ok(json!({"status": "unsupported", "error": error}))
        }
        Err(error) => Err(format!(
            "Unexpected native candidate validation failure: {error}"
        )),
    }
}

/// Assemble candidate metadata for an explicit Anycubic Kobra 3 selection.
/// Inputs must come from fresh profiles_resolve receipts; nothing is guessed.
/// Hardware and slot counts are not synthesized, and vendor files are not touched.
pub fn assemble(
    machine: &Value,
    process: &Value,
    filaments: &[Value],
    nozzle: &str,
) -> Result<Value, String> {
    let diameter = canonical_nozzle(nozzle)?;
    if required_str(machine, "vendor")? != "Anycubic"
        || machine["profile"]["printer_model"].as_str() != Some("Anycubic Kobra 3")
        || required_str(machine, "name")? != format!("Anycubic Kobra 3 {nozzle} nozzle")
    {
        return Err("Expected an explicit Anycubic Kobra 3 machine profile".into());
    }
    if filaments.is_empty() || filaments.len() > 16 {
        return Err("Select 1..16 distinct material types".into());
    }
    let mut profiles = Map::new();
    let mut materials = Map::new();
    let mut material_types: Vec<&str> = Vec::new();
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
        if profiles.contains_key(material) {
            return Err(format!("More than one preset for material type {material}"));
        }
        profiles.insert(material.into(), json!(required_str(filament, "name")?));
        materials.insert(material.into(), Value::Object(settings(filament)?));
        material_types.push(material);
    }
    let pla_name = profiles
        .get("PLA")
        .and_then(Value::as_str)
        .ok_or("An explicit compatible PLA baseline is required")?
        .to_owned();
    let pla = materials["PLA"]
        .as_object()
        .ok_or("Invalid PLA baseline")?
        .clone();
    let machine_settings = settings(machine)?;
    let process_settings = settings(process)?;
    let mut project = machine_settings.clone();
    project.extend(process_settings);
    project.extend(pla);
    // A lower-layer process or material must not invent a machine-owned
    // setting that the selected OEM machine did not declare.
    project.retain(|key, _| !machine_owned(key) || machine_settings.contains_key(key));
    for (key, value) in &machine_settings {
        if machine_owned(key) {
            project.insert(key.clone(), value.clone());
        }
    }
    project.insert("printer_model".into(), json!("Anycubic Kobra 3"));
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
    let backend = native_backend(nozzle, &project, &materials, &material_types)?;
    let provenance_report = json!({
        "machine": provenance(machine)?,
        "process": provenance(process)?,
        "filaments": filaments.iter().map(provenance).collect::<Result<Vec<Value>, String>>()?,
    });
    Ok(json!({
        "vendor": required_str(machine, "vendor")?,
        "machine": required_str(machine, "name")?,
        "process": required_str(process, "name")?,
        "nozzle": nozzle,
        "filament_profiles": profiles,
        "material_settings": materials,
        "project_settings": project,
        "provenance": provenance_report,
        "native_backend": backend,
        "conversion_readiness": "not_validated",
    }))
}
