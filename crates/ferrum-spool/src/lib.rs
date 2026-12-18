//! Store-and-forward on local disk.
//!
//! A [`Spool`] is a first-in, first-out queue of records in a directory. It is
//! used for data that must not be lost when a database is unreachable: process
//! samples, alarm transitions and audit events. The writer appends records while
//! the database is down; when it is back, the consumer reads the oldest records
//! with [`Spool::peek`], stores them, and only then removes them with
//! [`Spool::commit`]. A crash between those two steps means the records are
//! stored twice at worst, never lost.
//!
//! On disk:
//!
//! * records live in segment files `<seq>.seg` (16 hex digits), each record a
//!   frame `[len: u32 LE][crc32: u32 LE][len bytes of JSON]`;
//! * a new segment starts when the current one reaches
//!   [`SpoolConfig::segment_bytes`], and every time the spool is opened, so a
//!   torn write from a crash only affects the tail of an old segment;
//! * the file `cursor` holds the read position (`<seq> <offset>`);
//! * fully read segments are deleted on commit;
//! * when the spool grows beyond [`SpoolConfig::max_bytes`], the oldest
//!   segments are deleted and counted in [`SpoolStats::dropped_bytes`].
//!
//! The I/O is synchronous: appends are batched by the callers (one append per
//! flush interval), so the calls are short.

use serde::de::DeserializeOwned;
use serde::Serialize;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use tracing::{info, warn};

const HEADER: u64 = 8;
/// A frame larger than this is treated as corruption (a sane record is a few hundred bytes).
const MAX_FRAME: u32 = 64 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct SpoolConfig {
    /// Start a new segment file beyond this size.
    pub segment_bytes: u64,
    /// Delete the oldest segments beyond this total size.
    pub max_bytes: u64,
    /// `fsync` after every append. Costs a disk flush per append; on by default
    /// because the spool exists to survive failures.
    pub sync: bool,
}

impl Default for SpoolConfig {
    fn default() -> Self {
        Self {
            segment_bytes: 64 * 1024 * 1024,
            max_bytes: 10 * 1024 * 1024 * 1024,
            sync: true,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SpoolStats {
    /// Bytes on disk not yet committed (approximate: includes the read part of the oldest segment).
    pub bytes: u64,
    /// Bytes deleted because the spool was full.
    pub dropped_bytes: u64,
    /// Records skipped because they were damaged (torn write or bad checksum).
    pub corrupt: u64,
}

/// Position after a peeked batch; pass it to [`Spool::commit`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Position {
    seq: u64,
    offset: u64,
}

pub struct Spool {
    dir: PathBuf,
    cfg: SpoolConfig,
    /// Segment sequence numbers on disk, oldest first. The last one is being written.
    segments: Vec<u64>,
    writer: BufWriter<File>,
    write_seq: u64,
    write_len: u64,
    read: Position,
    stats: SpoolStats,
}

impl Spool {
    /// Open (or create) the spool in `dir`.
    pub fn open(dir: impl Into<PathBuf>, cfg: SpoolConfig) -> io::Result<Spool> {
        let dir = dir.into();
        fs::create_dir_all(&dir)?;
        let mut segments = Vec::new();
        for entry in fs::read_dir(&dir)? {
            let name = entry?.file_name();
            let Some(name) = name.to_str() else { continue };
            if let Some(seq) = name
                .strip_suffix(".seg")
                .and_then(|s| u64::from_str_radix(s, 16).ok())
            {
                segments.push(seq);
            }
        }
        segments.sort_unstable();
        let mut read = read_cursor(&dir).unwrap_or(Position { seq: 0, offset: 0 });
        // The cursor may point at a segment that was deleted (fully read, or dropped).
        if let Some(&first) = segments.first() {
            if read.seq < first {
                read = Position {
                    seq: first,
                    offset: 0,
                };
            }
        }
        let write_seq = segments.last().map_or(1, |s| s + 1);
        if segments.is_empty() {
            read = Position {
                seq: write_seq,
                offset: 0,
            };
        }
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(seg_path(&dir, write_seq))?;
        segments.push(write_seq);
        let mut spool = Spool {
            dir,
            cfg,
            segments,
            writer: BufWriter::new(file),
            write_seq,
            write_len: 0,
            read,
            stats: SpoolStats::default(),
        };
        spool.stats.bytes = spool.disk_bytes();
        if spool.stats.bytes > 0 {
            info!(dir = %spool.dir.display(), bytes = spool.stats.bytes, "spool has data waiting from a previous run");
        }
        Ok(spool)
    }

    pub fn stats(&self) -> SpoolStats {
        self.stats
    }

    /// True when there is nothing waiting.
    pub fn is_empty(&self) -> bool {
        self.read.seq == self.write_seq && self.read.offset >= self.write_len
    }

    /// Append records (one frame each) and flush them to disk.
    pub fn append<T: Serialize>(&mut self, items: &[T]) -> io::Result<()> {
        if items.is_empty() {
            return Ok(());
        }
        for item in items {
            let body = serde_json::to_vec(item).map_err(io::Error::other)?;
            let len = u32::try_from(body.len()).map_err(io::Error::other)?;
            self.writer.write_all(&len.to_le_bytes())?;
            self.writer.write_all(&crc32(&body).to_le_bytes())?;
            self.writer.write_all(&body)?;
            self.write_len += HEADER + u64::from(len);
            self.stats.bytes += HEADER + u64::from(len);
            if self.write_len >= self.cfg.segment_bytes {
                self.roll()?;
            }
        }
        self.writer.flush()?;
        if self.cfg.sync {
            self.writer.get_ref().sync_data()?;
        }
        self.enforce_limit()?;
        Ok(())
    }

    /// Read up to `max` of the oldest records without removing them.
    /// Returns the records and the position to [`commit`](Self::commit) once they are stored.
    pub fn peek<T: DeserializeOwned>(&mut self, max: usize) -> io::Result<(Vec<T>, Position)> {
        self.writer.flush()?;
        let mut out = Vec::new();
        let mut pos = self.read;
        while out.len() < max {
            if pos.seq > self.write_seq {
                break;
            }
            let path = seg_path(&self.dir, pos.seq);
            let file = match File::open(&path) {
                Ok(f) => f,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    // Dropped or never existed: go to the next segment on disk.
                    match self.segments.iter().find(|&&s| s > pos.seq) {
                        Some(&next) => {
                            pos = Position {
                                seq: next,
                                offset: 0,
                            };
                            continue;
                        }
                        None => break,
                    }
                }
                Err(e) => return Err(e),
            };
            let size = file.metadata()?.len();
            let mut r = BufReader::new(file);
            r.seek(SeekFrom::Start(pos.offset))?;
            let mut damaged = false;
            while out.len() < max && pos.offset + HEADER <= size {
                let mut head = [0u8; 8];
                r.read_exact(&mut head)?;
                let len = u32::from_le_bytes([head[0], head[1], head[2], head[3]]);
                let crc = u32::from_le_bytes([head[4], head[5], head[6], head[7]]);
                if len > MAX_FRAME || pos.offset + HEADER + u64::from(len) > size {
                    damaged = true;
                    break;
                }
                let mut body = vec![0u8; len as usize];
                r.read_exact(&mut body)?;
                pos.offset += HEADER + u64::from(len);
                if crc32(&body) != crc {
                    self.stats.corrupt += 1;
                    warn!(segment = pos.seq, "spool record with bad checksum skipped");
                    continue;
                }
                match serde_json::from_slice(&body) {
                    Ok(v) => out.push(v),
                    Err(e) => {
                        self.stats.corrupt += 1;
                        warn!(segment = pos.seq, error = %e, "unreadable spool record skipped");
                    }
                }
            }
            if out.len() >= max {
                break;
            }
            if pos.seq == self.write_seq {
                break;
            }
            // End of an old segment (or a torn tail): continue with the next one.
            if damaged || pos.offset < size {
                self.stats.corrupt += 1;
                warn!(
                    segment = pos.seq,
                    "damaged tail of spool segment skipped"
                );
            }
            match self.segments.iter().find(|&&s| s > pos.seq) {
                Some(&next) => {
                    pos = Position {
                        seq: next,
                        offset: 0,
                    }
                }
                None => break,
            }
        }
        Ok((out, pos))
    }

    /// Remove everything before `pos` (from a [`peek`](Self::peek)).
    pub fn commit(&mut self, pos: Position) -> io::Result<()> {
        if pos.seq < self.read.seq || (pos.seq == self.read.seq && pos.offset <= self.read.offset)
        {
            return Ok(());
        }
        self.read = pos;
        // Delete fully read segments.
        let done: Vec<u64> = self
            .segments
            .iter()
            .copied()
            .filter(|&s| s < pos.seq)
            .collect();
        for s in done {
            remove_segment(&self.dir, s);
        }
        self.segments.retain(|&s| s >= pos.seq);
        // When everything is read, start the current segment afresh so it does not grow forever.
        if self.is_empty() && self.write_len > 0 {
            self.roll()?;
            let old = self.read.seq;
            self.read = Position {
                seq: self.write_seq,
                offset: 0,
            };
            remove_segment(&self.dir, old);
            self.segments.retain(|&s| s != old);
        }
        write_cursor(&self.dir, self.read)?;
        self.stats.bytes = self.disk_bytes();
        Ok(())
    }

    fn roll(&mut self) -> io::Result<()> {
        self.writer.flush()?;
        if self.cfg.sync {
            self.writer.get_ref().sync_data()?;
        }
        self.write_seq += 1;
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(seg_path(&self.dir, self.write_seq))?;
        self.writer = BufWriter::new(file);
        self.write_len = 0;
        self.segments.push(self.write_seq);
        Ok(())
    }

    fn enforce_limit(&mut self) -> io::Result<()> {
        while self.stats.bytes > self.cfg.max_bytes && self.segments.len() > 1 {
            let oldest = self.segments[0];
            let size = fs::metadata(seg_path(&self.dir, oldest)).map_or(0, |m| m.len());
            remove_segment(&self.dir, oldest);
            self.segments.remove(0);
            self.stats.dropped_bytes += size;
            self.stats.bytes = self.stats.bytes.saturating_sub(size);
            warn!(
                dir = %self.dir.display(),
                bytes = size,
                "spool full: oldest segment deleted"
            );
            if self.read.seq <= oldest {
                self.read = Position {
                    seq: self.segments[0],
                    offset: 0,
                };
                write_cursor(&self.dir, self.read)?;
            }
        }
        Ok(())
    }

    fn disk_bytes(&self) -> u64 {
        let mut total = 0;
        for &s in &self.segments {
            let size = fs::metadata(seg_path(&self.dir, s)).map_or(0, |m| m.len());
            total += if s == self.read.seq {
                size.saturating_sub(self.read.offset)
            } else if s < self.read.seq {
                0
            } else {
                size
            };
        }
        total
    }
}

fn seg_path(dir: &Path, seq: u64) -> PathBuf {
    dir.join(format!("{seq:016x}.seg"))
}

fn remove_segment(dir: &Path, seq: u64) {
    if let Err(e) = fs::remove_file(seg_path(dir, seq)) {
        if e.kind() != io::ErrorKind::NotFound {
            warn!(error = %e, segment = seq, "could not delete spool segment");
        }
    }
}

fn read_cursor(dir: &Path) -> Option<Position> {
    let text = fs::read_to_string(dir.join("cursor")).ok()?;
    let mut it = text.split_whitespace();
    let seq = u64::from_str_radix(it.next()?, 16).ok()?;
    let offset = it.next()?.parse().ok()?;
    Some(Position { seq, offset })
}

/// Write the cursor atomically (temporary file + rename).
fn write_cursor(dir: &Path, pos: Position) -> io::Result<()> {
    let tmp = dir.join("cursor.tmp");
    {
        let mut f = File::create(&tmp)?;
        write!(f, "{:016x} {}", pos.seq, pos.offset)?;
        f.sync_data()?;
    }
    fs::rename(tmp, dir.join("cursor"))
}

/// CRC-32 (IEEE), bitwise. Fast enough for spool volumes (MB/s), no dependency.
fn crc32(data: &[u8]) -> u32 {
    const TABLE: [u32; 256] = {
        let mut t = [0u32; 256];
        let mut i = 0;
        while i < 256 {
            let mut c = i as u32;
            let mut k = 0;
            while k < 8 {
                c = if c & 1 != 0 {
                    0xEDB8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                };
                k += 1;
            }
            t[i] = c;
            i += 1;
        }
        t
    };
    let mut c = 0xFFFF_FFFFu32;
    for &b in data {
        c = TABLE[((c ^ u32::from(b)) & 0xFF) as usize] ^ (c >> 8);
    }
    c ^ 0xFFFF_FFFF
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    fn tmpdir() -> PathBuf {
        static N: AtomicU32 = AtomicU32::new(0);
        let d = std::env::temp_dir().join(format!(
            "ferrum-spool-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&d);
        d
    }

    fn cfg() -> SpoolConfig {
        SpoolConfig {
            segment_bytes: 200,
            max_bytes: 1_000_000,
            sync: false,
        }
    }

    #[test]
    fn crc_known_value() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn fifo_across_segments_and_reopen() {
        let dir = tmpdir();
        let mut s = Spool::open(&dir, cfg()).unwrap();
        assert!(s.is_empty());
        let items: Vec<u32> = (0..100).collect();
        s.append(&items).unwrap();
        assert!(!s.is_empty());
        let (a, pos): (Vec<u32>, _) = s.peek(30).unwrap();
        assert_eq!(a, (0..30).collect::<Vec<_>>());
        s.commit(pos).unwrap();
        drop(s);

        // Reopen: continues after the committed part.
        let mut s = Spool::open(&dir, cfg()).unwrap();
        s.append(&[100u32, 101]).unwrap();
        let (b, pos): (Vec<u32>, _) = s.peek(1000).unwrap();
        assert_eq!(b, (30..102).collect::<Vec<_>>());
        s.commit(pos).unwrap();
        assert!(s.is_empty());
        let (c, _): (Vec<u32>, _) = s.peek(10).unwrap();
        assert!(c.is_empty());
        // Only the fresh write segment is left.
        let segs = fs::read_dir(&dir)
            .unwrap()
            .filter(|e| {
                e.as_ref()
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .ends_with(".seg")
            })
            .count();
        assert_eq!(segs, 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn uncommitted_peek_is_read_again() {
        let dir = tmpdir();
        let mut s = Spool::open(&dir, cfg()).unwrap();
        s.append(&["a", "b", "c"]).unwrap();
        let (x, _): (Vec<String>, _) = s.peek(2).unwrap();
        assert_eq!(x, ["a", "b"]);
        drop(s);
        let mut s = Spool::open(&dir, cfg()).unwrap();
        let (y, _): (Vec<String>, _) = s.peek(10).unwrap();
        assert_eq!(y, ["a", "b", "c"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn full_spool_drops_oldest_segments() {
        let dir = tmpdir();
        let mut s = Spool::open(
            &dir,
            SpoolConfig {
                segment_bytes: 100,
                max_bytes: 300,
                sync: false,
            },
        )
        .unwrap();
        let items: Vec<u64> = (0..200).collect();
        s.append(&items).unwrap();
        let st = s.stats();
        assert!(st.dropped_bytes > 0);
        assert!(st.bytes <= 300);
        let (rest, _): (Vec<u64>, _) = s.peek(1000).unwrap();
        assert!(!rest.is_empty());
        assert_eq!(*rest.last().unwrap(), 199);
        assert!(rest[0] > 0);
        // Still in order.
        assert!(rest.windows(2).all(|w| w[1] == w[0] + 1));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn torn_tail_is_skipped() {
        let dir = tmpdir();
        let mut s = Spool::open(&dir, cfg()).unwrap();
        s.append(&[1u32, 2, 3]).unwrap();
        drop(s);
        // Simulate a crash mid-write: garbage half-frame at the end of the segment.
        let seg = seg_path(&dir, 1);
        let mut f = OpenOptions::new().append(true).open(&seg).unwrap();
        f.write_all(&[50, 0, 0, 0, 1, 2]).unwrap();
        drop(f);
        let mut s = Spool::open(&dir, cfg()).unwrap();
        s.append(&[4u32]).unwrap();
        let (v, pos): (Vec<u32>, _) = s.peek(100).unwrap();
        assert_eq!(v, [1, 2, 3, 4]);
        assert_eq!(s.stats().corrupt, 1);
        s.commit(pos).unwrap();
        assert!(s.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn bad_checksum_is_skipped() {
        let dir = tmpdir();
        let mut s = Spool::open(&dir, cfg()).unwrap();
        s.append(&[7u32, 8]).unwrap();
        drop(s);
        let seg = seg_path(&dir, 1);
        let mut bytes = fs::read(&seg).unwrap();
        bytes[8] ^= 0xFF; // first record's body
        fs::write(&seg, bytes).unwrap();
        let mut s = Spool::open(&dir, cfg()).unwrap();
        let (v, _): (Vec<u32>, _) = s.peek(100).unwrap();
        assert_eq!(v, [8]);
        assert_eq!(s.stats().corrupt, 1);
        let _ = fs::remove_dir_all(&dir);
    }
}
