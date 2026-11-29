//! Windows slicer-open preparation; no process is started here.
use std::{
    ffi::OsStr,
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Debug, PartialEq, Eq)]
pub struct OpenError {
    pub code: &'static str,
    pub message: String,
}

fn err(code: &'static str, message: impl Into<String>) -> OpenError {
    OpenError {
        code,
        message: message.into(),
    }
}

fn existing_file(path: &Path, extension: &str, code: &'static str) -> Result<PathBuf, OpenError> {
    let path = fs::canonicalize(path).map_err(|e| err(code, e.to_string()))?;
    if !path.is_file()
        || !path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(extension))
    {
        return Err(err(code, format!("Expected an existing .{extension} file")));
    }
    Ok(path)
}

fn check_pe(path: &Path) -> Result<(), OpenError> {
    let map = |e: std::io::Error| err("invalid_slicer_executable", e.to_string());
    let mut f = File::open(path).map_err(map)?;
    let mut dos = [0u8; 64];
    f.read_exact(&mut dos).map_err(map)?;
    if &dos[..2] != b"MZ" {
        return Err(err(
            "invalid_slicer_executable",
            "Missing Windows DOS header",
        ));
    }
    let offset = u32::from_le_bytes([dos[60], dos[61], dos[62], dos[63]]) as u64;
    if offset < 64 || offset > f.metadata().map_err(map)?.len().saturating_sub(4) {
        return Err(err("invalid_slicer_executable", "Invalid PE header offset"));
    }
    f.seek(SeekFrom::Start(offset)).map_err(map)?;
    let mut signature = [0u8; 4];
    f.read_exact(&mut signature).map_err(map)?;
    if signature != *b"PE\0\0" {
        return Err(err(
            "invalid_slicer_executable",
            "Missing Windows PE signature",
        ));
    }
    Ok(())
}

/// A shell-free, one-project-argument command plan. PE validation does not
/// prove vendor identity, installation provenance, or import compatibility.
/// Only a trusted installed-slicer selector may authorize a future launch.
#[derive(Debug)]
pub struct OpenPlan {
    executable: PathBuf,
    project: PathBuf,
}

impl OpenPlan {
    pub fn executable(&self) -> &Path {
        &self.executable
    }
    pub fn project(&self) -> &Path {
        &self.project
    }
    pub fn args(&self) -> [&OsStr; 1] {
        [self.project.as_os_str()]
    }
    /// Construct, but do not execute, the exact argv. No user-supplied flags.
    pub fn command(&self) -> Command {
        let mut command = Command::new(&self.executable);
        command.arg(&self.project);
        command
    }
}

/// Prepare an explicit local executable/project pair. No files are modified.
/// Registry integration must enforce the caller's confined read root and
/// establish trusted executable provenance before exposing a launch effect.
pub fn prepare(executable: &Path, project: &Path) -> Result<OpenPlan, OpenError> {
    let executable = existing_file(executable, "exe", "invalid_slicer_executable")?;
    check_pe(&executable)?;
    let project = existing_file(project, "3mf", "invalid_project")?;
    slicebridge_3mf_probe::inspect_package(&project).map_err(|e| err("invalid_project", e))?;
    Ok(OpenPlan {
        executable,
        project,
    })
}
