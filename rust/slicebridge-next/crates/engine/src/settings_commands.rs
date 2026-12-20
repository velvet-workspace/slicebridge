//! Registry adapter for an explicit versioned preferences file.
use super::{decode, error, preferences, CommandError, Context};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct LoadInput {
    /// Explicit JSON preferences file in an existing authorized directory.
    path: PathBuf,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct SaveInput {
    /// Explicit JSON preferences file; valid V1 files may be replaced.
    path: PathBuf,
    locale: preferences::Locale,
    /// Omit or use null to clear the saved directory.
    last_open_directory: Option<PathBuf>,
    /// Omit or use null to clear the saved directory.
    last_save_directory: Option<PathBuf>,
}

fn settings_error(e: preferences::PreferencesError) -> CommandError {
    use preferences::PreferencesError::*;
    let code = match &e {
        Malformed(_) => "settings_malformed",
        UnsupportedVersion(_) => "settings_version_unsupported",
        TooLarge { .. } => "settings_too_large",
        Readback => "settings_readback_failed",
        Io { .. } => "settings_io",
        Encode(_) => "settings_encode",
    };
    error(code, e.to_string())
}

fn reserved_name(name: &str) -> bool {
    let first = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    matches!(
        first.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].iter().any(|prefix| {
        first.strip_prefix(*prefix).is_some_and(|s| {
            matches!(
                s,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    })
}

fn is_link_or_reparse(metadata: &fs::Metadata) -> bool {
    if metadata.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    false
}

/// Parent must exist. Save reads the existing document and verifies readback,
/// so both configured roots must authorize its directory.
fn settings_path(ctx: &Context, path: &Path, write: bool) -> Result<(PathBuf, bool), CommandError> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| error("invalid_settings_path", "Expected a JSON file name"))?;
    if name.contains(':')
        || name.ends_with(' ')
        || name.ends_with('.')
        || reserved_name(name)
        || !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
    {
        return Err(error(
            "invalid_settings_path",
            "Expected a normal .json file",
        ));
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .canonicalize()
        .map_err(|e| error("invalid_settings_path", e.to_string()))?;
    if !parent.is_dir() {
        return Err(error(
            "invalid_settings_path",
            "Expected an existing directory",
        ));
    }
    if ctx
        .read_root
        .as_ref()
        .is_some_and(|root| !parent.starts_with(root))
    {
        return Err(error(
            "outside_read_root",
            "Settings are outside the automation read root",
        ));
    }
    if write
        && ctx
            .write_root
            .as_ref()
            .is_some_and(|root| !parent.starts_with(root))
    {
        return Err(error(
            "outside_write_root",
            "Settings are outside the automation write root",
        ));
    }
    let resolved = parent.join(name);
    match fs::symlink_metadata(&resolved) {
        Ok(metadata) if metadata.is_file() && !is_link_or_reparse(&metadata) => {
            Ok((resolved, true))
        }
        Ok(_) => Err(error(
            "invalid_settings_path",
            "Expected a regular, non-reparse file",
        )),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok((resolved, false)),
        Err(e) => Err(error("settings_io", e.to_string())),
    }
}

fn result(path: &Path, exists: bool, prefs: &preferences::Preferences) -> Value {
    json!({
        "path": path,
        "exists": exists,
        "schema_version": preferences::SCHEMA_VERSION,
        "locale": prefs.locale,
        "direction": if prefs.is_rtl() { "rtl" } else { "ltr" },
        "last_open_directory": prefs.last_open_directory,
        "last_save_directory": prefs.last_save_directory
    })
}

pub(super) fn load(ctx: &Context, value: Value) -> Result<Value, CommandError> {
    let input: LoadInput = decode(value)?;
    let (path, exists) = settings_path(ctx, &input.path, false)?;
    let prefs = preferences::load(&path).map_err(settings_error)?;
    Ok(result(&path, exists, &prefs))
}

pub(super) fn save(ctx: &Context, value: Value) -> Result<Value, CommandError> {
    let input: SaveInput = decode(value)?;
    let (path, _) = settings_path(ctx, &input.path, true)?;
    let prefs = preferences::Preferences {
        locale: input.locale,
        last_open_directory: input.last_open_directory,
        last_save_directory: input.last_save_directory,
    };
    preferences::save(&path, &prefs).map_err(settings_error)?;
    Ok(result(&path, true, &prefs))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_special_names_are_refused_before_access() {
        for name in [
            "NUL.json",
            "con.any.json",
            "COM1.json",
            "LPT².json",
            "AUX .json",
            "a.json:stream",
        ] {
            assert_eq!(
                settings_path(&Context::local(), Path::new(name), false)
                    .unwrap_err()
                    .code,
                "invalid_settings_path"
            );
        }
    }
}
