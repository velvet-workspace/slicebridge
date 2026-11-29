//! Versioned local user preferences (V1): locale and last-used directories.
//! The file is user data, kept outside source control. Only schema version 1
//! exists, so no migrations are defined. Malformed, unknown and newer files are
//! refused and never rewritten. Last writer wins; there is no cross-process lock.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::ffi::OsStr;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

/// On-disk schema version this build reads and writes.
pub const SCHEMA_VERSION: u32 = 1;
/// Largest preferences file that will be read.
pub const MAX_FILE_BYTES: u64 = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Locale {
    #[default]
    En,
    He,
}

impl Locale {
    /// Right-to-left layout follows from the locale; it is not stored separately.
    pub fn is_rtl(self) -> bool {
        matches!(self, Locale::He)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Preferences {
    pub locale: Locale,
    pub last_open_directory: Option<PathBuf>,
    pub last_save_directory: Option<PathBuf>,
}

impl Preferences {
    pub fn is_rtl(&self) -> bool {
        self.locale.is_rtl()
    }
}

#[derive(Debug)]
pub enum PreferencesError {
    Io { path: PathBuf, source: io::Error },
    Malformed(String),
    UnsupportedVersion(u32),
    TooLarge { limit: u64 },
    Encode(String),
    Readback,
}

impl fmt::Display for PreferencesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, source } => write!(f, "{}: {source}", path.display()),
            Self::Malformed(reason) => write!(f, "malformed preferences: {reason}"),
            Self::UnsupportedVersion(found) => write!(
                f,
                "preferences schema version {found} is not supported (this build reads {SCHEMA_VERSION})"
            ),
            Self::TooLarge { limit } => write!(f, "preferences file is larger than {limit} bytes"),
            Self::Encode(reason) => write!(f, "cannot encode preferences: {reason}"),
            Self::Readback => write!(f, "replaced preferences file did not read back as written"),
        }
    }
}

impl std::error::Error for PreferencesError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

/// On-disk shape of schema version 1. Unknown fields are refused.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Document {
    schema_version: u32,
    #[serde(default)]
    locale: Locale,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_open_directory: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_save_directory: Option<PathBuf>,
}

/// Only the version is read before the rest, so a newer file is reported as
/// unsupported rather than as malformed.
#[derive(Deserialize)]
struct Header {
    schema_version: Option<u32>,
}

/// JSON Schema for the V1 document, for documentation and registry use.
pub fn json_schema() -> schemars::Schema {
    schemars::schema_for!(Document)
}

pub fn parse(text: &str) -> Result<Preferences, PreferencesError> {
    if text.len() as u64 > MAX_FILE_BYTES {
        return Err(PreferencesError::TooLarge {
            limit: MAX_FILE_BYTES,
        });
    }
    let header: Header = serde_json::from_str(text).map_err(malformed)?;
    match header.schema_version {
        Some(SCHEMA_VERSION) => {}
        Some(found) => return Err(PreferencesError::UnsupportedVersion(found)),
        None => return Err(PreferencesError::Malformed("missing schema_version".into())),
    }
    let doc: Document = serde_json::from_str(text).map_err(malformed)?;
    Ok(Preferences {
        locale: doc.locale,
        last_open_directory: doc.last_open_directory,
        last_save_directory: doc.last_save_directory,
    })
}

/// A missing file yields the defaults. Any other problem is an error.
pub fn load(path: &Path) -> Result<Preferences, PreferencesError> {
    match read_bounded(path)? {
        Some(text) => parse(&text),
        None => Ok(Preferences::default()),
    }
}

/// Writes through a same-directory temporary file and renames it over `path`,
/// then reads the result back. An existing file must be valid V1 or the save is refused.
pub fn save(path: &Path, prefs: &Preferences) -> Result<(), PreferencesError> {
    if let Some(text) = read_bounded(path)? {
        parse(&text)?;
    }
    let mut bytes = serde_json::to_vec_pretty(&to_document(prefs))
        .map_err(|e| PreferencesError::Encode(e.to_string()))?;
    bytes.push(b'\n');
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(PreferencesError::TooLarge {
            limit: MAX_FILE_BYTES,
        });
    }

    let name = path.file_name().ok_or_else(|| {
        io_error(
            path,
            io::Error::new(io::ErrorKind::InvalidInput, "path has no file name"),
        )
    })?;
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(dir).map_err(|e| io_error(dir, e))?;

    let (temp_path, file) = create_temp(dir, name).map_err(|e| io_error(dir, e))?;
    let temp = TempFile(Some(temp_path.clone()));
    write_synced(file, &bytes).map_err(|e| io_error(&temp_path, e))?;
    fs::rename(&temp_path, path).map_err(|e| io_error(path, e))?;
    temp.disarm();

    let stored = read_bounded(path)?.ok_or(PreferencesError::Readback)?;
    if parse(&stored)? != *prefs {
        return Err(PreferencesError::Readback);
    }
    Ok(())
}

fn to_document(prefs: &Preferences) -> Document {
    Document {
        schema_version: SCHEMA_VERSION,
        locale: prefs.locale,
        last_open_directory: prefs.last_open_directory.clone(),
        last_save_directory: prefs.last_save_directory.clone(),
    }
}

fn malformed(e: serde_json::Error) -> PreferencesError {
    PreferencesError::Malformed(e.to_string())
}

fn io_error(path: &Path, source: io::Error) -> PreferencesError {
    PreferencesError::Io {
        path: path.to_path_buf(),
        source,
    }
}

/// `Ok(None)` when the file does not exist.
fn read_bounded(path: &Path) -> Result<Option<String>, PreferencesError> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io_error(path, e)),
    };
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| io_error(path, e))?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(PreferencesError::TooLarge {
            limit: MAX_FILE_BYTES,
        });
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| PreferencesError::Malformed("file is not UTF-8".into()))
}

/// Creates a new file in `dir` with a name no other file uses.
fn create_temp(dir: &Path, name: &OsStr) -> io::Result<(PathBuf, File)> {
    for attempt in 0..100u32 {
        // Keep the temporary component short even for a maximum-length destination.
        let temp_name = format!(".slicecraft-prefs-{}-{attempt}.tmp", std::process::id());
        if OsStr::new(&temp_name).eq_ignore_ascii_case(name) {
            continue;
        }
        let candidate = dir.join(temp_name);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => return Ok((candidate, file)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "no free temporary file name",
    ))
}

/// Takes ownership of the file so it is closed before the path is removed.
fn write_synced(mut file: File, bytes: &[u8]) -> io::Result<()> {
    file.write_all(bytes)?;
    file.flush()?;
    file.sync_all()
}

/// Removes the temporary file on any error path. `disarm` keeps it once renamed into place.
struct TempFile(Option<PathBuf>);

impl TempFile {
    fn disarm(mut self) {
        self.0 = None;
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = fs::remove_file(path);
        }
    }
}
