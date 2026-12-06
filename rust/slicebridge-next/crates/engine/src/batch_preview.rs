//! Read-only batch conversion preview. Composes the existing output planner and
//! the existing per-file conversion planners into one ordered receipt. Nothing
//! is created, modified, reserved or converted; actual conversion must revalidate
//! each source and exclusively create its destination.
use super::{call, CommandError, Context};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Shown with every batch preview so it is never mistaken for a reservation.
pub const BATCH_PREVIEW_NOTICE: &str = "Preview only: no file was created, modified or reserved and no conversion ran. Conversion must revalidate each source and exclusively create its destination.";

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BatchPreviewInput {
    /// Explicitly selected .3mf sources; the preview keeps this order.
    pub sources: Vec<PathBuf>,
    /// Existing output directory. It is never scanned for other files.
    pub output_dir: PathBuf,
    /// Short ASCII suffix ([a-zA-Z0-9_-], max 48) added to each source stem.
    pub target_slug: String,
    /// One explicit OEM profile route shared by every source.
    pub profile: PreviewProfile,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PreviewProfile {
    /// Previously resolved OEM bundle JSON, planned by project_plan.
    ProvidedBundle { bundle: PathBuf },
    /// Installed QIDI selection, resolved afresh for every source by project_plan_qidi.
    InstalledSelection { selection: InstalledSelection },
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InstalledSelection {
    /// Installed QIDI X 5 Series manifest within the permitted read root.
    pub manifest: PathBuf,
    /// Exact OEM machine profile name.
    pub machine: String,
    /// Exact OEM process profile name.
    pub process: String,
    /// Exact OEM filament names, including a compatible PLA baseline.
    pub filaments: Vec<String>,
    /// Canonical nozzle diameter as a string, for example "0.4".
    pub nozzle: String,
}

#[derive(Debug, Serialize)]
pub struct BatchPreview {
    pub notice: &'static str,
    pub total: usize,
    pub ready: usize,
    pub rejected: usize,
    pub output_dir: PathBuf,
    pub target_slug: String,
    pub items: Vec<BatchPreviewItem>,
}

#[derive(Debug, Serialize)]
pub struct BatchPreviewItem {
    pub index: usize,
    pub source: PathBuf,
    #[serde(flatten)]
    pub outcome: ItemOutcome,
}

#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ItemOutcome {
    Ready {
        destination: PathBuf,
        /// Receipt returned unchanged by the existing conversion planner.
        plan: Value,
    },
    Rejected {
        /// "output_plan" or "conversion_plan".
        stage: &'static str,
        error: ItemError,
        /// Destination planned before conversion planning failed.
        #[serde(skip_serializing_if = "Option::is_none")]
        proposed_destination: Option<PathBuf>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ItemError {
    pub code: String,
    pub message: String,
}

/// Typed view of the project_output_plan receipt; unknown fields are ignored.
#[derive(Deserialize)]
struct OutputPlanReceipt {
    output_dir: PathBuf,
    total: usize,
    items: Vec<OutputPlanItem>,
}

#[derive(Deserialize)]
struct OutputPlanItem {
    index: usize,
    source: PathBuf,
    #[serde(flatten)]
    outcome: OutputPlanOutcome,
}

#[derive(Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum OutputPlanOutcome {
    Planned { destination: PathBuf },
    Rejected { error: ItemError },
}

/// Plans output names once for every source, then runs the conversion planner
/// only for rows that received a destination. Planner-level errors propagate
/// unchanged; per-source failures become rejected rows so none are dropped.
pub fn preview(ctx: &Context, input: BatchPreviewInput) -> Result<BatchPreview, CommandError> {
    let planned = call(
        ctx,
        "project_output_plan",
        json!({
            "sources": input.sources,
            "output_dir": input.output_dir,
            "target_slug": input.target_slug,
        }),
    )?;
    let receipt: OutputPlanReceipt =
        serde_json::from_value(planned).map_err(|e| planner_shape(e.to_string()))?;
    check_receipt(&input.sources, &receipt)?;

    let mut items = Vec::with_capacity(receipt.items.len());
    for item in receipt.items {
        let outcome = match item.outcome {
            OutputPlanOutcome::Rejected { error } => ItemOutcome::Rejected {
                stage: "output_plan",
                error,
                proposed_destination: None,
            },
            OutputPlanOutcome::Planned { destination } => {
                plan_conversion(ctx, &input.profile, &item.source, destination)
            }
        };
        items.push(BatchPreviewItem {
            index: item.index,
            source: item.source,
            outcome,
        });
    }
    let ready = items
        .iter()
        .filter(|item| matches!(item.outcome, ItemOutcome::Ready { .. }))
        .count();
    Ok(BatchPreview {
        notice: BATCH_PREVIEW_NOTICE,
        total: items.len(),
        ready,
        rejected: items.len() - ready,
        output_dir: receipt.output_dir,
        target_slug: input.target_slug,
        items,
    })
}

fn planner_shape(message: impl Into<String>) -> CommandError {
    CommandError {
        code: "planner_shape",
        message: message.into(),
    }
}

/// The planner must return exactly one row per input source, in input order.
fn check_receipt(sources: &[PathBuf], receipt: &OutputPlanReceipt) -> Result<(), CommandError> {
    let aligned = receipt.total == sources.len()
        && receipt.items.len() == sources.len()
        && receipt
            .items
            .iter()
            .zip(sources)
            .enumerate()
            .all(|(position, (item, source))| item.index == position && item.source == *source);
    if aligned {
        Ok(())
    } else {
        Err(planner_shape(
            "Output planner receipt does not match the selected sources",
        ))
    }
}

/// Plans one row that has a destination with the existing planner for its profile route.
fn plan_conversion(
    ctx: &Context,
    profile: &PreviewProfile,
    source: &Path,
    destination: PathBuf,
) -> ItemOutcome {
    let planned = match profile {
        PreviewProfile::ProvidedBundle { bundle } => call(
            ctx,
            "project_plan",
            json!({"source": source, "bundle": bundle}),
        ),
        PreviewProfile::InstalledSelection { selection } => call(
            ctx,
            "project_plan_qidi",
            json!({"source": source, "selection": selection}),
        ),
    };
    match planned {
        Ok(plan) => ItemOutcome::Ready { destination, plan },
        Err(error) => ItemOutcome::Rejected {
            stage: "conversion_plan",
            error: ItemError {
                code: error.code.to_owned(),
                message: error.message,
            },
            proposed_destination: Some(destination),
        },
    }
}
