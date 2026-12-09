//! Explicit local desktop action: open an editable 3MF in the installed slicer.
//! The caller must be the local interactive action handler, not an unattended
//! CLI/MCP request. A process-start receipt is NOT an editable-import receipt.
use super::{installed_slicer, slicer_open, CommandError, Context};
use serde::Serialize;
use serde_json::json;
use std::path::{Path, PathBuf};

#[derive(Debug, Serialize)]
pub struct OpenReceipt {
    pub slicer_id: &'static str,
    pub executable: PathBuf,
    pub project: PathBuf,
    pub process_id: u32,
    pub import_verified: bool,
}

fn error(code: &'static str, message: impl Into<String>) -> CommandError {
    CommandError {
        code,
        message: message.into(),
    }
}

fn require_local(ctx: &Context) -> Result<(), CommandError> {
    if ctx.read_root.is_some() || ctx.write_root.is_some() {
        return Err(error(
            "local_action_required",
            "Opening an external desktop application requires an explicit local action",
        ));
    }
    Ok(())
}

fn require_target(source_only: bool) -> Result<(), CommandError> {
    if source_only {
        return Err(error(
            "source_only_slicer",
            "The selected slicer is not a conversion destination",
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn require_interactive() -> Result<(), CommandError> {
    // Query only the current process; never attach to, create or change a session.
    use std::ffi::c_void;
    #[repr(C)]
    struct UserObjectFlags {
        inherit: i32,
        reserved: i32,
        flags: u32,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn ProcessIdToSessionId(process_id: u32, session_id: *mut u32) -> i32;
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetProcessWindowStation() -> *mut c_void;
        fn GetUserObjectInformationW(
            object: *mut c_void,
            index: i32,
            info: *mut c_void,
            length: u32,
            needed: *mut u32,
        ) -> i32;
    }
    let mut session = 0;
    if unsafe { ProcessIdToSessionId(std::process::id(), &mut session) } == 0 {
        return Err(error(
            "session_unavailable",
            std::io::Error::last_os_error().to_string(),
        ));
    }
    if session == 0 {
        return Err(error(
            "interactive_session_required",
            "Session 0 cannot open a visible slicer",
        ));
    }
    let station = unsafe { GetProcessWindowStation() };
    if station.is_null() {
        return Err(error(
            "session_unavailable",
            std::io::Error::last_os_error().to_string(),
        ));
    }
    const UOI_FLAGS: i32 = 1;
    const WSF_VISIBLE: u32 = 1;
    let mut flags = UserObjectFlags {
        inherit: 0,
        reserved: 0,
        flags: 0,
    };
    let mut needed = 0;
    let ok = unsafe {
        GetUserObjectInformationW(
            station,
            UOI_FLAGS,
            (&mut flags as *mut UserObjectFlags).cast(),
            std::mem::size_of::<UserObjectFlags>() as u32,
            &mut needed,
        )
    };
    if ok == 0 {
        return Err(error(
            "session_unavailable",
            std::io::Error::last_os_error().to_string(),
        ));
    }
    if flags.flags & WSF_VISIBLE == 0 {
        return Err(error(
            "interactive_session_required",
            "Current window station is not visible",
        ));
    }
    Ok(())
}

#[cfg(not(windows))]
fn require_interactive() -> Result<(), CommandError> {
    Err(error(
        "windows_required",
        "Installed slicer opening is Windows-only",
    ))
}

/// Re-resolve the selected OEM catalog against the known local installation
/// layouts immediately before a user-requested launch. No executable, flags,
/// shell command or alternative installation roots may be supplied by callers.
/// The registry owner must keep this effect local-only; this is not a tool
/// registration and does not implement a remote/session fallback.
pub fn launch_from_local_selection(
    ctx: &Context,
    manifest: &Path,
    project: &Path,
) -> Result<OpenReceipt, CommandError> {
    require_local(ctx)?;
    require_interactive()?;
    let (selected, plan) = prepare_installed_project(ctx, manifest, project)?;
    let child = plan
        .command()
        .spawn()
        .map_err(|e| error("slicer_start_failed", e.to_string()))?;
    Ok(OpenReceipt {
        slicer_id: selected.slicer_id,
        executable: plan.executable().to_path_buf(),
        project: plan.project().to_path_buf(),
        process_id: child.id(),
        import_verified: false,
    })
}

fn prepare_installed_project(
    ctx: &Context,
    manifest: &Path,
    project: &Path,
) -> Result<(installed_slicer::InstalledSlicer, slicer_open::OpenPlan), CommandError> {
    let manifest = ctx.read_file(manifest)?;
    let project = ctx.read_file(project)?;
    super::call(ctx, "profiles_catalog", json!({"manifest": manifest}))?;
    let selected =
        installed_slicer::associate(&manifest, &installed_slicer::windows_installation_bases())
            .map_err(|e| error(e.code, e.message))?;
    require_target(selected.source_only)?;
    let plan = slicer_open::prepare(&selected.executable, &project)
        .map_err(|e| error(e.code, e.message))?;
    Ok((selected, plan))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn confined_context_rejects_launch_before_input_or_process_access() {
        let dir = std::env::temp_dir();
        let ctx = Context::confined(&dir, &dir).unwrap();
        let missing = dir.join("slicecraft-nonexistent-input");
        let error = launch_from_local_selection(&ctx, &missing, &missing).unwrap_err();
        assert_eq!(error.code, "local_action_required");
    }

    #[test]
    fn source_only_is_not_a_launch_destination() {
        assert_eq!(require_target(true).unwrap_err().code, "source_only_slicer");
        assert!(require_target(false).is_ok());
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires retained real converted projects and installed OEM profiles; never launches"]
    fn real_qidi_and_snapmaker_target_open_preparation() {
        for (id, manifest_var, project_var) in [
            ("qidi-studio", "SC_QIDI_MANIFEST", "SC_QIDI_PROJECT"),
            ("snapmaker-orca", "SC_U1_MANIFEST", "SC_U1_PROJECT"),
        ] {
            let manifest = PathBuf::from(std::env::var_os(manifest_var).unwrap());
            let project = PathBuf::from(std::env::var_os(project_var).unwrap());
            let before_manifest = std::fs::read(&manifest).unwrap();
            let before_project = std::fs::read(&project).unwrap();
            let (selected, plan) =
                prepare_installed_project(&Context::local(), &manifest, &project).unwrap();
            assert_eq!(selected.slicer_id, id);
            assert_eq!(plan.project(), project.canonicalize().unwrap());
            assert_eq!(plan.executable(), selected.executable);
            assert_eq!(plan.args(), [plan.project().as_os_str()]);
            assert_eq!(std::fs::read(&manifest).unwrap(), before_manifest);
            assert_eq!(std::fs::read(&project).unwrap(), before_project);
            println!(
                "OPEN_PREPARED={} exe={} project={}",
                id,
                plan.executable().display(),
                plan.project().display()
            );
        }
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires the existing Windows Session 0 worker; never starts a slicer"]
    fn session_zero_refuses_before_input_or_process_access() {
        let missing = std::env::temp_dir().join("slicecraft-nonexistent-input");
        let error = launch_from_local_selection(&Context::local(), &missing, &missing).unwrap_err();
        assert_eq!(error.code, "interactive_session_required");
    }

    // Explicit manual acceptance on an idle Windows QA desktop. This is not
    // a product tool, and ordinary cargo test/CI must never start a slicer.
    // Supply an actual converted project and a separately copied, disposable
    // duplicate; use the installed OEM catalog that produced the output.
    #[cfg(windows)]
    #[test]
    #[ignore = "manual local desktop acceptance; starts an installed slicer"]
    fn local_disposable_project_launch_receipt() {
        assert_eq!(
            std::env::var("SLICECRAFT_QA_CONFIRM").as_deref(),
            Ok("idle-local-desktop-and-no-running-slicer"),
            "confirm idle QA desktop and no existing target slicer before running"
        );
        fn input(name: &str) -> PathBuf {
            PathBuf::from(std::env::var_os(name).expect(name))
                .canonicalize()
                .expect("existing QA file")
        }
        let manifest = input("SLICECRAFT_QA_MANIFEST");
        let original = input("SLICECRAFT_QA_ORIGINAL");
        let copy = input("SLICECRAFT_QA_COPY");
        assert_ne!(original, copy, "never open the retained original");
        let before = std::fs::read(&original).expect("read retained original");
        assert_eq!(std::fs::read(&copy).expect("read disposable copy"), before);
        let receipt = launch_from_local_selection(&Context::local(), &manifest, &copy)
            .expect("installed slicer process start");
        assert_eq!(receipt.project, copy);
        assert_ne!(receipt.process_id, 0);
        assert!(
            !receipt.import_verified,
            "spawn does not prove editable import"
        );
        assert_eq!(std::fs::read(&original).expect("reread original"), before);
        assert_eq!(std::fs::read(&copy).expect("reread copy"), before);
        println!(
            "NATIVE_OPEN_RECEIPT={}",
            serde_json::to_string(&receipt).unwrap()
        );
        // Do not close or drive the application. A separate visible readback
        // must confirm project import/editability; this receipt is spawn only.
    }
}
