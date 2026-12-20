use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use tv_core::{Error, Result};

use crate::ChunkPlan;

/// Reads one chunk at a time from a seekable source into a reusable buffer.
pub struct ChunkReader<R: Read + Seek> {
    src: R,
    plan: ChunkPlan,
    buf: Vec<u8>,
}

impl ChunkReader<File> {
    pub fn open(path: &Path, plan: ChunkPlan) -> Result<Self> {
        let f = File::open(path)?;
        let actual = f.metadata()?.len();
        if actual != plan.file_size {
            return Err(Error::SourceChanged(format!(
                "expected {} bytes, file now has {actual}",
                plan.file_size
            )));
        }
        Ok(Self::new(f, plan))
    }
}

impl<R: Read + Seek> ChunkReader<R> {
    pub fn new(src: R, plan: ChunkPlan) -> Self {
        Self {
            src,
            plan,
            buf: Vec::new(),
        }
    }

    pub fn plan(&self) -> &ChunkPlan {
        &self.plan
    }

    /// Read chunk `index`. The returned slice is valid until the next call.
    /// A short read (file truncated since planning) is reported as
    /// [`Error::SourceChanged`], never silently accepted.
    pub fn read_chunk(&mut self, index: u64) -> Result<&mut [u8]> {
        let len = self.plan.len(index)? as usize;
        self.src.seek(SeekFrom::Start(self.plan.offset(index)))?;
        self.buf.resize(len, 0);
        let mut filled = 0;
        while filled < len {
            match self.src.read(&mut self.buf[filled..len]) {
                Ok(0) => {
                    return Err(Error::SourceChanged(format!(
                        "file ended early at chunk {index} ({filled}/{len} bytes)"
                    )))
                }
                Ok(n) => filled += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e.into()),
            }
        }
        Ok(&mut self.buf[..len])
    }

    /// Capacity of the internal buffer — used by tests to prove that memory
    /// stays bounded by one chunk.
    pub fn buffer_capacity(&self) -> usize {
        self.buf.capacity()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn reads_every_chunk_in_any_order() {
        let data: Vec<u8> = (0..10_000u32).map(|i| (i % 253) as u8).collect();
        let plan = ChunkPlan::new_unchecked(data.len() as u64, 1024);
        let mut r = ChunkReader::new(Cursor::new(data.clone()), plan);
        let n = plan.chunk_count();
        assert_eq!(n, 10);
        // out-of-order access (resume from the middle)
        for i in (0..n).rev() {
            let c = r.read_chunk(i).unwrap().to_vec();
            let off = plan.offset(i) as usize;
            assert_eq!(c, data[off..off + c.len()]);
        }
        assert!(r.buffer_capacity() <= 1024 * 2);
        assert!(r.read_chunk(n).is_err());
    }

    #[test]
    fn truncated_source_is_detected() {
        let plan = ChunkPlan::new_unchecked(100, 64);
        let mut r = ChunkReader::new(Cursor::new(vec![0u8; 80]), plan);
        r.read_chunk(0).unwrap();
        assert!(matches!(r.read_chunk(1), Err(Error::SourceChanged(_))));
    }
}
