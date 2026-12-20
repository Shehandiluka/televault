//! Job state machines. Transitions not listed here are rejected.

use std::fmt;
use std::str::FromStr;
use tv_core::{Error, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum JobStatus {
    Pending,
    Scanning,
    Hashing,
    Encrypting,
    Chunking,
    Uploading,
    Verifying,
    Completed,
    Paused,
    Failed,
    Cancelled,
    WaitingForStorage,
    WaitingForNetwork,
}

use JobStatus::*;

pub const ALL_JOB_STATUSES: &[JobStatus] = &[
    Pending,
    Scanning,
    Hashing,
    Encrypting,
    Chunking,
    Uploading,
    Verifying,
    Completed,
    Paused,
    Failed,
    Cancelled,
    WaitingForStorage,
    WaitingForNetwork,
];

impl JobStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Pending => "Pending",
            Scanning => "Scanning",
            Hashing => "Hashing",
            Encrypting => "Encrypting",
            Chunking => "Chunking",
            Uploading => "Uploading",
            Verifying => "Verifying",
            Completed => "Completed",
            Paused => "Paused",
            Failed => "Failed",
            Cancelled => "Cancelled",
            WaitingForStorage => "WaitingForStorage",
            WaitingForNetwork => "WaitingForNetwork",
        }
    }

    /// States in which a worker is actively processing the job. If the
    /// process dies, a job can be left in one of these; startup recovery
    /// moves it back to Pending (all progress is per-chunk and durable).
    pub fn is_active(&self) -> bool {
        matches!(
            self,
            Scanning | Hashing | Encrypting | Chunking | Uploading | Verifying
        )
    }

    pub fn is_terminal(&self) -> bool {
        matches!(self, Completed | Cancelled)
    }

    pub fn can_transition_to(&self, to: JobStatus) -> bool {
        if *self == to {
            return false;
        }
        match (self, to) {
            // user controls
            (s, Paused) => !s.is_terminal() && *s != Failed,
            (s, Cancelled) => !s.is_terminal(),
            // start / resume / retry / crash recovery
            (Pending, s) => {
                s.is_active() || matches!(s, Failed | WaitingForStorage | WaitingForNetwork)
            }
            (Paused | Failed | WaitingForStorage | WaitingForNetwork | Cancelled, Pending) => true,
            (s, Pending) if s.is_active() => true,
            // pipeline progression
            (Scanning, Hashing)
            | (Hashing, Chunking)
            | (Hashing, Uploading)
            | (Chunking, Encrypting)
            | (Encrypting, Uploading)
            | (Uploading, Verifying)
            | (Verifying, Completed) => true,
            // verification found a missing/corrupt chunk -> re-upload
            (Verifying, Uploading) => true,
            // failures and waiting from any active state
            (s, Failed | WaitingForStorage | WaitingForNetwork) if s.is_active() => true,
            (WaitingForStorage | WaitingForNetwork, Failed) => true,
            _ => false,
        }
    }
}

impl fmt::Display for JobStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for JobStatus {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self> {
        ALL_JOB_STATUSES
            .iter()
            .copied()
            .find(|x| x.as_str() == s)
            .ok_or_else(|| Error::Corrupt(format!("unknown job status {s}")))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestoreStatus {
    Pending,
    Downloading,
    Verifying,
    Completed,
    Failed,
    Paused,
    Cancelled,
}

impl RestoreStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            RestoreStatus::Pending => "Pending",
            RestoreStatus::Downloading => "Downloading",
            RestoreStatus::Verifying => "Verifying",
            RestoreStatus::Completed => "Completed",
            RestoreStatus::Failed => "Failed",
            RestoreStatus::Paused => "Paused",
            RestoreStatus::Cancelled => "Cancelled",
        }
    }

    pub fn can_transition_to(&self, to: RestoreStatus) -> bool {
        use RestoreStatus as R;
        matches!(
            (self, to),
            (R::Pending, R::Downloading)
                | (R::Downloading, R::Verifying)
                | (R::Verifying, R::Completed)
                | (R::Pending | R::Downloading | R::Verifying, R::Failed)
                | (R::Pending | R::Downloading | R::Verifying, R::Paused)
                | (
                    R::Downloading | R::Verifying | R::Paused | R::Failed,
                    R::Pending
                )
                | (
                    R::Pending | R::Downloading | R::Verifying | R::Paused | R::Failed,
                    R::Cancelled
                )
        )
    }
}

impl FromStr for RestoreStatus {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self> {
        use RestoreStatus as R;
        [
            R::Pending,
            R::Downloading,
            R::Verifying,
            R::Completed,
            R::Failed,
            R::Paused,
            R::Cancelled,
        ]
        .into_iter()
        .find(|x| x.as_str() == s)
        .ok_or_else(|| Error::Corrupt(format!("unknown restore status {s}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_names() {
        for s in ALL_JOB_STATUSES {
            assert_eq!(s.as_str().parse::<JobStatus>().unwrap(), *s);
        }
    }

    #[test]
    fn key_transitions() {
        assert!(Pending.can_transition_to(Uploading));
        assert!(Uploading.can_transition_to(Verifying));
        assert!(Verifying.can_transition_to(Completed));
        assert!(Uploading.can_transition_to(Paused));
        assert!(Paused.can_transition_to(Pending));
        assert!(Failed.can_transition_to(Pending));
        assert!(Uploading.can_transition_to(WaitingForStorage));
        assert!(Uploading.can_transition_to(Pending)); // crash recovery
    }

    #[test]
    fn forbidden_transitions() {
        // never complete without verification
        assert!(!Uploading.can_transition_to(Completed));
        assert!(!Pending.can_transition_to(Completed));
        assert!(!Failed.can_transition_to(Completed));
        // terminal states stay terminal
        assert!(!Completed.can_transition_to(Pending));
        assert!(!Completed.can_transition_to(Failed));
        assert!(!Completed.can_transition_to(Paused));
        assert!(!Uploading.can_transition_to(Uploading));
        // restore: never complete without verifying
        assert!(!RestoreStatus::Downloading.can_transition_to(RestoreStatus::Completed));
        assert!(!RestoreStatus::Completed.can_transition_to(RestoreStatus::Pending));
    }
}
