//! Read-only batch output planning. Produces deterministic, unique `.3mf`
//! candidate destinations for explicitly selected sources in an existing output
//! directory. Nothing is created, modified or reserved: a plan is a preview.
//! Actual conversion must independently enforce authorized write roots and
//! atomic exclusive output creation, and must tolerate names taken after planning.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// Maximum number of explicitly selected sources in one plan.
pub const MAX_SOURCES: usize = 200;
/// Maximum target slug length; slugs are ASCII so bytes equal characters.
pub const MAX_SLUG_LEN: usize = 48;
/// Highest numeric disambiguation attempted before reporting no free name.
pub const MAX_DISAMBIGUATION: u32 = 999;
/// Windows limit for one path component, counted in UTF-16 code units.
const MAX_COMPONENT_UNITS: usize = 255;
/// Shown with every plan so a preview is never mistaken for a reservation.
pub const PREVIEW_NOTICE: &str = "Preview only: no file was created, modified or reserved. Conversion must independently enforce authorized roots and exclusive creation.";

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OutputPlanInput {
    /// Explicitly selected .3mf sources; the plan keeps this order.
    pub sources: Vec<PathBuf>,
    /// Existing output directory. It is canonicalized but never scanned.
    pub output_dir: PathBuf,
    /// Short ASCII suffix ([a-zA-Z0-9_-], max 48) added to each source stem.
    pub target_slug: String,
}

/// Typed failure used for both overall input errors and per-source receipts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlanError {
    pub code: &'static str,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OutputPlan {
    pub notice: &'static str,
    pub output_dir: PathBuf,
    pub target_slug: String,
    pub total: usize,
    pub planned: usize,
    pub rejected: usize,
    pub items: Vec<PlanItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlanItem {
    pub index: usize,
    pub source: PathBuf,
    #[serde(flatten)]
    pub outcome: PlanOutcome,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum PlanOutcome {
    Planned {
        destination: PathBuf,
        file_name: String,
        /// 1 is the plain name; higher values were needed to avoid a collision.
        attempt: u32,
    },
    Rejected {
        error: PlanError,
    },
}

fn failure(code: &'static str, message: impl Into<String>) -> PlanError {
    PlanError {
        code,
        message: message.into(),
    }
}

/// Validates the caller-selected target slug: ASCII [a-zA-Z0-9_-], 1 to 48 bytes.
/// The character set excludes path separators and other Windows-invalid characters.
pub fn validate_target_slug(slug: &str) -> Result<(), PlanError> {
    let valid = !slug.is_empty()
        && slug.len() <= MAX_SLUG_LEN
        && slug
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if valid {
        Ok(())
    } else {
        Err(failure(
            "invalid_target_slug",
            format!("Target slug must be 1 to {MAX_SLUG_LEN} characters of [a-zA-Z0-9_-]"),
        ))
    }
}

/// Checks one output file name against Windows component rules. This is a pure
/// string check; the caller still probes the filesystem for existing entries.
pub fn check_output_file_name(name: &str) -> Result<(), PlanError> {
    if name.encode_utf16().count() > MAX_COMPONENT_UNITS {
        return Err(failure(
            "name_too_long",
            format!("Output name exceeds {MAX_COMPONENT_UNITS} UTF-16 units"),
        ));
    }
    let invalid = |reason: &str| failure("invalid_output_name", format!("{name:?} {reason}"));
    if name
        .chars()
        .any(|c| c.is_control() || "<>:\"/\\|?*".contains(c))
    {
        return Err(invalid("contains a character not allowed in Windows names"));
    }
    if name.ends_with('.') || name.ends_with(' ') {
        return Err(invalid("ends with a dot or space"));
    }
    // Windows resolves device names before the first dot, so "aux.dot.3mf" is reserved.
    let base = name.split('.').next().unwrap_or(name);
    let base = base.trim_end_matches(' ').to_ascii_uppercase();
    if is_reserved_device(&base) {
        return Err(invalid("uses a reserved Windows device name"));
    }
    Ok(())
}

/// Conservative: also treats COM0 and LPT0 as reserved.
fn is_reserved_device(base: &str) -> bool {
    matches!(base, "CON" | "PRN" | "AUX" | "NUL")
        || ["COM", "LPT"].iter().any(|prefix| {
            base.strip_prefix(prefix).is_some_and(|suffix| {
                matches!(
                    suffix,
                    "0" | "1"
                        | "2"
                        | "3"
                        | "4"
                        | "5"
                        | "6"
                        | "7"
                        | "8"
                        | "9"
                        | "\u{00b9}"
                        | "\u{00b2}"
                        | "\u{00b3}"
                )
            })
        })
}

fn existing_output_dir(
    path: &Path,
    authorize: &impl Fn(&Path, bool) -> Result<(), PlanError>,
) -> Result<PathBuf, PlanError> {
    authorize(path, false)?;
    let dir = path
        .canonicalize()
        .map_err(|e| failure("invalid_output_dir", e.to_string()))?;
    authorize(&dir, true)?;
    if !dir.is_dir() {
        return Err(failure(
            "invalid_output_dir",
            "Expected an existing output directory",
        ));
    }
    Ok(dir)
}

struct Source {
    canonical: PathBuf,
    stem: String,
}

/// Checks one selected source with bounded metadata reads only. The extension
/// is tested before any I/O so an obviously wrong path costs nothing.
fn inspect_source(
    path: &Path,
    authorize: &impl Fn(&Path, bool) -> Result<(), PlanError>,
) -> Result<Source, PlanError> {
    if !path
        .extension()
        .is_some_and(|x| x.eq_ignore_ascii_case("3mf"))
    {
        return Err(failure("source_wrong_extension", "Expected a .3mf source"));
    }
    authorize(path, false)?;
    let canonical = path.canonicalize().map_err(|e| {
        if e.kind() == ErrorKind::NotFound {
            failure("source_missing", "Source does not exist")
        } else {
            failure("source_unreadable", e.to_string())
        }
    })?;
    authorize(&canonical, true)?;
    if !canonical
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("3mf"))
    {
        return Err(failure(
            "source_wrong_extension",
            "Canonical source must be a .3mf file",
        ));
    }
    let meta = fs::metadata(&canonical).map_err(|e| failure("source_unreadable", e.to_string()))?;
    if !meta.is_file() {
        return Err(failure(
            "source_not_regular_file",
            "Source must be a regular file",
        ));
    }
    let stem = canonical
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or_else(|| failure("invalid_source_name", "Source name is not valid Unicode"))?;
    Ok(Source {
        stem: stem.to_owned(),
        canonical,
    })
}

/// Case-insensitive identity for aliasing and collisions. Windows paths are
/// case-insensitive by default, so this is intentionally conservative.
fn key(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

fn candidate_name(stem: &str, slug: &str, attempt: u32) -> String {
    let suffix = if attempt == 1 {
        format!("-{slug}.3mf")
    } else {
        format!("-{slug}-{attempt}.3mf")
    };
    // The validated ASCII slug and bounded ordinal leave space for a stem.
    // Shorten only the stem, on a Unicode scalar boundary, and recalculate
    // the budget for each collision attempt. The normal name check and
    // filesystem collision probes still apply to every generated candidate.
    let budget = MAX_COMPONENT_UNITS - suffix.encode_utf16().count();
    let mut units = 0;
    let mut end = 0;
    for (offset, ch) in stem.char_indices() {
        units += ch.len_utf16();
        if units > budget {
            break;
        }
        end = offset + ch.len_utf8();
    }
    format!("{}{suffix}", &stem[..end])
}

/// Finds the first free candidate for one source, trying at most
/// `MAX_DISAMBIGUATION` numeric variants. `reserved_sources` blocks aliasing any
/// selected source; `taken` blocks collisions between earlier plan items.
fn plan_one(
    stem: &str,
    slug: &str,
    dir: &Path,
    reserved_sources: &HashSet<String>,
    taken: &mut HashSet<String>,
) -> PlanOutcome {
    for attempt in 1..=MAX_DISAMBIGUATION {
        let file_name = candidate_name(stem, slug, attempt);
        if let Err(error) = check_output_file_name(&file_name) {
            return PlanOutcome::Rejected { error };
        }
        let destination = dir.join(&file_name);
        let destination_key = key(&destination);
        if reserved_sources.contains(&destination_key) || taken.contains(&destination_key) {
            continue;
        }
        match fs::symlink_metadata(&destination) {
            Ok(_) => continue,
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => {
                return PlanOutcome::Rejected {
                    error: failure("output_probe_failed", e.to_string()),
                }
            }
        }
        taken.insert(destination_key);
        return PlanOutcome::Planned {
            destination,
            file_name,
            attempt,
        };
    }
    PlanOutcome::Rejected {
        error: failure(
            "no_free_output_name",
            format!("No free name in {MAX_DISAMBIGUATION} attempts"),
        ),
    }
}

/// Plans one candidate per selected source, in input order. Overall problems
/// (slug, list size, output directory) are `Err`; per-source problems become
/// `Rejected` receipts so the rest of the batch still gets a plan.
pub fn plan_outputs(input: &OutputPlanInput) -> Result<OutputPlan, PlanError> {
    plan_outputs_checked(input, &|_, _| Ok(()), &|_, _| Ok(()))
}

/// Check each requested path before filesystem access and its canonical
/// resolution before metadata or destination-name probes. The boolean is true
/// for the canonical path. Checks are snapshots, not a race-proof sandbox.
pub fn plan_outputs_checked(
    input: &OutputPlanInput,
    authorize_source: &impl Fn(&Path, bool) -> Result<(), PlanError>,
    authorize_output: &impl Fn(&Path, bool) -> Result<(), PlanError>,
) -> Result<OutputPlan, PlanError> {
    validate_target_slug(&input.target_slug)?;
    if input.sources.is_empty() || input.sources.len() > MAX_SOURCES {
        return Err(failure(
            "invalid_source_list",
            format!("Expected 1 to {MAX_SOURCES} sources"),
        ));
    }
    let output_dir = existing_output_dir(&input.output_dir, authorize_output)?;
    let inspected: Vec<Result<Source, PlanError>> = input
        .sources
        .iter()
        .map(|p| inspect_source(p, authorize_source))
        .collect();

    // Reserve every valid source identity before planning, so no output may alias
    // a selected source even when that source appears later in the list.
    let reserved_sources: HashSet<String> = inspected
        .iter()
        .filter_map(|r| r.as_ref().ok())
        .map(|s| key(&s.canonical))
        .collect();

    let mut first_seen: HashMap<String, usize> = HashMap::new();
    let mut taken: HashSet<String> = HashSet::new();
    let mut items = Vec::with_capacity(input.sources.len());
    for (index, (path, source)) in input.sources.iter().zip(inspected).enumerate() {
        let outcome = match source {
            Err(error) => PlanOutcome::Rejected { error },
            Ok(source) => match first_seen.get(&key(&source.canonical)) {
                Some(previous) => PlanOutcome::Rejected {
                    error: failure(
                        "duplicate_source",
                        format!("Same source as item {previous}"),
                    ),
                },
                None => {
                    first_seen.insert(key(&source.canonical), index);
                    plan_one(
                        &source.stem,
                        &input.target_slug,
                        &output_dir,
                        &reserved_sources,
                        &mut taken,
                    )
                }
            },
        };
        items.push(PlanItem {
            index,
            source: path.clone(),
            outcome,
        });
    }
    let planned = items
        .iter()
        .filter(|item| matches!(item.outcome, PlanOutcome::Planned { .. }))
        .count();
    Ok(OutputPlan {
        notice: PREVIEW_NOTICE,
        output_dir,
        target_slug: input.target_slug.clone(),
        total: items.len(),
        planned,
        rejected: items.len() - planned,
        items,
    })
}
