//! Typed errors. Every error carries a stable machine-readable code that is
//! persisted in the database (`error_code` columns) and used by the UI.
//!
//! Error messages must never contain key material or file contents.

use std::io;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageErrorKind {
    /// Destination not reachable / drive disconnected / marker missing.
    Unavailable,
    /// Not enough space at the destination.
    Full,
    /// Object does not exist at the destination.
    NotFound,
    /// Object exists but does not match the expected hash/size.
    Corrupt,
    /// Object exceeds the destination's per-object limit.
    TooLarge,
    /// Destination asked us to slow down (e.g. Telegram FloodWait).
    RateLimited,
    Other,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),

    #[error("database error: {0}")]
    Db(String),

    #[error("authentication failed: data was tampered with, corrupted, or the key is wrong")]
    AuthenticationFailed,

    #[error("wrong password or recovery key")]
    WrongPassword,

    #[error("cryptographic error: {0}")]
    Crypto(String),

    #[error("integrity check failed: {0}")]
    Integrity(String),

    #[error("corrupt data: {0}")]
    Corrupt(String),

    #[error("source file changed during backup: {0}")]
    SourceChanged(String),

    #[error("storage error ({kind:?}): {message}")]
    Storage {
        kind: StorageErrorKind,
        message: String,
    },

    #[error("local disk full: {0}")]
    LocalDiskFull(String),

    #[error("invalid state transition {from} -> {to}")]
    InvalidTransition { from: String, to: String },

    #[error("not found: {0}")]
    NotFound(String),

    #[error("invalid input: {0}")]
    InvalidInput(String),

    #[error("operation interrupted: {0}")]
    Interrupted(String),

    #[error("unsupported protocol version {0}")]
    UnsupportedVersion(u16),
}

impl Error {
    pub fn storage(kind: StorageErrorKind, message: impl Into<String>) -> Self {
        Error::Storage {
            kind,
            message: message.into(),
        }
    }

    pub fn db(e: impl std::fmt::Display) -> Self {
        Error::Db(e.to_string())
    }

    /// Stable code persisted in the database.
    pub fn code(&self) -> ErrorCode {
        match self {
            Error::Io(e) if is_disk_full(e) => ErrorCode::LocalDiskFull,
            Error::Io(_) => ErrorCode::Io,
            Error::Db(_) => ErrorCode::Database,
            Error::AuthenticationFailed => ErrorCode::AuthenticationFailed,
            Error::WrongPassword => ErrorCode::WrongPassword,
            Error::Crypto(_) => ErrorCode::Crypto,
            Error::Integrity(_) => ErrorCode::IntegrityFailed,
            Error::Corrupt(_) => ErrorCode::Corrupt,
            Error::SourceChanged(_) => ErrorCode::SourceChanged,
            Error::Storage { kind, .. } => match kind {
                StorageErrorKind::Unavailable => ErrorCode::StorageUnavailable,
                StorageErrorKind::Full => ErrorCode::StorageFull,
                StorageErrorKind::NotFound => ErrorCode::StorageNotFound,
                StorageErrorKind::Corrupt => ErrorCode::StorageCorrupt,
                StorageErrorKind::TooLarge => ErrorCode::StorageTooLarge,
                StorageErrorKind::RateLimited => ErrorCode::StorageRateLimited,
                StorageErrorKind::Other => ErrorCode::StorageOther,
            },
            Error::LocalDiskFull(_) => ErrorCode::LocalDiskFull,
            Error::InvalidTransition { .. } => ErrorCode::InvalidTransition,
            Error::NotFound(_) => ErrorCode::NotFound,
            Error::InvalidInput(_) => ErrorCode::InvalidInput,
            Error::Interrupted(_) => ErrorCode::Interrupted,
            Error::UnsupportedVersion(_) => ErrorCode::UnsupportedVersion,
        }
    }

    /// Whether retrying later can plausibly succeed without user action.
    pub fn is_transient(&self) -> bool {
        matches!(
            self.code(),
            ErrorCode::Io
                | ErrorCode::StorageUnavailable
                | ErrorCode::StorageRateLimited
                | ErrorCode::StorageOther
                | ErrorCode::StorageCorrupt
                | ErrorCode::Interrupted
        )
    }
}

fn is_disk_full(e: &io::Error) -> bool {
    // ENOSPC on Unix is 28; ERROR_DISK_FULL (112) / ERROR_HANDLE_DISK_FULL (39) on Windows.
    #[cfg(unix)]
    let full = e.raw_os_error() == Some(28);
    #[cfg(windows)]
    let full = matches!(e.raw_os_error(), Some(112) | Some(39));
    #[cfg(not(any(unix, windows)))]
    let full = false;
    full || e.kind() == io::ErrorKind::StorageFull
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorCode {
    Io,
    Database,
    AuthenticationFailed,
    WrongPassword,
    Crypto,
    IntegrityFailed,
    Corrupt,
    SourceChanged,
    StorageUnavailable,
    StorageFull,
    StorageNotFound,
    StorageCorrupt,
    StorageTooLarge,
    StorageRateLimited,
    StorageOther,
    LocalDiskFull,
    InvalidTransition,
    NotFound,
    InvalidInput,
    Interrupted,
    UnsupportedVersion,
}

impl ErrorCode {
    pub fn as_str(&self) -> &'static str {
        match self {
            ErrorCode::Io => "IO",
            ErrorCode::Database => "DATABASE",
            ErrorCode::AuthenticationFailed => "AUTH_FAILED",
            ErrorCode::WrongPassword => "WRONG_PASSWORD",
            ErrorCode::Crypto => "CRYPTO",
            ErrorCode::IntegrityFailed => "INTEGRITY_FAILED",
            ErrorCode::Corrupt => "CORRUPT",
            ErrorCode::SourceChanged => "SOURCE_CHANGED",
            ErrorCode::StorageUnavailable => "STORAGE_UNAVAILABLE",
            ErrorCode::StorageFull => "STORAGE_FULL",
            ErrorCode::StorageNotFound => "STORAGE_NOT_FOUND",
            ErrorCode::StorageCorrupt => "STORAGE_CORRUPT",
            ErrorCode::StorageTooLarge => "STORAGE_TOO_LARGE",
            ErrorCode::StorageRateLimited => "STORAGE_RATE_LIMITED",
            ErrorCode::StorageOther => "STORAGE_OTHER",
            ErrorCode::LocalDiskFull => "LOCAL_DISK_FULL",
            ErrorCode::InvalidTransition => "INVALID_TRANSITION",
            ErrorCode::NotFound => "NOT_FOUND",
            ErrorCode::InvalidInput => "INVALID_INPUT",
            ErrorCode::Interrupted => "INTERRUPTED",
            ErrorCode::UnsupportedVersion => "UNSUPPORTED_VERSION",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn storage_unavailable_is_transient_but_integrity_is_not() {
        assert!(Error::storage(StorageErrorKind::Unavailable, "x").is_transient());
        assert!(!Error::Integrity("x".into()).is_transient());
        assert!(!Error::SourceChanged("x".into()).is_transient());
        assert!(!Error::WrongPassword.is_transient());
    }

    #[test]
    fn error_messages_are_generic_for_auth_failures() {
        let msg = Error::AuthenticationFailed.to_string();
        assert!(!msg.contains("key="));
    }
}
