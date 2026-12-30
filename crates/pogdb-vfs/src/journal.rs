//! Append-only log of file changes since the last full image.
//!
//! A commit appends the changed bytes and flushes them, so its cost depends on
//! the change and not on the database size. PostgreSQL keeps its files
//! recoverable at every step, which makes any commit point a valid image.
//!
//! Layout: `HEADER`, image generation (u64), then batches. A batch is a length
//! (u32) and a zstd frame with checksum. Its first byte is 1 if it commits
//! everything before it. The rest are records.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

use anyhow::{Context, Result, bail, ensure};

use crate::{MemVfs, NodeKind, storage::ROOT};

const HEADER: &[u8] = b"POGDB-LOG-1\n";
const START: u64 = HEADER.len() as u64 + 8;
/// Changes of an open transaction move to disk in pieces of this size.
const SPILL: usize = 4 * 1024 * 1024;

pub(crate) enum Change<'a> {
    Write(u64, &'a [u8]),
    Truncate(u64),
    Create(u32),
    Mkdir(u32),
    Symlink(&'a str),
    Remove,
    Rename(&'a str),
    Chmod(u32),
}

#[derive(Debug)]
pub struct Journal {
    file: File,
    len: u64,
    buffer: Vec<u8>,
    /// Records were written to disk without a commit yet.
    spilled: bool,
    error: Option<std::io::Error>,
}

/// Sort spills and temporary relations (`t3_16384`) never need to reach disk.
pub(crate) fn is_persistent(path: &str) -> bool {
    let Some(rest) = path.strip_prefix(ROOT) else {
        return false;
    };
    let name = rest.rsplit('/').next().unwrap_or_default().as_bytes();
    let temporary = name.first() == Some(&b't') && name.get(1).is_some_and(u8::is_ascii_digit);
    (rest.is_empty() || rest.starts_with('/'))
        && rest != "/postmaster.pid"
        && !rest.contains("/pgsql_tmp")
        && !temporary
}

impl Journal {
    /// Start an empty log for the image `generation`.
    pub(crate) fn create(path: &Path, generation: u64) -> Result<Self> {
        let mut file = File::create(path)?;
        file.write_all(HEADER)?;
        file.write_all(&generation.to_le_bytes())?;
        file.sync_all()?;
        Ok(Self {
            file,
            len: START,
            buffer: Vec::new(),
            spilled: false,
            error: None,
        })
    }

    /// Continue a log that `replay` accepted up to `len`.
    pub(crate) fn resume(path: &Path, len: u64) -> Result<Self> {
        let mut file = File::options().read(true).write(true).open(path)?;
        file.set_len(len)?;
        file.seek(SeekFrom::End(0))?;
        Ok(Self {
            file,
            len,
            buffer: Vec::new(),
            spilled: false,
            error: None,
        })
    }

    /// Size on disk.
    pub fn size(&self) -> u64 {
        self.len
    }

    pub fn has_changes(&self) -> bool {
        self.spilled || !self.buffer.is_empty()
    }

    pub(crate) fn record(&mut self, path: &str, change: Change<'_>) {
        let number;
        let (tag, value): (u8, &[u8]) = match change {
            Change::Write(offset, data) => {
                self.start(b'W', path);
                self.buffer.extend_from_slice(&offset.to_le_bytes());
                self.bytes(data);
                return self.spill();
            }
            Change::Truncate(len) => {
                number = len.to_le_bytes();
                (b'T', &number)
            }
            Change::Create(mode) => {
                number = u64::from(mode).to_le_bytes();
                (b'C', &number)
            }
            Change::Mkdir(mode) => {
                number = u64::from(mode).to_le_bytes();
                (b'D', &number)
            }
            Change::Chmod(mode) => {
                number = u64::from(mode).to_le_bytes();
                (b'M', &number)
            }
            Change::Symlink(target) => (b'L', target.as_bytes()),
            Change::Rename(to) => (b'N', to.as_bytes()),
            Change::Remove => (b'R', b""),
        };
        self.start(tag, path);
        self.bytes(value);
    }

    fn start(&mut self, tag: u8, path: &str) {
        self.buffer.push(tag);
        self.bytes(path.as_bytes());
    }

    fn bytes(&mut self, data: &[u8]) {
        self.buffer
            .extend_from_slice(&(data.len() as u32).to_le_bytes());
        self.buffer.extend_from_slice(data);
    }

    fn spill(&mut self) {
        if self.buffer.len() >= SPILL && self.error.is_none() {
            // Reported by the next commit.
            self.error = self.append(false).err();
            self.spilled = true;
        }
    }

    fn append(&mut self, commit: bool) -> std::io::Result<()> {
        let mut encoder = zstd::Encoder::new(vec![0; 4], 1)?;
        encoder.include_checksum(true)?;
        encoder.write_all(&[commit as u8])?;
        encoder.write_all(&self.buffer)?;
        let mut batch = encoder.finish()?;
        let len = batch.len() as u32 - 4;
        batch[..4].copy_from_slice(&len.to_le_bytes());
        self.file.write_all(&batch)?;
        self.len += batch.len() as u64;
        self.buffer.clear();
        self.buffer.shrink_to(SPILL);
        Ok(())
    }

    /// Make every recorded change durable.
    pub fn commit(&mut self) -> Result<()> {
        if let Some(error) = self.error.take() {
            return Err(error).context("cannot write database changes");
        }
        if self.has_changes() {
            self.append(true)
                .and_then(|()| self.file.sync_data())
                .context("cannot write database changes")?;
            self.spilled = false;
        }
        Ok(())
    }
}

/// Apply the committed part of the log at `path`. Returns its length, or `None`
/// if the log is missing or belongs to another image.
pub(crate) fn replay(path: &Path, generation: u64, vfs: &mut MemVfs) -> Result<Option<u64>> {
    if !path.try_exists()? {
        return Ok(None);
    }
    let mut file = std::io::BufReader::new(File::open(path)?);
    let total = file.get_ref().metadata()?.len();
    let mut header = [0; START as usize];
    if total < START {
        return Ok(None);
    }
    file.read_exact(&mut header)?;
    ensure!(header.starts_with(HEADER), "unsupported change log format");
    if header[HEADER.len()..] != generation.to_le_bytes() {
        return Ok(None);
    }
    let mut at = START;
    let mut committed = START;
    let mut damaged = false;
    let mut pending = Vec::new();
    while at + 4 <= total {
        let mut len = [0; 4];
        file.read_exact(&mut len)?;
        let len = u32::from_le_bytes(len) as u64;
        if len == 0 || at + 4 + len > total {
            break;
        }
        let mut frame = vec![0; len as usize];
        file.read_exact(&mut frame)?;
        at += 4 + len;
        match zstd::decode_all(&frame[..]) {
            Ok(batch) if !batch.is_empty() => {
                // An interrupted write leaves damage only after the last commit.
                ensure!(
                    !(damaged && batch[0] == 1),
                    "change log {} is damaged. Restore a snapshot",
                    path.display()
                );
                let commit = batch[0] == 1;
                pending.push(batch);
                if commit && !damaged {
                    for batch in pending.drain(..) {
                        apply(&batch[1..], vfs).context("change log does not match its image")?;
                    }
                    committed = at;
                }
            }
            _ => {
                damaged = true;
                pending.clear();
            }
        }
    }
    Ok(Some(committed))
}

fn apply(mut rest: &[u8], vfs: &mut MemVfs) -> Result<()> {
    fn take<'a>(rest: &mut &'a [u8], len: usize) -> Result<&'a [u8]> {
        let (head, tail) = rest.split_at_checked(len).context("short record")?;
        *rest = tail;
        Ok(head)
    }
    fn bytes<'a>(rest: &mut &'a [u8]) -> Result<&'a [u8]> {
        let len = u32::from_le_bytes(take(rest, 4)?.try_into()?) as usize;
        take(rest, len)
    }
    let number = |value: &[u8]| -> Result<u64> { Ok(u64::from_le_bytes(value.try_into()?)) };
    while !rest.is_empty() {
        let tag = take(&mut rest, 1)?[0];
        let path = std::str::from_utf8(bytes(&mut rest)?)?;
        ensure!(is_persistent(path), "invalid path in change log");
        let offset = match tag {
            b'W' => number(take(&mut rest, 8)?)? as usize,
            _ => 0,
        };
        let value = bytes(&mut rest)?;
        let result = match tag {
            b'W' | b'T' => match vfs.nodes.get_mut(path).map(|node| &mut node.kind) {
                Some(NodeKind::File(data)) => {
                    let data = std::sync::Arc::make_mut(data);
                    if tag == b'W' {
                        data.write(offset, value);
                    } else {
                        data.resize(number(value)? as usize);
                    }
                    Ok(())
                }
                _ => bail!("missing file {path}"),
            },
            b'C' => {
                vfs.insert(
                    path,
                    number(value)? as u32,
                    NodeKind::File(Default::default()),
                );
                Ok(())
            }
            b'D' => {
                vfs.insert(path, number(value)? as u32, NodeKind::Dir);
                Ok(())
            }
            b'L' => vfs.symlink(std::str::from_utf8(value)?, path),
            b'N' => vfs.rename(path, std::str::from_utf8(value)?),
            b'M' => vfs.chmod(path, number(value)? as u32),
            b'R' => vfs.nodes.remove(path).map(drop).ok_or(crate::errno::ENOENT),
            _ => bail!("unknown record in change log"),
        };
        if let Err(code) = result {
            bail!("cannot replay {} on {path}: error {code}", tag as char);
        }
    }
    Ok(())
}
