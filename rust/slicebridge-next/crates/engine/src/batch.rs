//! Ordered batch orchestration over the same command engine as single-file conversion.
//! Cooperative cancellation is observed between files, never inside a write.
use super::{
    call,
    job_state::{Job, JobStatus, TransitionError},
    CommandError, Context,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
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
    // Keep the existing synchronous command response shape when no item was
    // cancelled. For a partial result, total = succeeded + failed + cancelled.
    #[serde(skip_serializing_if = "is_zero")]
    cancelled: usize,
    items: Vec<ItemResult>,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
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
    NotStarted,
}

fn failure(code: &'static str, message: impl Into<String>) -> CommandError {
    CommandError {
        code,
        message: message.into(),
    }
}

fn transition(e: TransitionError) -> CommandError {
    failure("job_transition", format!("{e:?}"))
}

#[derive(Default)]
struct ControlState {
    job: Job<Value, Value>,
    partial_receipt: Option<Value>,
    completed_items: Vec<Value>,
}

/// One-shot batch execution handle, shareable through Arc. No mutex is held
/// across file conversion or user-facing I/O. Cancellation only requests a
/// safe stop; the executor acknowledges it before exposing a terminal state.
/// The caller owns the worker thread and must keep the same authorized Context.
#[derive(Default)]
pub struct BatchControl {
    state: Mutex<ControlState>,
}

impl BatchControl {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> Result<MutexGuard<'_, ControlState>, CommandError> {
        self.state
            .lock()
            .map_err(|_| failure("job_state_unavailable", "Batch state lock is poisoned"))
    }

    /// Idempotent while pending; a queued cancellation prevents any conversion.
    pub fn request_cancel(&self) -> Result<(), CommandError> {
        self.lock()?.job.request_cancel().map_err(transition)
    }

    /// Terminal success means the batch produced its complete per-item report,
    /// not that all individual conversions succeeded. Cancelled jobs include
    /// the partial report once the stop has actually been acknowledged.
    pub fn snapshot(&self) -> Result<Value, CommandError> {
        let state = self.lock()?;
        serde_json::to_value(Snapshot {
            job: &state.job,
            partial_receipt: state.partial_receipt.as_ref(),
            completed_items: &state.completed_items,
        })
        .map_err(|e| failure("result_encoding", e.to_string()))
    }

    fn start(&self) -> Result<(), CommandError> {
        let mut state = self.lock()?;
        if state.job.status() == JobStatus::Cancelled {
            return Err(failure(
                "batch_cancelled_before_start",
                "Batch was cancelled before execution",
            ));
        }
        state.job.start().map_err(transition)
    }

    fn progress(&self, completed: usize, total: usize) -> Result<(), CommandError> {
        self.lock()?
            .job
            .report_progress(completed as u64, total as u64)
            .map_err(transition)
    }

    // Publish the item and its progress together so a polling UI cannot
    // observe a completed count without the corresponding actual outcome.
    fn record_item(&self, item: &ItemResult, total: usize) -> Result<(), CommandError> {
        let receipt =
            serde_json::to_value(item).map_err(|e| failure("result_encoding", e.to_string()))?;
        let mut state = self.lock()?;
        let completed = state.completed_items.len() + 1;
        state
            .job
            .report_progress(completed as u64, total as u64)
            .map_err(transition)?;
        state.completed_items.push(receipt);
        Ok(())
    }

    fn cancellation_requested(&self) -> Result<bool, CommandError> {
        Ok(self.lock()?.job.is_cancel_requested())
    }

    fn finish(&self, result: &Value, cancelled: bool) -> Result<(), CommandError> {
        let mut state = self.lock()?;
        if cancelled {
            state.job.acknowledge_cancel().map_err(transition)?;
            state.partial_receipt = Some(result.clone());
        } else {
            // If cancellation arrives after the final item began, that real
            // completion wins: there is no unstarted file left to cancel.
            state.job.succeed(result.clone()).map_err(transition)?;
        }
        state.completed_items.clear();
        Ok(())
    }

    fn fail(&self, error: &CommandError) -> Result<(), CommandError> {
        self.lock()?.job.fail(json!(error)).map_err(transition)
    }
}

#[derive(Serialize)]
struct Snapshot<'a> {
    job: &'a Job<Value, Value>,
    partial_receipt: Option<&'a Value>,
    #[serde(skip_serializing_if = "<[Value]>::is_empty")]
    completed_items: &'a [Value],
}

/// The Windows path key is lexical, not an authorization check. Do not probe
/// untrusted destination directories before the single-file engine validates
/// its write root. Exclusive output creation remains authoritative for aliases.
fn destination_key(path: &Path) -> Result<String, CommandError> {
    let absolute =
        std::path::absolute(path).map_err(|e| failure("invalid_destination", e.to_string()))?;
    Ok(absolute.to_string_lossy().to_lowercase())
}

fn prepare(value: Value) -> Result<(BatchInput, Vec<Value>), CommandError> {
    let input: BatchInput =
        serde_json::from_value(value).map_err(|e| failure("invalid_input", e.to_string()))?;
    if input.items.is_empty() || input.items.len() > MAX_ITEMS {
        return Err(failure(
            "invalid_batch_size",
            "Expected 1 to 200 conversions",
        ));
    }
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
    Ok((input, arguments))
}

/// Shared execution path. The registry uses it synchronously with a private
/// handle; an in-process native worker can share a handle with a cancel/status UI.
pub(super) fn convert_batch(ctx: &Context, value: Value) -> Result<Value, CommandError> {
    convert_batch_controlled(ctx, value, &BatchControl::new())
}

pub fn convert_batch_controlled(
    ctx: &Context,
    value: Value,
    control: &BatchControl,
) -> Result<Value, CommandError> {
    execute(ctx, value, control, |_| {})
}

// The internal observer is a deterministic test seam at real file boundaries;
// production callers use the shared handle, not a second execution implementation.
fn execute(
    ctx: &Context,
    value: Value,
    control: &BatchControl,
    mut observe: impl FnMut(usize),
) -> Result<Value, CommandError> {
    control.start()?;
    let result = run(ctx, value, control, &mut observe);
    if let Err(error) = &result {
        control.fail(error)?;
    }
    result
}

fn run(
    ctx: &Context,
    value: Value,
    control: &BatchControl,
    observe: &mut impl FnMut(usize),
) -> Result<Value, CommandError> {
    // Validate batch-wide conflicts before any mutation.
    let (input, arguments) = prepare(value)?;
    let total = input.items.len();
    control.progress(0, total)?;
    observe(0);
    let mut succeeded = 0;
    let mut failed = 0;
    let mut cancelled = 0;
    let mut items = Vec::with_capacity(total);
    for (index, (item, args)) in input.items.into_iter().zip(arguments).enumerate() {
        let outcome = if control.cancellation_requested()? {
            cancelled += 1;
            Outcome::NotStarted
        } else {
            // Reuse the real engine for every file, including root, no-overwrite,
            // and output readback. A completed file is never rolled back.
            let outcome = match call(ctx, "project_convert", args) {
                Ok(result) => {
                    succeeded += 1;
                    Outcome::Succeeded { result }
                }
                Err(error) => {
                    failed += 1;
                    Outcome::Failed { error }
                }
            };
            outcome
        };
        let item = ItemResult {
            index,
            destination: item.destination,
            outcome,
        };
        if cancelled == 0 {
            control.record_item(&item, total)?;
        }
        items.push(item);
        if cancelled == 0 {
            // The receipt exists before the observer sees the checkpoint.
            observe(succeeded + failed);
        }
    }
    let value = serde_json::to_value(BatchResult {
        total,
        succeeded,
        failed,
        cancelled,
        items,
    })
    .map_err(|e| failure("result_encoding", e.to_string()))?;
    control.finish(&value, cancelled != 0)?;
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, sync::mpsc, time::Duration};

    struct Scratch(PathBuf);
    impl Scratch {
        fn new() -> Self {
            use std::{
                sync::atomic::{AtomicU64, Ordering},
                time::{SystemTime, UNIX_EPOCH},
            };
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let path = std::env::temp_dir().join(format!(
                "slicecraft-cancel-{}-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
        fn item(&self, dest: &str) -> Value {
            json!({"source": self.0.join("source.3mf"),
                   "bundle": self.0.join("bundle.json"),
                   "destination": self.0.join(dest)})
        }
        fn empty(&self) -> bool {
            fs::read_dir(&self.0).unwrap().count() == 0
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn status(control: &BatchControl) -> Value {
        control.snapshot().unwrap()["job"]["state"]["status"].clone()
    }

    #[test]
    fn queued_cancellation_prevents_execution_and_reuse() {
        let dir = Scratch::new();
        let control = BatchControl::new();
        control.request_cancel().unwrap();
        assert_eq!(status(&control), "cancelled");
        let input = json!({"items": [dir.item("one.3mf")]});
        assert_eq!(
            convert_batch_controlled(&Context::local(), input, &control)
                .unwrap_err()
                .code,
            "batch_cancelled_before_start"
        );
        assert!(dir.empty());
        assert_eq!(status(&control), "cancelled");
    }

    #[test]
    fn validation_failure_is_terminal_without_any_writes() {
        let dir = Scratch::new();
        let control = BatchControl::new();
        let input = json!({"items":[dir.item("one.3mf"),dir.item("ONE.3MF")]});
        let err = convert_batch_controlled(&Context::local(), input, &control).unwrap_err();
        assert_eq!(err.code, "duplicate_destination");
        let snapshot = control.snapshot().unwrap();
        assert_eq!(snapshot["job"]["state"]["status"], "failed");
        assert_eq!(snapshot["job"]["state"]["error"]["code"], err.code);
        assert!(dir.empty());
        assert!(control.request_cancel().is_err());
    }

    #[test]
    fn cancellation_at_initial_checkpoint_reports_every_file_unstarted() {
        let dir = Scratch::new();
        let control = BatchControl::new();
        let input = json!({"items":[dir.item("one.3mf"),dir.item("two.3mf")]});
        let result = execute(&Context::local(), input, &control, |done| {
            assert_eq!(done, 0);
            control.request_cancel().unwrap();
            assert_eq!(status(&control), "cancel_requested");
        })
        .unwrap();
        assert_eq!(result["cancelled"], 2);
        assert_eq!(result["failed"], 0);
        assert_eq!(result["items"][0]["status"], "not_started");
        assert_eq!(result["items"][1]["status"], "not_started");
        let snapshot = control.snapshot().unwrap();
        assert_eq!(snapshot["job"]["state"]["status"], "cancelled");
        assert_eq!(
            snapshot["job"]["progress"],
            json!({"completed":0,"total":2})
        );
        assert_eq!(snapshot["partial_receipt"], result);
        assert!(dir.empty());
    }

    #[test]
    fn running_snapshot_reports_actual_failed_item_before_next_file() {
        let dir = Scratch::new();
        let control = BatchControl::new();
        let input = json!({"items":[dir.item("one.3mf"),dir.item("two.3mf")]});
        let mut first = None;
        let result = execute(&Context::local(), input, &control, |done| {
            let snapshot = control.snapshot().unwrap();
            if done == 0 {
                assert!(snapshot.get("completed_items").is_none());
            } else if done == 1 {
                assert_eq!(
                    snapshot["job"]["progress"],
                    json!({"completed":1,"total":2})
                );
                let items = snapshot["completed_items"].as_array().unwrap();
                assert_eq!(items.len(), 1);
                assert_eq!(items[0]["index"], 0);
                assert_eq!(items[0]["status"], "failed");
                assert!(items[0]["error"]["code"].is_string());
                first = Some(items[0].clone());
                control.request_cancel().unwrap();
                assert_eq!(control.snapshot().unwrap()["completed_items"], json!(items));
            }
        })
        .unwrap();
        assert_eq!(result["items"][0], first.unwrap());
        assert_eq!(result["items"][1]["status"], "not_started");
        let terminal = control.snapshot().unwrap();
        assert!(terminal.get("completed_items").is_none());
        assert_eq!(terminal["partial_receipt"], result);
    }

    #[test]
    fn successful_item_snapshot_is_replaced_by_terminal_receipt() {
        let dir = Scratch::new();
        let control = BatchControl::new();
        control.start().unwrap();
        control.progress(0, 1).unwrap();
        let item = ItemResult {
            index: 0,
            destination: dir.0.join("result.3mf"),
            outcome: Outcome::Succeeded {
                result: json!({"receipt":{"verified":true}}),
            },
        };
        let expected = serde_json::to_value(&item).unwrap();
        control.record_item(&item, 1).unwrap();
        let running = control.snapshot().unwrap();
        assert_eq!(running["job"]["progress"], json!({"completed":1,"total":1}));
        assert_eq!(running["completed_items"], json!([expected.clone()]));
        let terminal_receipt = json!({"total":1,"succeeded":1,"failed":0,"items":[expected]});
        control.finish(&terminal_receipt, false).unwrap();
        let terminal = control.snapshot().unwrap();
        assert_eq!(terminal["job"]["state"]["status"], "succeeded");
        assert_eq!(terminal["job"]["state"]["receipt"], terminal_receipt);
        assert!(terminal.get("completed_items").is_none());
        assert!(terminal["partial_receipt"].is_null());
    }

    #[test]
    fn last_completed_file_wins_pending_cancel_and_preserves_old_shape() {
        let dir = Scratch::new();
        let control = BatchControl::new();
        let input = json!({"items":[dir.item("one.3mf")]});
        let result = execute(&Context::local(), input, &control, |done| {
            if done == 1 {
                control.request_cancel().unwrap();
            }
        })
        .unwrap();
        // The source is deliberately missing. Batch execution completed its
        // report, but the file itself failed; do not conflate the two statuses.
        assert_eq!(result["failed"], 1);
        assert!(result.get("cancelled").is_none());
        assert_eq!(status(&control), "succeeded");
        let snapshot = control.snapshot().unwrap();
        assert_eq!(snapshot["job"]["state"]["receipt"], result);
        assert_eq!(
            snapshot["job"]["progress"],
            json!({"completed":1,"total":1})
        );
        assert!(snapshot["partial_receipt"].is_null());
        assert!(dir.empty());
    }

    #[test]
    fn second_execution_cannot_reuse_a_running_or_finished_handle() {
        let dir = Scratch::new();
        let control = BatchControl::new();
        let input = json!({"items":[dir.item("one.3mf")]});
        let again = input.clone();
        execute(&Context::local(), input, &control, |done| {
            if done == 0 {
                assert_eq!(
                    convert_batch_controlled(&Context::local(), again.clone(), &control)
                        .unwrap_err()
                        .code,
                    "job_transition"
                );
                assert_eq!(status(&control), "running");
            }
        })
        .unwrap();
        assert_eq!(
            convert_batch_controlled(&Context::local(), again, &control)
                .unwrap_err()
                .code,
            "job_transition"
        );
        assert_eq!(status(&control), "succeeded");
    }

    #[test]
    fn actual_oem_conversion_then_cross_thread_cancellation_preserves_output() {
        let Some(bundle) = std::env::var_os("SLICECRAFT_TEST_OEM_BUNDLE") else {
            eprintln!("OEM runtime acceptance not selected; set SLICECRAFT_TEST_OEM_BUNDLE");
            return;
        };
        let dir = Scratch::new();
        let source = dir.0.join("source.3mf");
        let profile = dir.0.join("bundle.json");
        let first = dir.0.join("first.3mf");
        let second = dir.0.join("second.3mf");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/fixtures/bambu-one-color.3mf");
        fs::copy(fixture, &source).unwrap();
        fs::copy(bundle, &profile).unwrap();
        let before = fs::read(&source).unwrap();
        let bundle_before = fs::read(&profile).unwrap();
        let ctx = Context::confined(&dir.0, &dir.0).unwrap();
        let control = BatchControl::new();
        let (ready_tx, ready_rx) = mpsc::channel();
        let (ack_tx, ack_rx) = mpsc::channel();
        let timeout = Duration::from_secs(5);
        let input = json!({"items":[dir.item("first.3mf"),dir.item("second.3mf")]});
        let result = std::thread::scope(|scope| {
            let control_ref = &control;
            let first_ref = &first;
            let second_ref = &second;
            let request_thread = scope.spawn(move || {
                ready_rx.recv_timeout(timeout).unwrap();
                assert_eq!(status(control_ref), "running");
                assert_eq!(
                    control_ref.snapshot().unwrap()["job"]["progress"],
                    json!({"completed":1,"total":2})
                );
                assert!(first_ref.is_file() && !second_ref.exists());
                control_ref.request_cancel().unwrap();
                assert_eq!(status(control_ref), "cancel_requested");
                ack_tx.send(()).unwrap();
            });
            let result = execute(&ctx, input, &control, |done| {
                if done == 1 {
                    ready_tx.send(()).unwrap();
                    ack_rx.recv_timeout(timeout).unwrap();
                }
            })
            .unwrap();
            request_thread.join().unwrap();
            result
        });
        assert_eq!(result["succeeded"], 1);
        assert_eq!(result["failed"], 0);
        assert_eq!(result["cancelled"], 1);
        assert_eq!(result["items"][0]["status"], "succeeded");
        assert!(result["items"][0]["result"]["receipt"].is_object());
        assert_eq!(result["items"][1]["status"], "not_started");
        let snapshot = control.snapshot().unwrap();
        assert_eq!(snapshot["job"]["state"]["status"], "cancelled");
        assert_eq!(
            snapshot["job"]["progress"],
            json!({"completed":1,"total":2})
        );
        assert_eq!(snapshot["partial_receipt"], result);
        let src = call(&ctx, "project_inspect", json!({"source":source})).unwrap();
        let output = call(&ctx, "project_inspect", json!({"source":first})).unwrap();
        for key in ["vertices", "triangles", "objects", "instances"] {
            assert_eq!(src[key], output[key]);
        }
        assert_eq!(output["slice_caches"], 0);
        assert_eq!(fs::read(&source).unwrap(), before);
        assert_eq!(fs::read(&profile).unwrap(), bundle_before);
        assert!(!second.exists());
        eprintln!("ACTUAL_OEM_BATCH_CANCEL_VERIFIED: first converted and reopened; second not started; source/bundle unchanged");
    }
}
