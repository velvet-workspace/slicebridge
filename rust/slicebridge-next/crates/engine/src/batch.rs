//! Ordered batch orchestration over the same command engine as single-file conversion.
//! No printer, slicing, profile resolution or transport-specific business logic.
use super::{call, CommandError, Context};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

const MAX_ITEMS: usize = 200;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct BatchInput {
    /// Independent conversions. Results retain input order; up to 200 items.
    items: Vec<BatchItem>,
}

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct BatchItem {
    source: PathBuf,
    bundle: PathBuf,
    destination: PathBuf,
}

#[derive(Serialize)]
struct BatchResult {
    total: usize,
    succeeded: usize,
    failed: usize,
    items: Vec<ItemResult>,
}

#[derive(Serialize)]
struct ItemResult {
    index: usize,
    destination: PathBuf,
    #[serde(flatten)]
    outcome: Outcome,
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum Outcome {
    Succeeded { result: Value },
    Failed { error: CommandError },
}

fn failure(code: &'static str, message: impl Into<String>) -> CommandError {
    CommandError {
        code,
        message: message.into(),
    }
}

/// The Windows path key is lexical, not an authorization check. Do not probe
/// untrusted destination directories before the single-file engine validates
/// its write root. The engine's exclusive output creation remains authoritative
/// for filesystem aliases (junctions, short names, etc.).
fn destination_key(path: &Path) -> Result<String, CommandError> {
    let absolute =
        std::path::absolute(path).map_err(|e| failure("invalid_destination", e.to_string()))?;
    // Windows normally uses case-insensitive paths. Reject these collisions
    // conservatively even when an individual directory is case-sensitive.
    Ok(absolute.to_string_lossy().to_lowercase())
}

pub(super) fn convert_batch(ctx: &Context, value: Value) -> Result<Value, CommandError> {
    let input: BatchInput =
        serde_json::from_value(value).map_err(|e| failure("invalid_input", e.to_string()))?;
    if input.items.is_empty() || input.items.len() > MAX_ITEMS {
        return Err(failure(
            "invalid_batch_size",
            "Expected 1 to 200 conversions",
        ));
    }

    // Validate batch-wide conflicts before invoking any mutating command.
    let mut destinations = BTreeMap::new();
    let mut arguments = Vec::with_capacity(input.items.len());
    for (index, item) in input.items.iter().enumerate() {
        let key = destination_key(&item.destination)?;
        if let Some(previous) = destinations.insert(key, index) {
            return Err(failure(
                "duplicate_destination",
                format!("Items {previous} and {index} have the same destination"),
            ));
        }
        arguments
            .push(serde_json::to_value(item).map_err(|e| failure("invalid_input", e.to_string()))?);
    }

    // A successful conversion is not rolled back if another item fails.
    // Reuse the engine for every file, including root and overwrite checks.
    let mut succeeded = 0;
    let total = input.items.len();
    let mut items = Vec::with_capacity(total);
    for (index, (item, args)) in input.items.into_iter().zip(arguments).enumerate() {
        let outcome = match call(ctx, "project_convert", args) {
            Ok(result) => {
                succeeded += 1;
                Outcome::Succeeded { result }
            }
            Err(error) => Outcome::Failed { error },
        };
        items.push(ItemResult {
            index,
            destination: item.destination,
            outcome,
        });
    }
    serde_json::to_value(BatchResult {
        total,
        succeeded,
        failed: total - succeeded,
        items,
    })
    .map_err(|e| failure("result_encoding", e.to_string()))
}
