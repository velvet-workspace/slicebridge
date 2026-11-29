//! Read-only selection of batch sources. The caller still owns root authorization.
//! Path checks are not a race-proof filesystem sandbox.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs::{self, Metadata},
    path::{Component, Path, PathBuf},
};

pub const MAX_SELECTIONS: usize = 200;
pub const MAX_SOURCES: usize = 200;
pub const MAX_DIRECTORY_ENTRIES: usize = 512;
pub const MAX_SCANNED_ENTRIES: usize = 4096;
const MAX_PATH_COMPONENTS: usize = 128;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IntakeInput {
    pub selections: Vec<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IntakeStatus {
    Accepted,
    Duplicate,
    Unsupported,
    Missing,
    ReparsePoint,
    InvalidPath,
    LimitExceeded,
    IoError,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct IntakeItem {
    pub selection: PathBuf,
    pub candidate: PathBuf,
    pub status: IntakeStatus,
    pub canonical_path: Option<PathBuf>,
    pub detail: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct IntakeResult {
    pub items: Vec<IntakeItem>,
    pub accepted_count: usize,
}

#[derive(Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IntakeError {
    InvalidSelectionCount,
}

type Rejection = (IntakeStatus, String);

fn is_reparse(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

fn io_rejection(error: std::io::Error) -> Rejection {
    let status = if error.kind() == std::io::ErrorKind::NotFound {
        IntakeStatus::Missing
    } else {
        IntakeStatus::IoError
    };
    (status, error.to_string())
}

fn checked_metadata(path: &Path) -> Result<Metadata, Rejection> {
    let invalid = || {
        (
        IntakeStatus::InvalidPath,
        "Expected an explicit absolute drive path with no parent traversal or alternate streams".into(),
    )
    };
    if !path.is_absolute() || path.components().count() > MAX_PATH_COMPONENTS {
        return Err(invalid());
    }
    #[cfg(windows)]
    if !matches!(
        path.components().next(),
        Some(Component::Prefix(prefix))
            if matches!(prefix.kind(), std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_))
    ) {
        return Err(invalid());
    }

    let mut prefix = PathBuf::new();
    let mut final_metadata = None;
    for component in path.components() {
        match component {
            Component::ParentDir | Component::CurDir => return Err(invalid()),
            Component::Normal(name) if name.to_string_lossy().contains(':') => {
                return Err(invalid());
            }
            _ => {}
        }
        prefix.push(component.as_os_str());
        if matches!(component, Component::Prefix(_)) {
            continue;
        }
        let metadata = fs::symlink_metadata(&prefix).map_err(io_rejection)?;
        if is_reparse(&metadata) {
            return Err((
                IntakeStatus::ReparsePoint,
                "Reparse traversal is not supported".into(),
            ));
        }
        final_metadata = Some(metadata);
    }
    final_metadata.ok_or_else(invalid)
}

fn item(
    selection: &Path,
    candidate: &Path,
    status: IntakeStatus,
    canonical_path: Option<PathBuf>,
    detail: Option<String>,
) -> IntakeItem {
    IntakeItem {
        selection: selection.to_path_buf(),
        candidate: candidate.to_path_buf(),
        status,
        canonical_path,
        detail,
    }
}

fn reject(selection: &Path, candidate: &Path, error: Rejection) -> IntakeItem {
    item(selection, candidate, error.0, None, Some(error.1))
}

fn collect_file(
    selection: &Path,
    candidate: &Path,
    metadata: Metadata,
    seen: &mut HashSet<PathBuf>,
) -> IntakeItem {
    if !metadata.is_file()
        || !candidate
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("3mf"))
    {
        return reject(
            selection,
            candidate,
            (
                IntakeStatus::Unsupported,
                "Only regular .3mf files are accepted".into(),
            ),
        );
    }
    let canonical = match fs::canonicalize(candidate) {
        Ok(path) => path,
        Err(error) => return reject(selection, candidate, io_rejection(error)),
    };
    if seen.contains(&canonical) {
        return item(
            selection,
            candidate,
            IntakeStatus::Duplicate,
            Some(canonical),
            None,
        );
    }
    if seen.len() >= MAX_SOURCES {
        return reject(
            selection,
            candidate,
            (
                IntakeStatus::LimitExceeded,
                "Batch source limit reached".into(),
            ),
        );
    }
    seen.insert(canonical.clone());
    item(
        selection,
        candidate,
        IntakeStatus::Accepted,
        Some(canonical),
        None,
    )
}

fn directory_entries(path: &Path, remaining: &mut usize) -> Result<Vec<PathBuf>, Rejection> {
    if *remaining == 0 {
        return Err((
            IntakeStatus::LimitExceeded,
            "Total directory scan limit reached".into(),
        ));
    }
    let mut entries = Vec::new();
    for entry in fs::read_dir(path).map_err(io_rejection)? {
        if *remaining == 0 {
            return Err((
                IntakeStatus::LimitExceeded,
                "Total directory scan limit reached".into(),
            ));
        }
        *remaining -= 1;
        if entries.len() == MAX_DIRECTORY_ENTRIES {
            return Err((
                IntakeStatus::LimitExceeded,
                "Directory entry limit reached; no partial selection".into(),
            ));
        }
        entries.push(entry.map_err(io_rejection)?.path());
    }
    entries.sort();
    Ok(entries)
}

/// Preserve explicit selection order and sort children within each selected directory.
/// Never descend into child directories, write source files, or silently truncate a folder.
/// A canonical-path duplicate is not a claim of physical hard-link identity.
pub fn collect_sources(input: IntakeInput) -> Result<IntakeResult, IntakeError> {
    if input.selections.is_empty() || input.selections.len() > MAX_SELECTIONS {
        return Err(IntakeError::InvalidSelectionCount);
    }
    let mut seen = HashSet::new();
    let mut items = Vec::new();
    let mut remaining = MAX_SCANNED_ENTRIES;
    for selection in input.selections {
        match checked_metadata(&selection) {
            Err(error) => items.push(reject(&selection, &selection, error)),
            Ok(metadata) if metadata.is_dir() => {
                match directory_entries(&selection, &mut remaining) {
                    Err(error) => items.push(reject(&selection, &selection, error)),
                    Ok(entries) if entries.is_empty() => items.push(reject(
                        &selection,
                        &selection,
                        (IntakeStatus::Unsupported, "Directory is empty".into()),
                    )),
                    Ok(entries) => {
                        for candidate in entries {
                            let receipt = match checked_metadata(&candidate) {
                                Ok(metadata) => {
                                    collect_file(&selection, &candidate, metadata, &mut seen)
                                }
                                Err(error) => reject(&selection, &candidate, error),
                            };
                            items.push(receipt);
                        }
                    }
                }
            }
            Ok(metadata) => items.push(collect_file(&selection, &selection, metadata, &mut seen)),
        }
    }
    Ok(IntakeResult {
        accepted_count: seen.len(),
        items,
    })
}
