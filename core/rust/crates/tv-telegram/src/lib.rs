//! Telegram storage adapter (docs/TELEGRAM_INTEGRATION.md).
//!
//! * Uses ONLY the official TDLib JSON interface (`td_create_client_id`,
//!   `td_send`, `td_receive`, `td_execute`) — never the Bot API and never
//!   unofficial endpoints.
//! * Each encrypted object (chunk / manifest / vault header) is one document
//!   message in a private channel owned by the user. Captions carry only an
//!   opaque tag derived from the vault id and the object key.
//! * Telegram never sees keys, file names or plaintext.

mod client;
mod naming;
mod provider;

pub use client::{execute, map_td_error, AuthState, TdClient};
pub use naming::{caption_for, search_word_for, TelegramLocator};
pub use provider::{account, TelegramProvider};

/// Telegram's documented per-file limit for user accounts is 2 GB (4 GB with
/// Premium). TeleVault keeps every object far below it; this bound only
/// guards the chunk-size calculation.
pub const MAX_OBJECT_SIZE: u64 = 1536 * 1024 * 1024;
