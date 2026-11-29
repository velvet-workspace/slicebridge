#[path = "../src/job_state.rs"]
mod job_state;

use job_state::{Job, JobState, JobStatus, TransitionError};
use serde_json::json;

type TestJob = Job<String, String>;

#[test]
fn queued_cancel_prevents_start_and_is_terminal() {
    let mut job = TestJob::default();
    assert_eq!(job.status(), JobStatus::Queued);
    assert_eq!(
        job.succeed("fake".into()),
        Err(TransitionError::InvalidState)
    );
    assert_eq!(job.acknowledge_cancel(), Err(TransitionError::InvalidState));
    job.request_cancel().unwrap();
    assert!(job.is_terminal());
    assert!(!job.is_cancel_requested());
    assert_eq!(job.status(), JobStatus::Cancelled);
    assert_eq!(job.start(), Err(TransitionError::InvalidState));
    assert_eq!(job.fail("late".into()), Err(TransitionError::InvalidState));
}

#[test]
fn progress_is_bounded_monotonic_and_unchanged_after_rejected_updates() {
    let mut job = TestJob::new();
    assert_eq!(
        job.report_progress(0, 3),
        Err(TransitionError::InvalidState)
    );
    job.start().unwrap();
    assert_eq!(job.start(), Err(TransitionError::InvalidState));
    assert_eq!(
        job.report_progress(0, 0),
        Err(TransitionError::InvalidProgress)
    );
    job.report_progress(1, 3).unwrap();
    assert_eq!(
        job.report_progress(4, 3),
        Err(TransitionError::InvalidProgress)
    );
    assert_eq!(
        job.report_progress(0, 3),
        Err(TransitionError::ProgressRegressed)
    );
    assert_eq!(
        job.report_progress(2, 4),
        Err(TransitionError::TotalChanged)
    );
    let progress = job.progress().unwrap();
    assert_eq!(progress.completed(), 1);
    assert_eq!(progress.total(), 3);
    job.report_progress(3, 3).unwrap();
    job.succeed("verified-output".into()).unwrap();
    assert_eq!(
        job.report_progress(3, 3),
        Err(TransitionError::InvalidState)
    );
    assert_eq!(job.request_cancel(), Err(TransitionError::InvalidState));
}

#[test]
fn running_cancel_remains_pending_until_acknowledged() {
    let mut job = TestJob::new();
    job.start().unwrap();
    assert_eq!(job.acknowledge_cancel(), Err(TransitionError::InvalidState));
    job.report_progress(1, 3).unwrap();
    job.request_cancel().unwrap();
    job.request_cancel().unwrap();
    assert!(job.is_cancel_requested());
    assert!(!job.is_terminal());
    job.report_progress(2, 3).unwrap();
    job.acknowledge_cancel().unwrap();
    assert!(job.is_terminal());
    assert_eq!(job.status(), JobStatus::Cancelled);
    assert_eq!(
        job.succeed("late".into()),
        Err(TransitionError::InvalidState)
    );
    assert_eq!(job.progress().unwrap().completed(), 2);
}

#[test]
fn actual_completion_or_failure_can_win_cancellation_race() {
    let mut success = TestJob::new();
    success.start().unwrap();
    success.request_cancel().unwrap();
    success.succeed("actual-receipt".into()).unwrap();
    assert_eq!(
        success.state(),
        &JobState::Succeeded {
            receipt: "actual-receipt".to_owned()
        }
    );
    assert_eq!(
        success.acknowledge_cancel(),
        Err(TransitionError::InvalidState)
    );
    assert_eq!(
        serde_json::to_value(&success).unwrap(),
        json!({"state":{"status":"succeeded","receipt":"actual-receipt"},"progress":null})
    );

    let mut failure = TestJob::new();
    failure.start().unwrap();
    failure.request_cancel().unwrap();
    failure.fail("write failed".into()).unwrap();
    assert_eq!(failure.status(), JobStatus::Failed);
    assert_eq!(
        failure.state(),
        &JobState::Failed {
            error: "write failed".to_owned()
        }
    );
    assert_eq!(
        failure.succeed("late".into()),
        Err(TransitionError::InvalidState)
    );
}
