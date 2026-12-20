//! Streaming chunker + encrypted chunk object format (docs/CHUNKING_PROTOCOL.md).
//!
//! * [`ChunkPlan`] is pure arithmetic: how many chunks a file of a given size
//!   has, and each chunk's offset/length. It is exercised for 50 GB+ sizes.
//! * [`ChunkReader`] reads exactly one chunk at a time into a reusable buffer,
//!   seeking to any chunk index (needed to resume). Memory = one chunk.
//! * [`seal_chunk`] / [`open_chunk`] produce/consume the self-describing
//!   encrypted object stored at destinations.

mod plan;
mod reader;
mod sealed;

pub use plan::ChunkPlan;
pub use reader::ChunkReader;
pub use sealed::{open_chunk, parse_header, seal_chunk, ChunkBinding, ChunkHeader, SealedChunk};
