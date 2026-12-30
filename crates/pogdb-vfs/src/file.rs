//! File contents in fixed chunks, so a snapshot shares everything it does not change.

use std::sync::{Arc, LazyLock};

const CHUNK: usize = 64 * 1024;
static ZEROS: [u8; CHUNK] = [0; CHUNK];

/// At most `CHUNK` bytes. Missing bytes at the end are zero, so small files stay
/// small and preallocated space costs nothing.
type Chunk = Arc<Vec<u8>>;

static EMPTY: LazyLock<Chunk> = LazyLock::new(Chunk::default);

#[derive(Debug, Clone, Default)]
pub struct FileData {
    len: usize,
    chunks: Vec<Chunk>,
}

impl FileData {
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Copy bytes at `offset` into `buf`. Returns how many exist there.
    pub fn read(&self, offset: usize, buf: &mut [u8]) -> usize {
        let count = self.len.saturating_sub(offset).min(buf.len());
        let mut done = 0;
        while done < count {
            let at = offset + done;
            let start = at % CHUNK;
            let n = (CHUNK - start).min(count - done);
            let chunk = &self.chunks[at / CHUNK];
            let stored = chunk.get(start..).unwrap_or_default();
            let stored = &stored[..stored.len().min(n)];
            buf[done..done + stored.len()].copy_from_slice(stored);
            buf[done + stored.len()..done + n].fill(0);
            done += n;
        }
        count
    }

    pub fn write(&mut self, offset: usize, data: &[u8]) {
        let end = offset + data.len();
        if end > self.len {
            self.resize(end);
        }
        let mut done = 0;
        while done < data.len() {
            let at = offset + done;
            let start = at % CHUNK;
            let n = (CHUNK - start).min(data.len() - done);
            let source = &data[done..done + n];
            let chunk = &mut self.chunks[at / CHUNK];
            if chunk.len() > start || source.iter().any(|b| *b != 0) {
                let chunk = Arc::make_mut(chunk);
                if chunk.len() < start + n {
                    chunk.resize(start + n, 0);
                }
                chunk[start..start + n].copy_from_slice(source);
            }
            done += n;
        }
    }

    pub fn resize(&mut self, len: usize) {
        self.chunks.resize(len.div_ceil(CHUNK), EMPTY.clone());
        if len < self.len
            && len % CHUNK != 0
            && let Some(last) = self.chunks.last_mut()
            && last.len() > len % CHUNK
        {
            Arc::make_mut(last).truncate(len % CHUNK);
        }
        self.len = len;
    }

    /// Contents in order, without copying.
    pub fn slices(&self) -> impl Iterator<Item = &[u8]> {
        self.chunks.iter().enumerate().flat_map(|(i, chunk)| {
            let len = (self.len - i * CHUNK).min(CHUNK);
            [chunk.as_slice(), &ZEROS[chunk.len()..len]]
        })
    }

    pub fn to_vec(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.len);
        self.slices().for_each(|s| out.extend_from_slice(s));
        out
    }
}

impl From<&[u8]> for FileData {
    fn from(data: &[u8]) -> Self {
        let mut file = Self::default();
        file.write(0, data);
        file
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_a_plain_vector() {
        let mut file = FileData::default();
        let mut plain: Vec<u8> = Vec::new();
        let mut seed = 7u64;
        let mut next = |limit: usize| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) as usize % limit
        };
        for step in 0..600 {
            if step % 5 == 4 {
                let len = next(4 * CHUNK);
                file.resize(len);
                plain.resize(len, 0);
            } else {
                let (offset, len) = (next(3 * CHUNK), next(CHUNK + 9));
                let data = vec![(step % 3) as u8; len];
                file.write(offset, &data);
                if plain.len() < offset + len {
                    plain.resize(offset + len, 0);
                }
                plain[offset..offset + len].copy_from_slice(&data);
            }
            assert_eq!(file.len(), plain.len());
            let (offset, mut buf) = (next(4 * CHUNK), vec![9; next(2 * CHUNK)]);
            let n = file.read(offset, &mut buf);
            assert_eq!(&buf[..n], plain.get(offset..offset + n).unwrap_or_default());
        }
        assert_eq!(file.to_vec(), plain);
    }
}
