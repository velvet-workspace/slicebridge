//! Conservative compatibility checks for resolver receipts. A positive result
//! proves only the selected OEM's explicit declarations, not conversion safety,
//! tool mapping, slicing, or successful import.
use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    DeclaredMatch,
    Mismatch,
    Unknown,
    NoDeclaredRestriction,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Check {
    pub field: &'static str,
    pub status: Status,
    pub evidence: String,
}

#[derive(Debug, Serialize)]
pub struct CompatibilityReport {
    pub status: Status,
    pub checks: Vec<Check>,
    pub conversion_readiness: &'static str,
}

fn check(field: &'static str, status: Status, evidence: impl Into<String>) -> Check {
    Check {
        field,
        status,
        evidence: evidence.into(),
    }
}

fn required_str<'a>(value: &'a Value, key: &str) -> Result<&'a str, String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| format!("Missing or malformed resolver receipt field {key}"))
}

fn profile<'a>(receipt: &'a Value, category: &str) -> Result<(&'a str, &'a Value), String> {
    if required_str(receipt, "category")? != category {
        return Err(format!("Expected a {category} resolver receipt"));
    }
    let name = required_str(receipt, "name")?;
    let profile = receipt
        .get("profile")
        .filter(|v| v.is_object())
        .ok_or_else(|| format!("Missing resolved {category} profile"))?;
    if required_str(profile, "name")? != name || required_str(profile, "type")? != category {
        return Err(format!(
            "Resolved {category} profile identity does not match its receipt"
        ));
    }
    Ok((name, profile))
}

fn as_nozzle(v: &Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_str()?.parse().ok())
        .filter(|n| n.is_finite() && *n > 0.0)
}

fn nozzle(machine: &Value, requested: f64) -> Check {
    let field = "machine.nozzle_diameter";
    let value = machine.get("nozzle_diameter");
    let diameter = match value {
        Some(Value::Array(items)) if !items.is_empty() => {
            let first = as_nozzle(&items[0]);
            first.filter(|diameter| {
                items
                    .iter()
                    .all(|v| as_nozzle(v).is_some_and(|n| (n - diameter).abs() <= 1e-9))
            })
        }
        Some(v) if !v.is_array() => as_nozzle(v),
        _ => None,
    };
    match diameter {
        None => check(
            field,
            Status::Unknown,
            "No unambiguous uniform nozzle diameter declared",
        ),
        Some(n) if (n - requested).abs() <= 1e-9 => check(
            field,
            Status::DeclaredMatch,
            format!("Declared {n} mm matches requested {requested} mm"),
        ),
        Some(n) => check(
            field,
            Status::Mismatch,
            format!("Declared {n} mm differs from requested {requested} mm"),
        ),
    }
}

fn membership(
    profile: &Value,
    field: &'static str,
    key: &str,
    condition: &str,
    expected: &str,
    optional: bool,
) -> Check {
    match profile.get(condition) {
        None => {}
        Some(Value::String(s)) if s.trim().is_empty() => {}
        _ => {
            return check(
                field,
                Status::Unknown,
                format!("{condition} is nonempty or malformed; expression semantics not evaluated"),
            )
        }
    }
    let items = match profile.get(key) {
        Some(Value::Array(items)) => items.as_slice(),
        None if optional => &[],
        _ => {
            return check(
                field,
                Status::Unknown,
                format!("{key} missing or not a list"),
            )
        }
    };
    if items.is_empty() {
        return if optional {
            check(
                field,
                Status::NoDeclaredRestriction,
                format!("No explicit {key} restriction declared"),
            )
        } else {
            check(
                field,
                Status::Unknown,
                format!("No explicit {key} entries; no positive match inferred"),
            )
        };
    }
    if items
        .iter()
        .any(|v| v.as_str().is_none_or(|s| s.trim().is_empty()))
    {
        return check(
            field,
            Status::Unknown,
            format!("{key} contains malformed entries"),
        );
    }
    if items.iter().any(|v| v.as_str() == Some(expected)) {
        check(
            field,
            Status::DeclaredMatch,
            format!("{key} explicitly includes {expected}"),
        )
    } else {
        check(
            field,
            Status::Mismatch,
            format!("{key} does not include {expected}"),
        )
    }
}

// Evaluate the exact installed Flash Studio condition seen on the Creator 5
// and Creator 5 Pro system material leaves. Unknown expressions still fail closed.
// A true condition does not replace explicit printer membership.
fn filament_printer_membership(
    vendor: &str,
    machine_name: &str,
    machine: &Value,
    filament: &Value,
) -> Check {
    const CONDITION: &str = r#"not ((printer_model == "Flashforge Creator 5" or printer_model == "Flashforge Creator 5 Pro") and printer_variant == "0.25")"#;
    if vendor == "Flashforge"
        && filament["compatible_printers_condition"].as_str() == Some(CONDITION)
        && matches!(
            machine["printer_model"].as_str(),
            Some("Flashforge Creator 5" | "Flashforge Creator 5 Pro")
        )
    {
        match machine["printer_variant"].as_str() {
            Some("0.25") => {
                return check(
                    "filament.compatible_printers",
                    Status::Mismatch,
                    "Installed Flash Studio condition excludes Creator 5 / 5 Pro 0.25 mm",
                )
            }
            Some("0.4") => {
                let mut resolved = filament.clone();
                resolved["compatible_printers_condition"] = Value::String(String::new());
                let mut result = membership(
                    &resolved,
                    "filament.compatible_printers",
                    "compatible_printers",
                    "compatible_printers_condition",
                    machine_name,
                    false,
                );
                result
                    .evidence
                    .push_str("; installed condition permits 0.4 mm");
                return result;
            }
            _ => {}
        }
    }
    membership(
        filament,
        "filament.compatible_printers",
        "compatible_printers",
        "compatible_printers_condition",
        machine_name,
        false,
    )
}

/// Use only fresh resolver receipts produced by the engine in a trusted Context.
/// Do not treat user-supplied JSON as proof of vendor provenance.
pub fn evaluate(
    machine: &Value,
    process: &Value,
    filament: &Value,
    requested_nozzle_mm: f64,
) -> Result<CompatibilityReport, String> {
    if !requested_nozzle_mm.is_finite() || requested_nozzle_mm <= 0.0 {
        return Err("Requested nozzle must be a finite positive diameter in millimeters".into());
    }
    let (machine_name, machine_profile) = profile(machine, "machine")?;
    let (process_name, process_profile) = profile(process, "process")?;
    let (_, filament_profile) = profile(filament, "filament")?;
    for key in ["vendor", "vendor_version", "manifest"] {
        let expected = required_str(machine, key)?;
        if required_str(process, key)? != expected || required_str(filament, key)? != expected {
            return Err(format!(
                "Resolver receipts differ in {key}; cross-catalog compatibility not evaluated"
            ));
        }
    }
    let checks = vec![
        nozzle(machine_profile, requested_nozzle_mm),
        membership(
            process_profile,
            "process.compatible_printers",
            "compatible_printers",
            "compatible_printers_condition",
            machine_name,
            false,
        ),
        filament_printer_membership(
            required_str(machine, "vendor")?,
            machine_name,
            machine_profile,
            filament_profile,
        ),
        membership(
            filament_profile,
            "filament.compatible_prints",
            "compatible_prints",
            "compatible_prints_condition",
            process_name,
            true,
        ),
    ];
    let status = if checks.iter().any(|c| c.status == Status::Mismatch) {
        Status::Mismatch
    } else if checks.iter().any(|c| c.status == Status::Unknown) {
        Status::Unknown
    } else {
        Status::DeclaredMatch
    };
    Ok(CompatibilityReport {
        status,
        checks,
        conversion_readiness: "not_validated",
    })
}

#[cfg(test)]
mod flash_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn exact_flash_condition_requires_explicit_membership_and_matching_variant() {
        let name = "Flashforge Creator 5 0.4 nozzle";
        let mut machine = json!({"printer_model":"Flashforge Creator 5","printer_variant":"0.4"});
        let mut filament = json!({"compatible_printers":[name],
            "compatible_printers_condition":r#"not ((printer_model == "Flashforge Creator 5" or printer_model == "Flashforge Creator 5 Pro") and printer_variant == "0.25")"#});
        let evaluate =
            |m: &Value, f: &Value| filament_printer_membership("Flashforge", name, m, f).status;
        assert_eq!(evaluate(&machine, &filament), Status::DeclaredMatch);
        machine["printer_variant"] = json!("0.25");
        assert_eq!(evaluate(&machine, &filament), Status::Mismatch);
        machine["printer_variant"] = json!("0.4");
        filament["compatible_printers"] = json!(["different"]);
        assert_eq!(evaluate(&machine, &filament), Status::Mismatch);
        filament["compatible_printers"] = json!([name]);
        filament["compatible_printers_condition"] = json!("unrecognized condition");
        assert_eq!(evaluate(&machine, &filament), Status::Unknown);
    }
}
