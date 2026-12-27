//! Experimental, in-memory conversion plan for an explicit installed OEM bundle.
//! Produces the Go rustExplicitPlan JSON keys (profile, slots, slot_count,
//! mapping, source_settings, supports, preserved) without touching any archive,
//! slicer, printer, or installed profile. The Go side is still authoritative.
use crate::materials::{map_native_material_settings, source_slot_plan, validate_native_bundle};
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;

// Scoped Orca-family plate mapping, enabled only for native-proven targets.
// Plate identity is source intent; temperatures stay owned by resolved OEM materials.
fn preserve_verified_bed(
    target: &str,
    settings: &mut Map<String, Value>,
    source: &Map<String, Value>,
    filament_count: usize,
) -> Result<(), String> {
    if target != "cc2" {
        return Ok(());
    }
    let Some(bed) = source.get("curr_bed_type") else {
        return Ok(());
    };
    // CC2's installed OEM machine declares multi-bed support and default enum
    // 4 (Textured PEI). Its native importer and slicer accepted this exact name.
    if settings
        .get("support_multi_bed_types")
        .and_then(Value::as_str)
        != Some("1")
        || settings.get("default_bed_type").and_then(Value::as_str) != Some("4")
    {
        return Err(
            "CC2: OEM multi-bed capability/default does not match the verified native target"
                .into(),
        );
    }
    let keys = verified_cc2_bed_keys(bed)?;
    for key in keys {
        let compatible = settings
            .get(key)
            .and_then(Value::as_array)
            .is_some_and(|values| {
                filament_count > 0
                    && values.len() >= filament_count
                    && values.iter().take(filament_count).all(|v| {
                        v.as_f64()
                            .or_else(|| v.as_str()?.parse::<f64>().ok())
                            .is_some_and(|n| n.is_finite() && n > 0.0 && n <= 300.0)
                    })
            });
        if !compatible {
            return Err(format!(
                "CC2: source build plate not supported by every mapped OEM material ({key})"
            ));
        }
    }
    settings.insert("curr_bed_type".into(), bed.clone());
    Ok(())
}

fn verified_cc2_bed_keys(bed: &Value) -> Result<[&'static str; 2], String> {
    match bed.as_str() {
        Some("Textured PEI Plate") => {
            Ok(["textured_plate_temp", "textured_plate_temp_initial_layer"])
        }
        Some("Cool Plate") => Ok(["cool_plate_temp", "cool_plate_temp_initial_layer"]),
        _ => Err("CC2: source build plate has no verified compatible OEM mapping".into()),
    }
}

// If every selected material omits a key, the mapper retains the flattened
// profile's old value. This is not proof of support for those materials.
fn verify_cc2_bed_material_leaves(
    target: &str,
    source: &Map<String, Value>,
    slots: &Value,
    materials: &Value,
) -> Result<(), String> {
    if target != "cc2" {
        return Ok(());
    }
    let Some(bed) = source.get("curr_bed_type") else {
        return Ok(());
    };
    let keys = verified_cc2_bed_keys(bed)?;
    for (index, slot) in slots
        .as_array()
        .ok_or("CC2 source slots missing")?
        .iter()
        .enumerate()
    {
        let material = slot
            .get("type")
            .and_then(Value::as_str)
            .ok_or("CC2 material type missing")?;
        for key in keys {
            if materials
                .get(material)
                .and_then(|preset| preset.get(key))
                .and_then(Value::as_array)
                .and_then(|values| values.first())
                .is_none()
            {
                return Err(format!(
                    "CC2: selected OEM material slot {} lacks verified {key}",
                    index + 1
                ));
            }
        }
    }
    Ok(())
}

const MAX_PRESERVED: usize = 64;
const MAX_PRESERVED_KEY_BYTES: usize = 128;

// Mirrors Go safePrintParameters in engine/bridge/settings.go. Keep in sync.
const SAFE_PRINT_PARAMETERS: [(&str, f64, f64); 13] = [
    ("layer_height", 0.04, 0.64),
    ("initial_layer_print_height", 0.04, 0.64),
    ("wall_loops", 1.0, 12.0),
    ("top_shell_layers", 0.0, 20.0),
    ("bottom_shell_layers", 0.0, 20.0),
    ("sparse_infill_density", 0.0, 100.0),
    ("support_threshold_angle", 0.0, 90.0),
    ("brim_width", 0.0, 30.0),
    ("skirt_loops", 0.0, 12.0),
    ("skirt_distance", 0.0, 30.0),
    ("elefant_foot_compensation", 0.0, 3.0),
    ("elephant_foot_compensation", 0.0, 3.0),
    ("xy_contour_compensation", -2.0, 2.0),
];

fn parse_number_setting(raw: &str) -> Option<f64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 24 {
        return None;
    }
    trimmed
        .strip_suffix('%')
        .unwrap_or(trimmed)
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
}

// Port of Go profileLayerLimit: every listed value must be one shared number in (0, 1].
fn profile_layer_limit(raw: Option<&Value>) -> Option<f64> {
    let items: Vec<&Value> = match raw? {
        Value::Array(values) => values.iter().collect(),
        single => vec![single],
    };
    let mut first = None;
    for item in items {
        let text = match item {
            Value::String(s) => s.clone(),
            Value::Number(n) => n.to_string(),
            _ => return None,
        };
        let number = parse_number_setting(&text).filter(|n| *n > 0.0 && *n <= 1.0)?;
        if first.is_some_and(|f: f64| (number - f).abs() > 0.000001) {
            return None;
        }
        first.get_or_insert(number);
    }
    first
}

/// Copies explicitly named, bounds-checked source process values into the
/// in-memory OEM settings. Unlike Go's silent skip, every invalid name fails.
fn apply_preserved(
    settings: &mut Map<String, Value>,
    source: &Map<String, Value>,
    names: &[String],
) -> Result<(), String> {
    let mut seen = BTreeSet::new();
    for name in names {
        if !seen.insert(name.as_str()) {
            return Err(format!("preserved key {name:?} is duplicated"));
        }
        let (_, min, max) = SAFE_PRINT_PARAMETERS
            .iter()
            .find(|(key, _, _)| key == name)
            .ok_or_else(|| format!("preserved key {name:?} is not a safe print parameter"))?;
        let original = source
            .get(name)
            .and_then(Value::as_str)
            .ok_or_else(|| format!("preserved key {name:?} must be a string in source_settings"))?;
        if !settings.contains_key(name) {
            return Err(format!(
                "preserved key {name:?} is absent from the OEM profile"
            ));
        }
        let value = parse_number_setting(original)
            .filter(|v| *v >= *min && *v <= *max)
            .ok_or_else(|| format!("preserved key {name:?} is outside its safe range"))?;
        if name == "layer_height" || name == "initial_layer_print_height" {
            let low = profile_layer_limit(settings.get("min_layer_height"));
            let high = profile_layer_limit(settings.get("max_layer_height"));
            if low.is_some_and(|l| value < l) || high.is_some_and(|h| value > h) {
                return Err(format!(
                    "preserved key {name:?} is outside the OEM layer height limits"
                ));
            }
        }
        settings.insert(name.clone(), Value::String(original.to_owned()));
    }
    Ok(())
}

// Mirror Go preservedProfile's automatic safe process-intent selection for
// verified source project_settings, without delegating the decision to Go.
// The result is sorted to keep repeat conversion receipts deterministic.
fn auto_preserved_names(
    target_settings: &Map<String, Value>,
    source_settings: &Map<String, Value>,
) -> Vec<String> {
    let mut accepted = Vec::new();
    for &(key, min, max) in &SAFE_PRINT_PARAMETERS {
        if !target_settings.contains_key(key) {
            continue;
        }
        let Some(original) = source_settings.get(key).and_then(Value::as_str) else {
            continue;
        };
        let Some(value) = parse_number_setting(original) else {
            continue;
        };
        if value < min || value > max {
            continue;
        }
        if key == "layer_height" || key == "initial_layer_print_height" {
            let lower = profile_layer_limit(target_settings.get("min_layer_height"));
            let upper = profile_layer_limit(target_settings.get("max_layer_height"));
            if lower.is_some_and(|floor| value < floor)
                || upper.is_some_and(|ceiling| value > ceiling)
            {
                continue;
            }
        }
        accepted.push(key.to_owned());
    }
    accepted.sort();
    accepted
}

fn preserved_names(request: &Value) -> Result<Vec<String>, String> {
    let Some(raw) = request.get("preserved") else {
        return Ok(Vec::new());
    };
    if raw.is_null() {
        return Ok(Vec::new());
    }
    let values = raw
        .as_array()
        .ok_or_else(|| "preserved must be an array of setting names".to_owned())?;
    if values.len() > MAX_PRESERVED {
        return Err("too many preserved settings".into());
    }
    values
        .iter()
        .map(|value| {
            value
                .as_str()
                .filter(|s| !s.is_empty() && s.len() <= MAX_PRESERVED_KEY_BYTES && !s.contains(';'))
                .map(ToOwned::to_owned)
                .ok_or_else(|| "preserved setting key invalid".to_owned())
        })
        .collect()
}

/// Go supports detection: a direct "1" or an override naming enable_support.
fn source_supports(settings: &Map<String, Value>) -> bool {
    if settings.get("enable_support").and_then(Value::as_str) == Some("1") {
        return true;
    }
    settings
        .get("different_settings_to_system")
        .and_then(Value::as_array)
        .is_some_and(|items| {
            items
                .iter()
                .any(|item| item.as_str().is_some_and(|s| s.contains("enable_support")))
        })
}

// Port of Go alignFlashStudioFourToolSupportFlags for the verified Creator 5
// target. Only an absent list or the known single "0" default is expanded;
// complete or conflicting manufacturer flags are never guessed or remapped.
// Only the installed Flash Studio owner may enable this OEM-specific fix.
fn align_c5_support_flags(
    settings: &mut Map<String, Value>,
    source_count: usize,
    count: usize,
) -> Result<(), String> {
    if settings
        .get("nozzle_diameter")
        .and_then(Value::as_array)
        .map(Vec::len)
        != Some(4)
    {
        return Err("Flashforge Creator 5 requires exactly four physical nozzle entries".into());
    }
    if let Some(raw) = settings.get("filament_is_support") {
        let flags = raw
            .as_array()
            .ok_or_else(|| "Flashforge Creator 5 support flag type is invalid".to_owned())?;
        if flags.len() == count {
            return Ok(());
        }
        // The material mapper can supply one verified zero per actual source
        // slot. Only pad that complete zero array (or the known single default)
        // for unused virtual slots. Do not repair partial nonzero flags.
        let known_default = (flags.len() == 1 || flags.len() == source_count)
            && !flags.is_empty()
            && flags
                .iter()
                .all(|flag| flag.as_str() == Some("0") || flag.as_f64() == Some(0.0));
        if !known_default {
            return Err(format!(
                "Flashforge Creator 5 support flags mismatch {count} material slots"
            ));
        }
    }
    settings.insert(
        "filament_is_support".to_owned(),
        Value::Array(vec![json!("0"); count]),
    );
    Ok(())
}

// QIDIStudio resolves every virtual filament against its verified installed
// preset ID. A lone legacy filament_id scalar mistakenly applies PLA to the
// final PETG slot; the OEM format instead stores per-slot filament_ids and
// filament_self_index. The values are never guessed from source colors.
fn bind_qidi_project_material_identity(
    project: &mut Map<String, Value>,
    installed: &Map<String, Value>,
    slots: &[Value],
) -> Result<(), String> {
    if slots.is_empty() || slots.len() > 64 {
        return Err("QIDI virtual filament count must be 1..64".into());
    }
    let mut ids = Vec::with_capacity(slots.len());
    let mut indices = Vec::with_capacity(slots.len());
    let mut support_flags = Vec::with_capacity(slots.len());
    for (index, slot) in slots.iter().enumerate() {
        let material = slot
            .get("type")
            .and_then(Value::as_str)
            .filter(|name| !name.is_empty())
            .ok_or_else(|| format!("QIDI slot {} has no verified material type", index + 1))?;
        let leaf = installed
            .get(material)
            .and_then(Value::as_object)
            .ok_or_else(|| {
                format!(
                    "QIDI slot {} lacks an installed {material:?} material",
                    index + 1
                )
            })?;
        if leaf
            .get("filament_type")
            .and_then(Value::as_array)
            .and_then(|values| values.first())
            .and_then(Value::as_str)
            != Some(material)
        {
            return Err(format!(
                "QIDI slot {} installed filament type does not match {material:?}",
                index + 1
            ));
        }
        let id = leaf
            .get("filament_id")
            .and_then(Value::as_str)
            .filter(|value| {
                !value.is_empty()
                    && value.len() <= 64
                    && value
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
            })
            .ok_or_else(|| {
                format!(
                    "QIDI slot {} lacks a valid installed filament_id",
                    index + 1
                )
            })?;
        // QIDIStudio 2.07.02.73 defines a single false default in
        // PrintConfig.cpp. Its CLI checks that the project has one support
        // flag per virtual filament when it computes missing flush volumes.
        // Material-specific OEM declarations take precedence over that
        // native default; never copy the first material flag to other slots.
        let support_flag = match leaf.get("filament_is_support") {
            None => "0",
            Some(raw) => match raw.as_array().map(Vec::as_slice) {
                Some([value]) => match value {
                    Value::String(s) if s == "0" || s == "1" => s.as_str(),
                    Value::Bool(false) => "0",
                    Value::Bool(true) => "1",
                    Value::Number(n) if n.as_i64() == Some(0) => "0",
                    Value::Number(n) if n.as_i64() == Some(1) => "1",
                    _ => {
                        return Err(format!(
                            "QIDI slot {} invalid filament_is_support value",
                            index + 1
                        ))
                    }
                },
                _ => {
                    return Err(format!(
                        "QIDI slot {} requires one OEM filament_is_support value",
                        index + 1
                    ))
                }
            },
        };
        support_flags.push(json!(support_flag));
        ids.push(json!(id));
        indices.push(json!((index + 1).to_string()));
    }
    project.remove("filament_id");
    project.insert("filament_ids".to_owned(), Value::Array(ids));
    project.insert("filament_self_index".to_owned(), Value::Array(indices));
    project.insert(
        "filament_is_support".to_owned(),
        Value::Array(support_flags),
    );
    Ok(())
}

/// Builds an experimental, Go rustExplicitPlan-compatible plan entirely in memory.
///
/// Request: {"bundle": flattened verified OEM bundle, "filaments": ordered
/// [{"id","color","type"}], "source_settings": object, "preserved": optional
/// array of safe print parameter names}. Omitted preserved triggers Rust's
/// automatic safe source-process selection; explicit [] or null disables it.
/// The input is never mutated.
///
/// Output keys: profile (OEM profile copy with palette-sized filament_slots and
/// map_native_material_settings project_settings), slots, slot_count, mapping,
/// source_settings, supports, preserved.
///
/// Known parity limits versus Go convert.go/targets.go, not reproduced here:
/// Orca-fork compatibility guards, base-profile
/// fallback and Go's silent skipping of unsafe preserved keys. Callers must not
/// treat this plan as an equivalent replacement for the Go path yet.
pub fn build_native_conversion_plan(request: &Value) -> Result<Value, String> {
    let source_settings = request
        .get("source_settings")
        .and_then(Value::as_object)
        .ok_or_else(|| "source_settings must be a JSON object".to_owned())?;
    let identity = validate_native_bundle(request)?;
    let source = source_slot_plan(request)?;
    let target = request["bundle"]["target"].as_str().unwrap_or_default();
    let filament_count = source["slots"].as_array().map_or(0, Vec::len);
    // Go sizes QIDI's X-Plus 5 palette to the exact source count; other
    // targets only grow the four-slot OEM palette to fit the source.
    let slot_count = if target == "qidi" {
        filament_count
    } else {
        identity["virtual_filament_slots"]
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .ok_or_else(|| "virtual filament slot count missing".to_owned())?
    };

    let mut effective = request.clone();
    effective["bundle"]["profile"]["filament_slots"] = json!(slot_count);
    let mapped = map_native_material_settings(&effective)?;
    let mut profile = effective["bundle"]["profile"].clone();
    profile["project_settings"] = mapped["project_settings"].clone();

    let settings = profile["project_settings"]
        .as_object_mut()
        .ok_or_else(|| "profile project_settings must be an object".to_owned())?;
    if target == "qidi" {
        let installed = request["bundle"]["material_settings"]
            .as_object()
            .ok_or_else(|| "QIDI requires verified installed material leaves".to_owned())?;
        let slots = source["slots"]
            .as_array()
            .ok_or_else(|| "QIDI source slots must be an array".to_owned())?;
        bind_qidi_project_material_identity(settings, installed, slots)?;
    }
    let slicer = request["bundle"]["slicer"].as_str().unwrap_or_default();
    if matches!(target, "c5" | "c5p")
        && (slicer == "Flash Studio" || slicer == "Flash Studio Desktop")
    {
        align_c5_support_flags(settings, filament_count, filament_count.max(4))?;
    }
    // Omission delegates *safe source process intent* selection to Rust.
    // Explicit preserved []/null suppresses automatic selection; an
    // explicit list is validated rather than quietly accepting unsafe keys.
    let preserved = if request.get("preserved").is_none() {
        auto_preserved_names(settings, source_settings)
    } else {
        preserved_names(request)?
    };
    apply_preserved(settings, source_settings, &preserved)?;
    verify_cc2_bed_material_leaves(
        target,
        source_settings,
        &source["slots"],
        &request["bundle"]["material_settings"],
    )?;
    preserve_verified_bed(target, settings, source_settings, filament_count)?;

    Ok(json!({
        "profile": profile,
        "slots": source["slots"],
        "slot_count": slot_count,
        "mapping": source["mapping"],
        "source_settings": source_settings,
        "supports": source_supports(source_settings),
        "preserved": preserved,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compose_project_settings;

    const SECRET_START: &str = "OEM_START_SECRET_GCODE";

    #[test]
    fn cc2_verified_bed_retains_oem_temperatures_and_rejects_incompatible_slots() {
        let source =
            json!({"curr_bed_type": "Textured PEI Plate", "textured_plate_temp": ["55", "70"]});
        let mut settings = json!({
            "support_multi_bed_types":"1", "default_bed_type":"4",
            "textured_plate_temp":["60","70"],
            "textured_plate_temp_initial_layer":["60","70"]
        })
        .as_object()
        .unwrap()
        .clone();
        preserve_verified_bed("cc2", &mut settings, source.as_object().unwrap(), 2).unwrap();
        assert_eq!(settings["curr_bed_type"], "Textured PEI Plate");
        assert_eq!(settings["textured_plate_temp"], json!(["60", "70"]));
        settings.insert(
            "textured_plate_temp_initial_layer".into(),
            json!(["60", "0"]),
        );
        assert!(
            preserve_verified_bed("cc2", &mut settings, source.as_object().unwrap(), 2).is_err()
        );
        let other = json!({"curr_bed_type":"Cool Plate"});
        assert!(
            preserve_verified_bed("cc2", &mut settings, other.as_object().unwrap(), 2).is_err()
        );
        settings.insert("cool_plate_temp".into(), json!(["35", "35"]));
        settings.insert("cool_plate_temp_initial_layer".into(), json!(["35", "0"]));
        assert!(
            preserve_verified_bed("cc2", &mut settings, other.as_object().unwrap(), 2).is_err()
        );
        settings.insert("cool_plate_temp_initial_layer".into(), json!(["35", "35"]));
        preserve_verified_bed("cc2", &mut settings, other.as_object().unwrap(), 2).unwrap();
        assert_eq!(settings["curr_bed_type"], "Cool Plate");
        let before = settings.clone();
        preserve_verified_bed("c5", &mut settings, other.as_object().unwrap(), 2).unwrap();
        assert_eq!(before, settings);
    }

    #[test]
    fn cc2_plan_requires_bed_values_from_every_selected_material_leaf() {
        let mut request = bundle_request();
        request["bundle"]["target"] = json!("cc2");
        request["bundle"]["profile"]["name"] = json!("cc2");
        request["bundle"]["profile"]["display_name"] = json!("Elegoo Centauri Carbon 2");
        request["bundle"]["profile"]["printer_model_id"] = json!("Elegoo Centauri Carbon 2");
        request["bundle"]["profile"]["project_settings"]["printer_model"] =
            json!("Elegoo Centauri Carbon 2");
        request["filaments"] = json!([
            {"id":1,"color":"#000000","type":"PLA"},
            {"id":2,"color":"#FFFFFF","type":"PETG"}
        ]);
        request["source_settings"]["curr_bed_type"] = json!("Textured PEI Plate");
        let settings = request["bundle"]["profile"]["project_settings"]
            .as_object_mut()
            .unwrap();
        settings.insert("support_multi_bed_types".into(), json!("1"));
        settings.insert("default_bed_type".into(), json!("4"));
        settings.insert("textured_plate_temp".into(), json!(["60", "70"]));
        settings.insert(
            "textured_plate_temp_initial_layer".into(),
            json!(["60", "70"]),
        );
        assert!(
            build_native_conversion_plan(&request).is_err(),
            "positive flattened profile values cannot prove absent material leaves"
        );
        for (material, temp) in [("PLA", "60"), ("PETG", "70")] {
            for key in ["textured_plate_temp", "textured_plate_temp_initial_layer"] {
                request["bundle"]["material_settings"][material][key] = json!([temp]);
            }
        }
        let plan = build_native_conversion_plan(&request).unwrap();
        assert_eq!(
            plan["profile"]["project_settings"]["curr_bed_type"],
            "Textured PEI Plate"
        );
        assert_eq!(
            plan["profile"]["project_settings"]["textured_plate_temp"],
            json!(["60", "70"])
        );
        request["bundle"]["material_settings"]["PETG"]
            .as_object_mut()
            .unwrap()
            .remove("textured_plate_temp");
        assert!(build_native_conversion_plan(&request).is_err());
        request["bundle"]["material_settings"]["PETG"]["textured_plate_temp"] = json!(["70"]);
        request["bundle"]["material_settings"]["PETG"]["textured_plate_temp_initial_layer"] =
            json!(["0"]);
        assert!(build_native_conversion_plan(&request).is_err());
    }

    fn bundle_request() -> Value {
        json!({
            "bundle": {
                "target": "u1",
                "nozzle": "0.4",
                "profile": {
                    "name": "u1",
                    "display_name": "Snapmaker U1",
                    "printer_model_id": "Snapmaker U1",
                    "filament_slots": 4,
                    "filament_profiles": {"PLA": "Synthetic PLA", "PETG": "Synthetic PETG"},
                    "project_settings": {
                        "printer_model": "Snapmaker U1",
                        "nozzle_diameter": ["0.4", "0.4", "0.4", "0.4"],
                        "machine_start_gcode": SECRET_START,
                        "machine_end_gcode": "END",
                        "layer_height": "0.2",
                        "min_layer_height": ["0.08"],
                        "max_layer_height": ["0.3"],
                        "filament_colour": ["#000000"]
                    }
                },
                "material_settings": {
                    "PLA": {"nozzle_temperature": ["210"], "flow_ratio": ["0.98"], "filament_max_volumetric_speed": ["18"], "filament_settings_id": ["Synthetic PLA"]},
                    "PETG": {"nozzle_temperature": ["245"], "flow_ratio": ["0.97"], "filament_max_volumetric_speed": ["12"], "filament_settings_id": ["Synthetic PETG"]}
                }
            },
            "filaments": [
                {"id": 1, "color": "#FF0000", "type": "PLA"},
                {"id": 2, "color": "#00FF00", "type": "PLA"},
                {"id": 3, "color": "#0000FF", "type": "PLA"},
                {"id": 4, "color": "#FFFF00", "type": "PLA"},
                {"id": 7, "color": "#123456", "type": "PETG"}
            ],
            "source_settings": {"enable_support": "1", "layer_height": "0.2"}
        })
    }

    fn qidi_request() -> Value {
        let mut request = bundle_request();
        request["bundle"]["target"] = json!("qidi");
        request["bundle"]["profile"]["name"] = json!("qidi");
        request["bundle"]["profile"]["display_name"] = json!("X-Plus 5");
        request["bundle"]["profile"]["printer_model_id"] = json!("X-Plus 5");
        request["bundle"]["profile"]["project_settings"]["printer_model"] = json!("X-Plus 5");
        // The old QIDI machine snapshot carries one PLA scalar. The source
        // palette has five virtual filaments, including a PETG fifth slot.
        request["bundle"]["profile"]["project_settings"]["filament_id"] = json!("QFA90");
        for (material, id) in [("PLA", "QFA90"), ("PETG", "QFG90")] {
            request["bundle"]["material_settings"][material]["filament_id"] = json!(id);
            request["bundle"]["material_settings"][material]["filament_type"] = json!([material]);
        }
        request
    }

    fn plan_error(request: &Value) -> String {
        build_native_conversion_plan(request).unwrap_err()
    }

    #[test]
    fn qidi_uses_verified_per_slot_oem_ids_without_overwriting_source_colors() {
        let request = qidi_request();
        let before = request.clone();
        let plan = build_native_conversion_plan(&request).unwrap();
        let settings = &plan["profile"]["project_settings"];
        assert_eq!(
            settings["filament_ids"],
            json!(["QFA90", "QFA90", "QFA90", "QFA90", "QFG90"])
        );
        assert_eq!(
            settings["filament_self_index"],
            json!(["1", "2", "3", "4", "5"])
        );
        assert!(settings.get("filament_id").is_none());
        assert_eq!(
            settings["filament_type"],
            json!(["PLA", "PLA", "PLA", "PLA", "PETG"])
        );
        let completed = compose_project_settings(&plan).unwrap();
        assert_eq!(
            completed["filament_colour"],
            json!(["#FF0000", "#00FF00", "#0000FF", "#FFFF00", "#123456"])
        );
        assert_eq!(completed["filament_ids"], settings["filament_ids"]);
        assert_eq!(
            completed["filament_self_index"],
            settings["filament_self_index"]
        );
        assert_eq!(
            completed["filament_multi_colour"],
            completed["filament_colour"]
        );
        assert!(completed.get("filament_id").is_none());
        assert_eq!(
            request, before,
            "source and verified OEM snapshots must remain unchanged"
        );
    }

    #[test]
    fn qidi_emits_one_oem_support_flag_per_virtual_filament() {
        let mut request = qidi_request();
        let plan = build_native_conversion_plan(&request).unwrap();
        let completed = compose_project_settings(&plan).unwrap();
        assert_eq!(
            completed["filament_is_support"],
            json!(["0", "0", "0", "0", "0"])
        );
        request["bundle"]["profile"]["project_settings"]["filament_is_support"] = json!(["1"]);
        request["bundle"]["material_settings"]["PETG"]["filament_is_support"] = json!(["1"]);
        let plan = build_native_conversion_plan(&request).unwrap();
        let completed = compose_project_settings(&plan).unwrap();
        assert_eq!(
            completed["filament_is_support"],
            json!(["0", "0", "0", "0", "1"])
        );
        request["bundle"]["material_settings"]["PETG"]["filament_is_support"] = json!(["0", "1"]);
        assert!(plan_error(&request).contains("filament_is_support"));
    }

    #[test]
    fn qidi_invalid_or_missing_material_leaf_id_is_never_guessed() {
        let mut req = qidi_request();
        req["bundle"]["material_settings"]["PETG"]["filament_id"] = json!("");
        assert!(plan_error(&req).contains("lacks a valid installed filament_id"));
        req["bundle"]["material_settings"]["PETG"]["filament_id"] = json!("QFG90");
        req["bundle"]["material_settings"]["PETG"]["filament_type"] = json!(["PLA"]);
        assert!(plan_error(&req).contains("filament type does not match"));
    }

    #[test]
    fn four_pla_one_petg_builds_five_slot_plan_with_source_palette() {
        let request = bundle_request();
        let plan = build_native_conversion_plan(&request).unwrap();
        assert_eq!(plan["slot_count"], 5);
        assert_eq!(plan["profile"]["filament_slots"], 5);
        assert_eq!(
            plan["mapping"],
            json!({"1": 1, "2": 2, "3": 3, "4": 4, "7": 5})
        );
        assert_eq!(
            plan["slots"][4],
            json!({"color": "#123456", "type": "PETG"})
        );
        assert_eq!(plan["supports"], true);
        assert_eq!(plan["preserved"], json!(["layer_height"]));
        let settings = &plan["profile"]["project_settings"];
        assert_eq!(
            settings["filament_type"],
            json!(["PLA", "PLA", "PLA", "PLA", "PETG"])
        );
        assert_eq!(settings["filament_settings_id"][4], "Synthetic PETG");
        assert_eq!(
            settings["nozzle_temperature"],
            json!(["210", "210", "210", "210", "245"])
        );
        // Hardware-owned nozzle arrays and installed machine scripts remain OEM-owned.
        assert_eq!(
            settings["nozzle_diameter"],
            json!(["0.4", "0.4", "0.4", "0.4"])
        );
        assert_eq!(settings["machine_start_gcode"], SECRET_START);
    }

    #[test]
    fn plan_composes_into_project_settings_with_source_colors() {
        let plan = build_native_conversion_plan(&bundle_request()).unwrap();
        let composed = compose_project_settings(&plan).unwrap();
        assert_eq!(
            composed["filament_colour"],
            json!(["#FF0000", "#00FF00", "#0000FF", "#FFFF00", "#123456"])
        );
        assert_eq!(composed["printer_model"], "Snapmaker U1");
    }

    #[test]
    fn input_and_original_bundle_are_not_mutated() {
        let request = bundle_request();
        let before = request.clone();
        let _ = build_native_conversion_plan(&request).unwrap();
        assert_eq!(request, before);
    }

    #[test]
    fn named_safe_preserved_key_copies_source_value_after_bounds_checks() {
        let mut request = bundle_request();
        request["preserved"] = json!(["layer_height"]);
        let plan = build_native_conversion_plan(&request).unwrap();
        assert_eq!(plan["preserved"], json!(["layer_height"]));
        assert_eq!(plan["profile"]["project_settings"]["layer_height"], "0.2");
    }

    #[test]
    fn missing_critical_native_value_refuses_plan() {
        let mut request = bundle_request();
        request["bundle"]["material_settings"]["PETG"]
            .as_object_mut()
            .unwrap()
            .remove("nozzle_temperature");
        assert!(plan_error(&request).contains("nozzle_temperature"));
    }

    #[test]
    fn unsupported_filament_material_refuses_plan() {
        let mut request = bundle_request();
        request["filaments"][4]["type"] = json!("ABS");
        assert!(plan_error(&request).contains("ABS"));
    }

    #[test]
    fn mixed_oem_nozzles_refuse_plan() {
        let mut request = bundle_request();
        request["bundle"]["profile"]["project_settings"]["nozzle_diameter"] =
            json!(["0.4", "0.4", "0.6", "0.4"]);
        assert!(plan_error(&request).contains("mixed nozzle"));
    }

    #[test]
    fn malformed_source_mapping_refuses_plan() {
        let mut request = bundle_request();
        request["filaments"][0]["id"] = json!("1");
        assert!(plan_error(&request).contains("filament ID"));

        let mut request = bundle_request();
        request["filaments"][1]["id"] = json!(1);
        assert!(plan_error(&request).contains("duplicate source filament ID"));

        let mut request = bundle_request();
        request["filaments"][2]
            .as_object_mut()
            .unwrap()
            .remove("type");
        assert!(plan_error(&request).contains("filament type must be a string"));

        let mut request = bundle_request();
        request["filaments"][2]["type"] = json!(7);
        assert!(plan_error(&request).contains("type"));
    }

    #[test]
    fn missing_or_non_object_source_settings_refuse_plan() {
        let mut request = bundle_request();
        request.as_object_mut().unwrap().remove("source_settings");
        assert!(plan_error(&request).contains("source_settings"));
        let mut request = bundle_request();
        request["source_settings"] = json!("enable_support=1");
        assert!(plan_error(&request).contains("source_settings"));
    }

    #[test]
    fn unsafe_or_unknown_preserved_keys_refuse_plan() {
        let cases = [
            (json!(["bed_temperature"]), "not a safe print parameter"),
            (json!(["layer_height", "layer_height"]), "duplicated"),
            (json!(["wall_loops"]), "must be a string in source_settings"),
            (json!([""]), "invalid"),
            (json!("layer_height"), "must be an array"),
        ];
        for (preserved, expected) in cases {
            let mut request = bundle_request();
            request["preserved"] = preserved;
            assert!(plan_error(&request).contains(expected), "{expected}");
        }

        let mut request = bundle_request();
        request["preserved"] = json!(["layer_height"]);
        request["source_settings"]["layer_height"] = json!("5");
        assert!(plan_error(&request).contains("safe range"));

        let mut request = bundle_request();
        request["preserved"] = json!(["layer_height"]);
        request["source_settings"]["layer_height"] = json!("0.5");
        request["bundle"]["profile"]["project_settings"]["max_layer_height"] = json!(["0.25"]);
        assert!(plan_error(&request).contains("layer height limits"));
    }

    #[test]
    fn auto_preserves_only_valid_safe_process_intent_in_stable_order() {
        let mut request = bundle_request();
        request["bundle"]["profile"]["project_settings"]["wall_loops"] = json!("3");
        request["bundle"]["profile"]["project_settings"]["brim_width"] = json!("0");
        request["source_settings"]["brim_width"] = json!("8");
        request["source_settings"]["wall_loops"] = json!("4");
        request["source_settings"]["machine_start_gcode"] = json!("INJECTED");
        request["source_settings"]["nozzle_temperature"] = json!("999");
        let plan = build_native_conversion_plan(&request).unwrap();
        assert_eq!(
            plan["preserved"],
            json!(["brim_width", "layer_height", "wall_loops"])
        );
        assert_eq!(plan["profile"]["project_settings"]["wall_loops"], "4");
        assert_eq!(plan["profile"]["project_settings"]["brim_width"], "8");
        assert_eq!(
            plan["profile"]["project_settings"]["machine_start_gcode"],
            SECRET_START
        );
        assert_eq!(
            request["bundle"]["profile"]["project_settings"]["wall_loops"],
            "3"
        );

        request["source_settings"]["wall_loops"] = json!("200");
        request["source_settings"]["brim_width"] = json!("NaN");
        request["source_settings"]["layer_height"] = json!("0.9");
        let filtered = build_native_conversion_plan(&request).unwrap();
        assert_eq!(filtered["preserved"], json!([]));
        assert_eq!(filtered["profile"]["project_settings"]["wall_loops"], "3");

        request["source_settings"]["layer_height"] = json!("0.24");
        request["bundle"]["profile"]["project_settings"]["max_layer_height"] = json!(["0.2"]);
        let bounded = build_native_conversion_plan(&request).unwrap();
        assert_eq!(bounded["preserved"], json!([]));
    }

    #[test]
    fn explicit_empty_or_null_preserved_disables_rust_auto_selection() {
        let mut request = bundle_request();
        for explicit in [json!([]), Value::Null] {
            request["preserved"] = explicit;
            let plan = build_native_conversion_plan(&request).unwrap();
            assert_eq!(plan["preserved"], json!([]));
        }
    }

    #[test]
    fn supports_false_without_support_settings() {
        let mut request = bundle_request();
        request["source_settings"] = json!({"layer_height": "0.2"});
        let plan = build_native_conversion_plan(&request).unwrap();
        assert_eq!(plan["supports"], false);
    }

    // Synthetic Creator 5 bundle: four physical tools, source truncated to
    // the requested filament count. Only identity fields are changed.
    fn c5_request(filament_count: usize) -> Value {
        let mut request = bundle_request();
        request["bundle"]["target"] = json!("c5");
        request["bundle"]["slicer"] = json!("Flash Studio Desktop");
        request["bundle"]["profile"]["name"] = json!("c5");
        request["bundle"]["profile"]["display_name"] = json!("Flashforge Creator 5");
        request["bundle"]["profile"]["printer_model_id"] = json!("Flashforge Creator 5");
        request["bundle"]["profile"]["project_settings"]["printer_model"] =
            json!("Flashforge Creator 5");
        request["filaments"]
            .as_array_mut()
            .unwrap()
            .truncate(filament_count);
        request
    }

    #[test]
    fn c5_missing_support_flags_expand_per_slot_with_four_slot_floor() {
        let plan = build_native_conversion_plan(&c5_request(4)).unwrap();
        assert_eq!(
            plan["profile"]["project_settings"]["filament_is_support"],
            json!(["0", "0", "0", "0"])
        );
        let plan = build_native_conversion_plan(&c5_request(5)).unwrap();
        assert_eq!(
            plan["profile"]["project_settings"]["filament_is_support"],
            json!(["0", "0", "0", "0", "0"])
        );
    }

    #[test]
    fn c5_expands_only_known_zero_default_and_keeps_complete_flags() {
        let mut request = c5_request(4);
        request["bundle"]["profile"]["project_settings"]["filament_is_support"] = json!(["0"]);
        let plan = build_native_conversion_plan(&request).unwrap();
        assert_eq!(
            plan["profile"]["project_settings"]["filament_is_support"],
            json!(["0", "0", "0", "0"])
        );

        let mut request = c5_request(4);
        request["bundle"]["profile"]["project_settings"]["filament_is_support"] =
            json!(["0", "1", "0", "1"]);
        let plan = build_native_conversion_plan(&request).unwrap();
        assert_eq!(
            plan["profile"]["project_settings"]["filament_is_support"],
            json!(["0", "1", "0", "1"])
        );
    }

    #[test]
    fn c5_pads_complete_source_zero_flags_only() {
        let mut settings = json!({"nozzle_diameter":["0.4","0.4","0.4","0.4"],
            "filament_is_support":["0","0"]})
        .as_object()
        .unwrap()
        .clone();
        align_c5_support_flags(&mut settings, 2, 4).unwrap();
        assert_eq!(settings["filament_is_support"], json!(["0", "0", "0", "0"]));
        settings.insert("filament_is_support".into(), json!(["0", "1"]));
        assert!(align_c5_support_flags(&mut settings, 2, 4).is_err());
        settings.insert("filament_is_support".into(), json!(["0", "0"]));
        assert!(align_c5_support_flags(&mut settings, 3, 4).is_err());
    }

    #[test]
    fn c5_refuses_ambiguous_or_malformed_support_flags() {
        let cases = [
            (json!(["0", "1"]), "mismatch 4 material slots"),
            (json!(["1"]), "mismatch 4 material slots"),
            (json!("0"), "type is invalid"),
        ];
        for (flags, expected) in cases {
            let mut request = c5_request(4);
            request["bundle"]["profile"]["project_settings"]["filament_is_support"] = flags;
            assert!(plan_error(&request).contains(expected), "{expected}");
        }
    }

    #[test]
    fn c5_non_flash_studio_profile_is_not_modified() {
        let mut request = c5_request(4);
        request["bundle"]["slicer"] = json!("OrcaSlicer");
        let plan = build_native_conversion_plan(&request).unwrap();
        assert!(plan["profile"]["project_settings"]
            .get("filament_is_support")
            .is_none());
    }

    #[test]
    fn c5_refuses_physical_nozzle_array_that_is_not_four_entries() {
        let mut request = c5_request(4);
        request["bundle"]["profile"]["project_settings"]["nozzle_diameter"] = json!(["0.4"]);
        assert!(plan_error(&request).contains("exactly four physical nozzle"));
    }

    #[test]
    fn unrelated_targets_never_gain_or_rewrite_support_flags() {
        // QIDI is now covered separately by its native per-slot requirement.
        for (target, model) in [("u1", "Snapmaker U1"), ("cc2", "Elegoo Centauri Carbon 2")] {
            let mut request = bundle_request();
            request["bundle"]["target"] = json!(target);
            request["bundle"]["profile"]["name"] = json!(target);
            request["bundle"]["profile"]["display_name"] = json!(model);
            request["bundle"]["profile"]["printer_model_id"] = json!(model);
            request["bundle"]["profile"]["project_settings"]["printer_model"] = json!(model);
            let plan = build_native_conversion_plan(&request).unwrap();
            assert!(
                plan["profile"]["project_settings"]
                    .get("filament_is_support")
                    .is_none(),
                "{target} gained support flags"
            );

            request["bundle"]["profile"]["project_settings"]["filament_is_support"] =
                json!(["0", "1"]);
            let plan = build_native_conversion_plan(&request).unwrap();
            assert_eq!(
                plan["profile"]["project_settings"]["filament_is_support"],
                json!(["0", "1"]),
                "{target} rewrote support flags"
            );
        }
    }
}
