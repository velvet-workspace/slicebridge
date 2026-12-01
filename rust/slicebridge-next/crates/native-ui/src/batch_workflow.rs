//! Native batch workbench adapter. All I/O and conversion policy stay in the
//! engine. The UI previews, explicitly submits planned items, executes the
//! one-shot worker on its existing background executor, and polls the ticket.
use serde_json::{json, Value};
use slicebridge_next_engine::{
    call, convert_batch_controlled, BatchControl, CommandError, Context,
};
use std::{path::PathBuf, sync::Arc};

fn invalid(message: impl Into<String>) -> CommandError {
    CommandError {
        code: "invalid_batch_snapshot",
        message: message.into(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedRow {
    pub plan_index: usize,
    pub source: PathBuf,
    pub destination: PathBuf,
}

/// An immutable preview. Rejections remain visible in the original engine
/// receipts; starting the planned subset is an explicit UI action.
pub struct BatchPreview {
    context: Context,
    route: BatchRoute,
    intake: Value,
    output_plan: Option<Value>,
    preflight: Option<Value>,
    planned: Vec<PlannedRow>,
}

enum BatchRoute {
    Bundle(PathBuf),
    InstalledSelection(Value),
}

impl BatchRoute {
    fn item(&self, row: &PlannedRow) -> Value {
        match self {
            Self::Bundle(bundle) => json!({
                "source": row.source, "bundle": bundle, "destination": row.destination
            }),
            Self::InstalledSelection(selection) => json!({
                "source": row.source, "selection": selection, "destination": row.destination
            }),
        }
    }
}

impl BatchPreview {
    pub fn intake(&self) -> &Value {
        &self.intake
    }
    pub fn output_plan(&self) -> Option<&Value> {
        self.output_plan.as_ref()
    }
    pub fn preflight(&self) -> Option<&Value> {
        self.preflight.as_ref()
    }
    pub fn planned(&self) -> &[PlannedRow] {
        &self.planned
    }

    /// Submit only explicitly selected ready rows, keyed by their original
    /// plan indices. Preview order is retained even if selection order differs.
    /// Unselected rows never enter the worker; original preview receipts remain.
    pub fn into_selected_worker(
        mut self,
        plan_indices: &[usize],
    ) -> Result<(BatchTicket, BatchWorker), CommandError> {
        self.planned = selected_planned_rows(&self.planned, plan_indices)?;
        self.into_planned_worker()
    }

    /// No file reservation. The engine still validates the current destination,
    /// source and selected OEM profile when each conversion begins.
    pub fn into_planned_worker(self) -> Result<(BatchTicket, BatchWorker), CommandError> {
        if self.planned.is_empty() {
            return Err(CommandError {
                code: "no_planned_conversions",
                message: "No planned items to submit".into(),
            });
        }
        let args = json!({
            "items": self.planned.iter().map(|row| self.route.item(row)).collect::<Vec<_>>()
        });
        let control = Arc::new(BatchControl::new());
        let ticket = BatchTicket {
            control: control.clone(),
            planned: Arc::new(self.planned),
            intake: Arc::new(self.intake),
            output_plan: Arc::new(self.output_plan),
            preflight: Arc::new(self.preflight),
        };
        let worker = BatchWorker {
            context: self.context,
            args,
            control,
        };
        Ok((ticket, worker))
    }
}

/// Selection is a UI projection of existing engine-ready rows, not another
/// conversion policy. Reject invalid selections before creating a job handle.
fn selected_planned_rows(
    planned: &[PlannedRow],
    plan_indices: &[usize],
) -> Result<Vec<PlannedRow>, CommandError> {
    use std::collections::BTreeSet;

    if plan_indices.is_empty() {
        return Err(CommandError {
            code: "no_planned_conversions",
            message: "No planned items to submit".into(),
        });
    }
    let mut selected = BTreeSet::new();
    for &index in plan_indices {
        if !selected.insert(index) || !planned.iter().any(|row| row.plan_index == index) {
            return Err(CommandError {
                code: "invalid_batch_selection",
                message: format!("Duplicate or unavailable plan index: {index}"),
            });
        }
    }
    Ok(planned
        .iter()
        .filter(|row| selected.contains(&row.plan_index))
        .cloned()
        .collect())
}

/// Uses the same registered intake and naming operations as CLI and MCP.
/// The caller explicitly selects an existing bundle; no implicit files or
/// vendor-specific conversion paths are created by this UI layer.
pub fn preview(
    context: Context,
    selections: Vec<PathBuf>,
    bundle: PathBuf,
    output_dir: PathBuf,
    target_slug: String,
) -> Result<BatchPreview, CommandError> {
    let (intake, sources) = accepted_sources(&context, selections)?;
    let route = BatchRoute::Bundle(bundle);
    if sources.is_empty() {
        return Ok(BatchPreview {
            context,
            route,
            intake,
            output_plan: None,
            preflight: None,
            planned: Vec::new(),
        });
    }
    let plan = call(
        &context,
        "project_output_plan",
        json!({
            "sources":sources,"output_dir":output_dir,"target_slug":target_slug
        }),
    )?;
    let items = plan["items"]
        .as_array()
        .ok_or_else(|| invalid("Missing output-plan receipts"))?;
    if items.len() != sources.len() || plan["total"].as_u64() != Some(sources.len() as u64) {
        return Err(invalid("Plan count disagrees with accepted sources"));
    }
    let mut planned = Vec::new();
    for (index, item) in items.iter().enumerate() {
        if item["index"].as_u64() != Some(index as u64)
            || item["source"].as_str().map(PathBuf::from).as_ref() != Some(&sources[index])
        {
            return Err(invalid("Plan row does not identify its accepted source"));
        }
        match item["status"].as_str() {
            Some("planned") => {
                let destination = item["destination"]
                    .as_str()
                    .map(PathBuf::from)
                    .ok_or_else(|| invalid("Planned row has no destination"))?;
                planned.push(PlannedRow {
                    plan_index: index,
                    source: sources[index].clone(),
                    destination,
                });
            }
            Some("rejected") => {}
            _ => return Err(invalid("Unknown output-plan row status")),
        }
    }
    if plan["planned"].as_u64() != Some(planned.len() as u64) {
        return Err(invalid("Planned count disagrees with receipts"));
    }
    Ok(BatchPreview {
        context,
        route,
        intake,
        output_plan: Some(plan),
        preflight: None,
        planned,
    })
}

fn accepted_sources(
    context: &Context,
    selections: Vec<PathBuf>,
) -> Result<(Value, Vec<PathBuf>), CommandError> {
    let intake = call(context, "project_intake", json!({"selections":selections}))?;
    let receipts = intake["items"]
        .as_array()
        .ok_or_else(|| invalid("Missing intake receipts"))?;
    let sources = receipts
        .iter()
        .filter(|item| item["status"] == "accepted")
        .map(|item| {
            item["canonical_path"]
                .as_str()
                .map(PathBuf::from)
                .ok_or_else(|| invalid("Accepted source has no canonical path"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    if intake["accepted_count"].as_u64() != Some(sources.len() as u64) {
        return Err(invalid("Intake count disagrees with receipts"));
    }
    Ok((intake, sources))
}

/// Conversion-ready preview: reuse the shared engine preflight exactly once.
/// Retain rejected rows separately from the immutable worker subset.
pub fn preview_ready(
    context: Context,
    selections: Vec<PathBuf>,
    bundle: PathBuf,
    output_dir: PathBuf,
    target_slug: String,
) -> Result<BatchPreview, CommandError> {
    use slicebridge_next_engine::batch_preview::PreviewProfile;
    preview_ready_with_profile(
        context, selections, output_dir, target_slug,
        PreviewProfile::ProvidedBundle { bundle },
    )
}

/// Preflight and execute the same exact installed OEM selection. No bundle
/// file is created; the existing shared engine resolves it again at execution.
pub fn preview_ready_installed(
    context: Context,
    selections: Vec<PathBuf>,
    selection: slicebridge_next_engine::batch_preview::InstalledSelection,
    output_dir: PathBuf,
    target_slug: String,
) -> Result<BatchPreview, CommandError> {
    use slicebridge_next_engine::batch_preview::PreviewProfile;
    preview_ready_with_profile(
        context, selections, output_dir, target_slug,
        PreviewProfile::InstalledSelection { selection },
    )
}

fn preview_ready_with_profile(
    context: Context,
    selections: Vec<PathBuf>,
    output_dir: PathBuf,
    target_slug: String,
    profile: slicebridge_next_engine::batch_preview::PreviewProfile,
) -> Result<BatchPreview, CommandError> {
    use slicebridge_next_engine::batch_preview::{
        self, BatchPreviewInput, ItemOutcome, PreviewProfile,
    };
    let route = match &profile {
        PreviewProfile::ProvidedBundle { bundle } => BatchRoute::Bundle(bundle.clone()),
        PreviewProfile::InstalledSelection { selection } => BatchRoute::InstalledSelection(
            serde_json::to_value(selection).map_err(|err| invalid(err.to_string()))?,
        ),
    };
    let (intake, sources) = accepted_sources(&context, selections)?;
    if sources.is_empty() {
        return Ok(BatchPreview {
            context,
            route,
            intake,
            output_plan: None,
            preflight: None,
            planned: Vec::new(),
        });
    }
    let report = batch_preview::preview(
        &context,
        BatchPreviewInput {
            sources,
            output_dir,
            target_slug,
            profile,
        },
    )?;
    let planned = report
        .items
        .iter()
        .filter_map(|item| match &item.outcome {
            ItemOutcome::Ready { destination, .. } => Some(PlannedRow {
                plan_index: item.index,
                source: item.source.clone(),
                destination: destination.clone(),
            }),
            ItemOutcome::Rejected { .. } => None,
        })
        .collect::<Vec<_>>();
    let preflight = serde_json::to_value(report).map_err(|err| invalid(err.to_string()))?;
    Ok(BatchPreview {
        context,
        route,
        intake,
        output_plan: None,
        preflight: Some(preflight),
        planned,
    })
}

/// Move into the existing UI background executor. Consuming the worker
/// prevents submitting the same immutable plan twice with one job handle.
pub struct BatchWorker {
    context: Context,
    args: Value,
    control: Arc<BatchControl>,
}

impl BatchWorker {
    pub fn execute(self) -> Result<Value, CommandError> {
        convert_batch_controlled(&self.context, self.args, &self.control)
    }
}

/// The window retains the ticket until the worker has finished. Cancellation
/// is explicit (including on window close if required by the UI); cloning the
/// ticket never starts work or cancels an existing operation.
#[derive(Clone)]
pub struct BatchTicket {
    control: Arc<BatchControl>,
    planned: Arc<Vec<PlannedRow>>,
    intake: Arc<Value>,
    output_plan: Arc<Option<Value>>,
    preflight: Arc<Option<Value>>,
}

impl BatchTicket {
    /// Retain the original selection and planning receipts throughout the job.
    pub fn intake(&self) -> &Value {
        self.intake.as_ref()
    }
    pub fn output_plan(&self) -> Option<&Value> {
        self.output_plan.as_ref().as_ref()
    }
    pub fn preflight(&self) -> Option<&Value> {
        self.preflight.as_ref().as_ref()
    }
    pub fn request_cancel(&self) -> Result<(), CommandError> {
        self.control.request_cancel()
    }
    pub fn snapshot(&self) -> Result<BatchView, CommandError> {
        project_snapshot(&self.planned, &self.control.snapshot()?)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatchPhase {
    Queued,
    Running,
    CancelRequested,
    Complete,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowPhase {
    /// No result received yet; this may be an in-flight or unstarted item.
    AwaitingReceipt,
    Succeeded,
    Failed,
    NotStarted,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BatchRow {
    pub planned: PlannedRow,
    pub phase: RowPhase,
    /// Exact engine receipt, not a synthesized success or error.
    pub receipt: Option<Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BatchView {
    pub phase: BatchPhase,
    pub completed: usize,
    pub total: usize,
    pub rows: Vec<BatchRow>,
    pub error: Option<Value>,
}

impl BatchView {
    pub fn terminal(&self) -> bool {
        matches!(
            self.phase,
            BatchPhase::Complete | BatchPhase::Failed | BatchPhase::Cancelled
        )
    }
    pub fn succeeded(&self) -> usize {
        self.rows
            .iter()
            .filter(|r| r.phase == RowPhase::Succeeded)
            .count()
    }
    pub fn failed(&self) -> usize {
        self.rows
            .iter()
            .filter(|r| r.phase == RowPhase::Failed)
            .count()
    }
    pub fn not_started(&self) -> usize {
        self.rows
            .iter()
            .filter(|r| r.phase == RowPhase::NotStarted)
            .count()
    }
}

/// PR205 contract: live completed_items during execution; terminal full
/// receipt replaces the live rows, never appends. Unknown/unreported items
/// remain unreported unless the engine positively says they did not start.
fn project_snapshot(planned: &[PlannedRow], snapshot: &Value) -> Result<BatchView, CommandError> {
    let state = &snapshot["job"]["state"];
    let phase = match state["status"].as_str() {
        Some("queued") => BatchPhase::Queued,
        Some("running") => BatchPhase::Running,
        Some("cancel_requested") => BatchPhase::CancelRequested,
        Some("succeeded") => BatchPhase::Complete,
        Some("failed") => BatchPhase::Failed,
        Some("cancelled") => BatchPhase::Cancelled,
        _ => return Err(invalid("Unknown job phase")),
    };
    let total = planned.len();
    let progress = &snapshot["job"]["progress"];
    let completed = if progress.is_null() {
        0
    } else {
        let completed = progress["completed"]
            .as_u64()
            .ok_or_else(|| invalid("Missing progress count"))?;
        if progress["total"].as_u64() != Some(total as u64) || completed > total as u64 {
            return Err(invalid("Invalid job progress"));
        }
        completed as usize
    };
    let mut rows = planned
        .iter()
        .cloned()
        .map(|planned| BatchRow {
            planned,
            phase: RowPhase::AwaitingReceipt,
            receipt: None,
        })
        .collect::<Vec<_>>();
    let report = match phase {
        BatchPhase::Complete => Some(&state["receipt"]),
        BatchPhase::Cancelled if !snapshot["partial_receipt"].is_null() => {
            Some(&snapshot["partial_receipt"])
        }
        _ => None,
    };
    let receipts: &[Value] = if let Some(report) = report {
        if report["total"].as_u64() != Some(total as u64) {
            return Err(invalid("Terminal report total differs from preview"));
        }
        let items = report["items"]
            .as_array()
            .ok_or_else(|| invalid("Missing terminal receipts"))?;
        if items.len() != total {
            return Err(invalid("Incomplete terminal report"));
        }
        items
    } else {
        match snapshot.get("completed_items") {
            None => &[],
            Some(items) => items
                .as_array()
                .ok_or_else(|| invalid("Invalid live receipts"))?,
        }
    };
    for receipt in receipts {
        let index = receipt["index"]
            .as_u64()
            .filter(|i| *i < total as u64)
            .ok_or_else(|| invalid("Receipt index outside preview"))? as usize;
        let row = &mut rows[index];
        if row.receipt.is_some() {
            return Err(invalid("Duplicate receipt index"));
        }
        if receipt["destination"].as_str().map(PathBuf::from).as_ref()
            != Some(&row.planned.destination)
        {
            return Err(invalid("Receipt destination differs from preview"));
        }
        row.phase = match receipt["status"].as_str() {
            Some("succeeded") if receipt["result"].is_object() => RowPhase::Succeeded,
            Some("failed") if receipt["error"]["code"].is_string() => RowPhase::Failed,
            Some("not_started") if phase == BatchPhase::Cancelled && report.is_some() => {
                RowPhase::NotStarted
            }
            _ => return Err(invalid("Invalid item receipt status or payload")),
        };
        row.receipt = Some(receipt.clone());
    }
    let reported_completed = rows
        .iter()
        .filter(|r| matches!(r.phase, RowPhase::Succeeded | RowPhase::Failed))
        .count();
    if completed != reported_completed {
        return Err(invalid(
            "Progress has no matching completed receipts; live receipt support is required",
        ));
    }
    if let Some(report) = report {
        let successes = rows
            .iter()
            .filter(|r| r.phase == RowPhase::Succeeded)
            .count();
        let failures = rows.iter().filter(|r| r.phase == RowPhase::Failed).count();
        let not_started = rows
            .iter()
            .filter(|r| r.phase == RowPhase::NotStarted)
            .count();
        if report["succeeded"].as_u64() != Some(successes as u64)
            || report["failed"].as_u64() != Some(failures as u64)
            || report.get("cancelled").and_then(Value::as_u64).unwrap_or(0) != not_started as u64
            || (phase == BatchPhase::Complete && not_started != 0)
            || (phase == BatchPhase::Cancelled && not_started == 0)
        {
            return Err(invalid("Terminal counts disagree with item receipts"));
        }
    } else if phase == BatchPhase::Cancelled {
        // The engine cancels a queued job immediately with no partial report.
        if !progress.is_null() || !receipts.is_empty() {
            return Err(invalid("Started cancelled job has no terminal report"));
        }
        for row in &mut rows {
            row.phase = RowPhase::NotStarted;
        }
    }
    let error = if phase == BatchPhase::Failed {
        if !state["error"]["code"].is_string() {
            return Err(invalid("Missing job failure"));
        }
        Some(state["error"].clone())
    } else {
        None
    };
    Ok(BatchView {
        phase,
        completed,
        total,
        rows,
        error,
    })
}

#[cfg(test)]
mod projection_tests {
    use super::*;
    fn planned() -> Vec<PlannedRow> {
        (0..2)
            .map(|i| PlannedRow {
                plan_index: i,
                source: format!("source{i}.3mf").into(),
                destination: format!("out{i}.3mf").into(),
            })
            .collect()
    }
    #[test]
    fn explicit_selection_preserves_plan_order_and_rejects_nonready_rows() {
        let rows = [2, 5, 8].map(|i| PlannedRow {
            plan_index: i,
            source: format!("source{i}.3mf").into(),
            destination: format!("out{i}.3mf").into(),
        });
        let selected = selected_planned_rows(&rows, &[8, 2]).unwrap();
        assert_eq!(selected, vec![rows[0].clone(), rows[2].clone()]);
        assert_eq!(
            selected_planned_rows(&rows, &[2, 2]).unwrap_err().code,
            "invalid_batch_selection"
        );
        assert_eq!(
            selected_planned_rows(&rows, &[2, 3]).unwrap_err().code,
            "invalid_batch_selection"
        );
        assert_eq!(
            selected_planned_rows(&rows, &[]).unwrap_err().code,
            "no_planned_conversions"
        );
    }
    fn success() -> Value {
        json!({"index":0,"destination":"out0.3mf","status":"succeeded","result":{"receipt":{"converted":true}}})
    }
    #[test]
    fn live_receipts_are_replaced_by_terminal_partial_rows() {
        let p = planned();
        let live = json!({"job":{"state":{"status":"cancel_requested"},"progress":{"completed":1,"total":2}},
            "completed_items":[success()],"partial_receipt":null});
        let v = project_snapshot(&p, &live).unwrap();
        assert_eq!(v.phase, BatchPhase::CancelRequested);
        assert_eq!(v.completed, 1);
        assert_eq!(v.rows[0].receipt.as_ref(), Some(&success()));
        assert_eq!(v.rows[1].phase, RowPhase::AwaitingReceipt);
        let final_state = json!({"job":{"state":{"status":"cancelled"},"progress":{"completed":1,"total":2}},
            "partial_receipt":{"total":2,"succeeded":1,"failed":0,"cancelled":1,
                "items":[success(),{"index":1,"destination":"out1.3mf","status":"not_started"}]}});
        let v = project_snapshot(&p, &final_state).unwrap();
        assert!(v.terminal());
        assert_eq!(v.rows.len(), 2);
        assert_eq!(v.succeeded(), 1);
        assert_eq!(v.not_started(), 1);
        assert_eq!(v.rows[0].receipt.as_ref(), Some(&success()));
    }
    #[test]
    fn missing_live_receipts_and_wrong_destination_fail_explicitly() {
        let p = planned();
        let mut state = json!({"job":{"state":{"status":"running"},"progress":{"completed":1,"total":2}},
            "partial_receipt":null});
        assert_eq!(
            project_snapshot(&p, &state).unwrap_err().code,
            "invalid_batch_snapshot"
        );
        state["completed_items"] =
            json!([{"index":0,"destination":"different.3mf","status":"succeeded","result":{}}]);
        assert_eq!(
            project_snapshot(&p, &state).unwrap_err().code,
            "invalid_batch_snapshot"
        );
    }
    #[test]
    fn job_failure_does_not_invent_unstarted_receipts() {
        let state = json!({"job":{"state":{"status":"failed","error":{"code":"job_error"}},"progress":{"completed":1,"total":2}},
            "completed_items":[success()],"partial_receipt":null});
        let v = project_snapshot(&planned(), &state).unwrap();
        assert_eq!(v.phase, BatchPhase::Failed);
        assert_eq!(v.rows[1].phase, RowPhase::AwaitingReceipt);
        assert_eq!(v.not_started(), 0);
        assert_eq!(v.error.unwrap()["code"], "job_error");
    }
    #[test]
    fn malformed_terminal_counts_and_duplicate_indices_are_rejected() {
        let p = planned();
        let mut state = json!({"job":{"state":{"status":"succeeded","receipt":{"total":2,"succeeded":2,"failed":0,
            "items":[success(),success()]}},"progress":{"completed":2,"total":2}}});
        assert!(project_snapshot(&p, &state).is_err());
        state["job"]["state"]["receipt"]["items"][1] =
            json!({"index":1,"destination":"out1.3mf","status":"failed","error":{"code":"file"}});
        assert!(project_snapshot(&p, &state).is_err());
    }
}
