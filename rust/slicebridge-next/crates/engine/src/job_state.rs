//! Transport-neutral lifecycle for a single cooperatively cancellable job.
//! A cancel request is not evidence that execution stopped.
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    Queued,
    Running,
    CancelRequested,
    Succeeded,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct JobProgress {
    completed: u64,
    total: u64,
}

impl JobProgress {
    pub fn completed(self) -> u64 {
        self.completed
    }

    pub fn total(self) -> u64 {
        self.total
    }
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum JobState<R, E> {
    Queued,
    Running,
    CancelRequested,
    Succeeded { receipt: R },
    Failed { error: E },
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TransitionError {
    InvalidState,
    InvalidProgress,
    ProgressRegressed,
    TotalChanged,
}

#[derive(Debug, Serialize)]
pub struct Job<R, E> {
    state: JobState<R, E>,
    progress: Option<JobProgress>,
}

impl<R, E> Default for Job<R, E> {
    fn default() -> Self {
        Self::new()
    }
}

impl<R, E> Job<R, E> {
    pub fn new() -> Self {
        Self {
            state: JobState::Queued,
            progress: None,
        }
    }

    pub fn status(&self) -> JobStatus {
        match &self.state {
            JobState::Queued => JobStatus::Queued,
            JobState::Running => JobStatus::Running,
            JobState::CancelRequested => JobStatus::CancelRequested,
            JobState::Succeeded { .. } => JobStatus::Succeeded,
            JobState::Failed { .. } => JobStatus::Failed,
            JobState::Cancelled => JobStatus::Cancelled,
        }
    }

    pub fn state(&self) -> &JobState<R, E> {
        &self.state
    }

    pub fn progress(&self) -> Option<JobProgress> {
        self.progress
    }

    pub fn is_cancel_requested(&self) -> bool {
        self.status() == JobStatus::CancelRequested
    }

    pub fn is_terminal(&self) -> bool {
        matches!(
            self.status(),
            JobStatus::Succeeded | JobStatus::Failed | JobStatus::Cancelled
        )
    }

    pub fn start(&mut self) -> Result<(), TransitionError> {
        if self.status() != JobStatus::Queued {
            return Err(TransitionError::InvalidState);
        }
        self.state = JobState::Running;
        Ok(())
    }

    pub fn report_progress(&mut self, completed: u64, total: u64) -> Result<(), TransitionError> {
        if !self.is_executing() {
            return Err(TransitionError::InvalidState);
        }
        if total == 0 || completed > total {
            return Err(TransitionError::InvalidProgress);
        }
        if let Some(previous) = self.progress {
            if total != previous.total {
                return Err(TransitionError::TotalChanged);
            }
            if completed < previous.completed {
                return Err(TransitionError::ProgressRegressed);
            }
        }
        self.progress = Some(JobProgress { completed, total });
        Ok(())
    }

    /// Cancelling a queued job prevents it from starting. A running job is
    /// only asked to cancel; the executor must acknowledge a safe stop.
    pub fn request_cancel(&mut self) -> Result<(), TransitionError> {
        match self.status() {
            JobStatus::Queued => self.state = JobState::Cancelled,
            JobStatus::Running => self.state = JobState::CancelRequested,
            JobStatus::CancelRequested => {}
            _ => return Err(TransitionError::InvalidState),
        }
        Ok(())
    }

    pub fn acknowledge_cancel(&mut self) -> Result<(), TransitionError> {
        if self.status() != JobStatus::CancelRequested {
            return Err(TransitionError::InvalidState);
        }
        self.state = JobState::Cancelled;
        Ok(())
    }

    /// A real completed result wins over a pending cancellation request.
    /// This function never synthesizes a receipt or advances progress.
    pub fn succeed(&mut self, receipt: R) -> Result<(), TransitionError> {
        if !self.is_executing() {
            return Err(TransitionError::InvalidState);
        }
        self.state = JobState::Succeeded { receipt };
        Ok(())
    }

    pub fn fail(&mut self, error: E) -> Result<(), TransitionError> {
        if !self.is_executing() {
            return Err(TransitionError::InvalidState);
        }
        self.state = JobState::Failed { error };
        Ok(())
    }

    fn is_executing(&self) -> bool {
        matches!(
            self.status(),
            JobStatus::Running | JobStatus::CancelRequested
        )
    }
}
