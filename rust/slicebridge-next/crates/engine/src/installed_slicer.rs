//! Associate a selected, validated OEM catalog with its installed application.
//! Layout facts come from SliceBridge native/presets/{options,manufacturers}.go.
//! This is read-only path evidence, not PE/signature validation, launch authority,
//! conversion compatibility, or a second vendor adapter.
use serde::Serialize;
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

#[derive(Debug, PartialEq, Eq)]
pub struct AssociationError {
    pub code: &'static str,
    pub message: String,
}

fn err(code: &'static str, message: impl Into<String>) -> AssociationError {
    AssociationError {
        code,
        message: message.into(),
    }
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct InstalledSlicer {
    pub slicer_id: &'static str,
    pub display_name: &'static str,
    pub installation_root: PathBuf,
    pub manifest: PathBuf,
    pub executable: PathBuf,
    pub source_only: bool,
    pub evidence: &'static str,
    pub executable_readiness: &'static str,
}

struct Layout {
    id: &'static str,
    name: &'static str,
    folders: &'static [&'static [&'static str]],
    exes: &'static [&'static str],
    source_only: bool,
}

// Known installation aliases are data only; all brands share the same resolver.
// Do not infer an executable from a manifest's vendor name: Orca may ship many.
const LAYOUTS: &[Layout] = &[
    Layout {
        id: "orca-slicer",
        name: "OrcaSlicer",
        folders: &[&["OrcaSlicer"]],
        exes: &["orca-slicer.exe"],
        source_only: false,
    },
    Layout {
        id: "snapmaker-orca",
        name: "Snapmaker Orca",
        folders: &[&["Snapmaker_Orca"]],
        exes: &["snapmaker-orca.exe"],
        source_only: false,
    },
    Layout {
        id: "flash-studio",
        name: "Flash Studio Desktop",
        folders: &[&["Flashforge", "Flash Studio Desktop"]],
        exes: &["flash studio.exe"],
        source_only: false,
    },
    Layout {
        id: "elegoo-slicer",
        name: "ElegooSlicer",
        folders: &[&["ElegooSlicer"]],
        exes: &["elegoo-slicer.exe"],
        source_only: false,
    },
    Layout {
        id: "qidi-studio",
        name: "QIDIStudio",
        folders: &[&["QIDIStudio"]],
        exes: &["qidi-studio.exe", "QIDIStudio.exe"],
        source_only: false,
    },
    Layout {
        id: "creality-print",
        name: "Creality Print",
        folders: &[
            &["Creality", "Creality Print 7.0"],
            &["Creality", "Creality Print"],
            &["Creality", "CrealityPrint"],
            &["CrealityPrint"],
            &["Creality Print"],
        ],
        exes: &["CrealityPrint.exe"],
        source_only: false,
    },
    Layout {
        id: "anycubic-slicer-next",
        name: "Anycubic Slicer Next",
        folders: &[
            &["AnycubicSlicerNext"],
            &["Anycubic Slicer Next"],
            &["Anycubic", "Anycubic Slicer Next"],
        ],
        exes: &["AnycubicSlicerNext.exe", "Anycubic Slicer Next.exe"],
        source_only: false,
    },
    Layout {
        id: "bambu-studio",
        name: "Bambu Studio",
        folders: &[&["Bambu Studio"]],
        exes: &["bambu-studio.exe"],
        source_only: true,
    },
];

/// Local, known installation bases. Never search a drive recursively or use a
/// caller-supplied executable. The registry must separately enforce read scope.
pub fn windows_installation_bases() -> Vec<PathBuf> {
    let mut bases = BTreeSet::new();
    for key in ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"] {
        if let Some(path) = std::env::var_os(key).map(PathBuf::from) {
            if path.is_absolute() {
                bases.insert(path);
            }
        }
    }
    if let Some(path) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
        if path.is_absolute() {
            bases.insert(path.join("Programs"));
        }
    }
    bases.into_iter().collect()
}

fn named(path: &Path, expected: &str) -> bool {
    path.file_name()
        .is_some_and(|part| part.eq_ignore_ascii_case(expected))
}

fn matches_folder(relative: &Path, expected: &[&str]) -> bool {
    let parts: Vec<_> = relative.components().collect();
    parts.len() == expected.len()
        && parts
            .iter()
            .zip(expected)
            .all(|(part, expected)| part.as_os_str().eq_ignore_ascii_case(expected))
}

/// The caller first validates the catalog with the shared profiles_catalog
/// command and applies its read scope. bases must be trusted host installation
/// bases, not arbitrary UI paths. This function returns an association only:
/// use the existing open-plan validator and an explicit local user action for
/// any eventual launch. It performs no process creation.
pub fn associate(
    validated_manifest: &Path,
    bases: &[PathBuf],
) -> Result<InstalledSlicer, AssociationError> {
    let manifest = validated_manifest
        .canonicalize()
        .map_err(|e| err("invalid_manifest", e.to_string()))?;
    if !manifest.is_file()
        || !manifest
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("json"))
    {
        return Err(err(
            "invalid_manifest",
            "Expected a validated manifest JSON file",
        ));
    }
    let profiles = manifest
        .parent()
        .filter(|p| named(p, "profiles"))
        .ok_or_else(|| {
            err(
                "unknown_installation",
                "Manifest is not directly under resources/profiles",
            )
        })?;
    let resources = profiles
        .parent()
        .filter(|p| named(p, "resources"))
        .ok_or_else(|| {
            err(
                "unknown_installation",
                "Manifest is not directly under resources/profiles",
            )
        })?;
    let install = resources
        .parent()
        .ok_or_else(|| err("unknown_installation", "Missing installation directory"))?;
    let canonical_bases: BTreeSet<_> = bases
        .iter()
        .filter(|base| base.is_absolute())
        .filter_map(|base| base.canonicalize().ok())
        .filter(|base| base.is_dir())
        .collect();
    let mut layouts = Vec::new();
    for layout in LAYOUTS {
        if canonical_bases.iter().any(|base| {
            install.strip_prefix(base).ok().is_some_and(|relative| {
                layout
                    .folders
                    .iter()
                    .any(|folder| matches_folder(relative, folder))
            })
        }) {
            layouts.push(layout);
        }
    }
    let layout = match layouts.as_slice() {
        [layout] => *layout,
        [] => {
            return Err(err(
                "unknown_installation",
                "No known application layout for this installed catalog",
            ))
        }
        _ => {
            return Err(err(
                "ambiguous_installation",
                "Multiple application layouts matched",
            ))
        }
    };
    let mut candidates = BTreeSet::new();
    for filename in layout.exes {
        let expected = install.join(filename);
        let metadata = match fs::symlink_metadata(&expected) {
            Ok(metadata) => metadata,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(err("executable_unavailable", e.to_string())),
        };
        if !metadata.is_file() || metadata.file_type().is_symlink() {
            return Err(err(
                "invalid_executable_path",
                "Known executable path is not a regular file",
            ));
        }
        let actual = expected
            .canonicalize()
            .map_err(|e| err("executable_unavailable", e.to_string()))?;
        // An alias must not redirect to another application or filename.
        if actual.parent() != Some(install) || !named(&actual, filename) || !actual.is_file() {
            return Err(err(
                "invalid_executable_path",
                "Executable resolved outside its exact application layout",
            ));
        }
        candidates.insert(actual);
    }
    let executable = match candidates.len() {
        0 => {
            return Err(err(
                "executable_missing",
                "Installed profile root has no known application executable",
            ))
        }
        1 => candidates.into_iter().next().unwrap(),
        _ => {
            return Err(err(
                "ambiguous_executable",
                "More than one known executable exists; choose explicitly",
            ))
        }
    };
    Ok(InstalledSlicer {
        slicer_id: layout.id,
        display_name: layout.name,
        installation_root: install.to_path_buf(),
        manifest,
        executable,
        source_only: layout.source_only,
        evidence: "known_installation_layout",
        executable_readiness: "not_validated",
    })
}
