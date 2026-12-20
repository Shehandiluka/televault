use tv_core::protocol::{MAX_CHUNK_SIZE, MIN_CHUNK_SIZE};
use tv_core::{Error, Result};

/// Fixed-size chunk layout for one file version. The last chunk may be short.
/// An empty file has zero chunks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChunkPlan {
    pub file_size: u64,
    pub chunk_size: u64,
}

impl ChunkPlan {
    pub fn new(file_size: u64, chunk_size: u64) -> Result<Self> {
        if !(MIN_CHUNK_SIZE..=MAX_CHUNK_SIZE).contains(&chunk_size) {
            return Err(Error::InvalidInput(format!(
                "chunk size {chunk_size} outside [{MIN_CHUNK_SIZE}, {MAX_CHUNK_SIZE}]"
            )));
        }
        Ok(Self {
            file_size,
            chunk_size,
        })
    }

    /// Test-only constructor that allows tiny chunk sizes.
    #[doc(hidden)]
    pub fn new_unchecked(file_size: u64, chunk_size: u64) -> Self {
        assert!(chunk_size > 0);
        Self {
            file_size,
            chunk_size,
        }
    }

    pub fn chunk_count(&self) -> u64 {
        self.file_size.div_ceil(self.chunk_size)
    }

    pub fn offset(&self, index: u64) -> u64 {
        index * self.chunk_size
    }

    pub fn len(&self, index: u64) -> Result<u64> {
        if index >= self.chunk_count() {
            return Err(Error::InvalidInput(format!(
                "chunk index {index} out of range"
            )));
        }
        Ok((self.file_size - self.offset(index)).min(self.chunk_size))
    }

    pub fn is_empty(&self) -> bool {
        self.file_size == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const MIB: u64 = 1024 * 1024;
    const GIB: u64 = 1024 * MIB;

    #[test]
    fn boundaries() {
        let cs = 8 * MIB;
        let p = ChunkPlan::new(0, cs).unwrap();
        assert_eq!(p.chunk_count(), 0);
        assert!(p.len(0).is_err());

        let p = ChunkPlan::new(1, cs).unwrap();
        assert_eq!((p.chunk_count(), p.len(0).unwrap()), (1, 1));

        let p = ChunkPlan::new(cs, cs).unwrap();
        assert_eq!((p.chunk_count(), p.len(0).unwrap()), (1, cs));

        let p = ChunkPlan::new(cs + 1, cs).unwrap();
        assert_eq!(p.chunk_count(), 2);
        assert_eq!(p.len(1).unwrap(), 1);
        assert_eq!(p.offset(1), cs);
    }

    #[test]
    fn huge_files_simulated() {
        for (size, cs) in [
            (100 * MIB, 8 * MIB),
            (2 * GIB, 8 * MIB),
            (10 * GIB, 8 * MIB),
            (50 * GIB, 8 * MIB),
            (50 * GIB + 3, 64 * MIB),
            (2 * 1024 * GIB, 64 * MIB), // 2 TiB
        ] {
            let p = ChunkPlan::new(size, cs).unwrap();
            let n = p.chunk_count();
            let total: u64 = (0..n).map(|i| p.len(i).unwrap()).sum();
            assert_eq!(total, size);
            // contiguous and ordered
            assert_eq!(p.offset(n - 1) + p.len(n - 1).unwrap(), size);
        }
        assert_eq!(
            ChunkPlan::new(50 * GIB, 8 * MIB).unwrap().chunk_count(),
            6400
        );
    }

    #[test]
    fn invalid_chunk_sizes_rejected() {
        assert!(ChunkPlan::new(10, 0).is_err());
        assert!(ChunkPlan::new(10, 1024).is_err());
        assert!(ChunkPlan::new(10, 1024 * MIB).is_err());
    }
}
