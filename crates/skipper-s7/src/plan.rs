//! Read optimisation: turn a list of tags into as few S7 jobs as possible.
//!
//! 1. Tags are sorted by area, DB and offset and merged into *ranges* when the
//!    gap between them is at most `max_gap` bytes. Reading a few unused bytes is
//!    far cheaper than an extra item or an extra round trip.
//! 2. Ranges larger than one PDU are cut into *chunks*.
//! 3. Chunks are packed into *jobs*: at most 20 items and within the negotiated
//!    PDU size for both the request and the response.
//!
//! Tags listed in `isolated` always get a range of their own. The driver uses
//! this for addresses the PLC rejects, so one bad tag does not take its
//! neighbours down with it.

use crate::address::{Area, S7Address};
use crate::proto::{self, ItemError, ReadItem};
use bytes::Bytes;
use std::collections::HashSet;

/// Planner settings.
#[derive(Debug, Clone, Copy)]
pub struct PlanConfig {
    /// Negotiated PDU size.
    pub pdu_size: u16,
    /// Merge two tags when at most this many unused bytes lie between them.
    pub max_gap: u32,
}

#[derive(Debug, Clone)]
struct Range {
    area: Area,
    db: u16,
    /// First byte (or element).
    start: u32,
    /// Exclusive end byte (or element).
    end: u32,
}

impl Range {
    fn unit(&self) -> usize {
        if self.area.is_element_addressed() {
            2
        } else {
            1
        }
    }
    fn byte_len(&self) -> usize {
        (self.end - self.start) as usize * self.unit()
    }
}

#[derive(Debug, Clone)]
struct TagSlot {
    /// Caller's index of the tag.
    tag: usize,
    range: usize,
    offset: usize,
    len: usize,
    /// Another tag is in the same range.
    shared: bool,
}

/// One S7 read job.
#[derive(Debug, Clone)]
pub struct Job {
    pub items: Vec<ReadItem>,
    /// For each item: range index and byte offset inside the range.
    chunks: Vec<(usize, usize)>,
}

/// A precomputed read plan for a scan group.
#[derive(Debug, Clone)]
pub struct ReadPlan {
    pub jobs: Vec<Job>,
    ranges: Vec<Range>,
    slots: Vec<TagSlot>,
}

/// Raw bytes collected for each range while executing a plan.
pub struct PlanBuffers {
    data: Vec<Vec<u8>>,
    /// (range, byte start, byte end, error) for chunks that failed.
    errors: Vec<(usize, usize, usize, ItemError)>,
}

impl ReadPlan {
    /// Build a plan. `tags` are `(caller index, address)`.
    pub fn build<'a>(
        tags: impl IntoIterator<Item = (usize, &'a S7Address)>,
        cfg: PlanConfig,
        isolated: &HashSet<usize>,
    ) -> ReadPlan {
        let mut sorted: Vec<(usize, &S7Address)> = tags.into_iter().collect();
        sorted.sort_by_key(|(i, a)| (a.area, a.db, a.start, isolated.contains(i), *i));

        let mut ranges: Vec<Range> = Vec::new();
        let mut slots: Vec<TagSlot> = Vec::with_capacity(sorted.len());
        let mut last_mergeable = false;
        for (idx, a) in sorted {
            let unit = if a.area.is_element_addressed() { 2 } else { 1 };
            // Timers/counters: one element each; everything else: the bytes of the type.
            let end = if unit == 2 { a.start + 1 } else { a.end() };
            let iso = isolated.contains(&idx);
            let merge = match ranges.last() {
                Some(r) if last_mergeable && !iso => {
                    r.area == a.area
                        && r.db == a.db
                        && a.start
                            <= r.end
                                .saturating_add(if unit == 2 { 0 } else { cfg.max_gap })
                }
                _ => false,
            };
            if merge {
                if let Some(r) = ranges.last_mut() {
                    r.end = r.end.max(end);
                }
            } else {
                ranges.push(Range {
                    area: a.area,
                    db: a.db,
                    start: a.start,
                    end,
                });
            }
            last_mergeable = !iso;
            let ri = ranges.len() - 1;
            let r = &ranges[ri];
            // Slots of one range are next to each other.
            let shared = match slots.last_mut() {
                Some(TagSlot { range, shared, .. }) if *range == ri => {
                    *shared = true;
                    true
                }
                _ => false,
            };
            slots.push(TagSlot {
                tag: idx,
                range: ri,
                offset: (a.start - r.start) as usize * unit,
                len: if unit == 2 { 2 } else { a.byte_len() as usize },
                shared,
            });
        }

        // Largest data part of a single item so that it fits in a response on its own.
        let max_bytes = usize::from(cfg.pdu_size)
            .saturating_sub(proto::RESPONSE_OVERHEAD + proto::DATA_ITEM_HEADER)
            & !1; // keep it even, so no pad byte is needed
        let max_bytes = max_bytes.max(2);

        // Cut ranges into chunks.
        let mut chunks: Vec<(ReadItem, usize, usize)> = Vec::new();
        for (ri, r) in ranges.iter().enumerate() {
            let unit = r.unit();
            let total = r.byte_len();
            let mut off = 0;
            while off < total {
                let n = (total - off).min(max_bytes);
                chunks.push((
                    ReadItem {
                        area: r.area,
                        db: r.db,
                        start: r.start + (off / unit) as u32,
                        len: (n / unit) as u16,
                    },
                    ri,
                    off,
                ));
                off += n;
            }
        }

        // Pack chunks into jobs.
        let pdu = usize::from(cfg.pdu_size);
        let mut jobs: Vec<Job> = Vec::new();
        let mut cur = Job {
            items: Vec::new(),
            chunks: Vec::new(),
        };
        let (mut req, mut resp) = (proto::REQUEST_OVERHEAD, proto::RESPONSE_OVERHEAD);
        for (item, ri, off) in chunks {
            let r_add = item.response_size();
            let fits = cur.items.len() < proto::MAX_ITEMS_PER_PDU
                && req + proto::ADDRESS_ITEM_LEN <= pdu
                && resp + r_add <= pdu;
            if !fits && !cur.items.is_empty() {
                jobs.push(std::mem::replace(
                    &mut cur,
                    Job {
                        items: Vec::new(),
                        chunks: Vec::new(),
                    },
                ));
                req = proto::REQUEST_OVERHEAD;
                resp = proto::RESPONSE_OVERHEAD;
            }
            req += proto::ADDRESS_ITEM_LEN;
            resp += r_add;
            cur.items.push(item);
            cur.chunks.push((ri, off));
        }
        if !cur.items.is_empty() {
            jobs.push(cur);
        }
        ReadPlan {
            jobs,
            ranges,
            slots,
        }
    }

    pub fn tag_count(&self) -> usize {
        self.slots.len()
    }

    /// Total bytes read per cycle (useful for diagnostics).
    pub fn bytes_per_cycle(&self) -> usize {
        self.ranges.iter().map(Range::byte_len).sum()
    }

    pub fn buffers(&self) -> PlanBuffers {
        PlanBuffers {
            data: self
                .ranges
                .iter()
                .map(|r| vec![0u8; r.byte_len()])
                .collect(),
            errors: Vec::new(),
        }
    }

    /// Store the results of job `job` into `bufs`.
    pub fn store(
        &self,
        job: usize,
        results: Vec<Result<Bytes, ItemError>>,
        bufs: &mut PlanBuffers,
    ) {
        let j = &self.jobs[job];
        for (k, &(ri, off)) in j.chunks.iter().enumerate() {
            let it = &j.items[k];
            let expect = usize::from(it.len) * if it.area.is_element_addressed() { 2 } else { 1 };
            match results.get(k) {
                Some(Ok(b)) => {
                    let dst = &mut bufs.data[ri];
                    let n = b.len().min(dst.len() - off);
                    dst[off..off + n].copy_from_slice(&b[..n]);
                    if n < expect.min(dst.len() - off) {
                        bufs.errors
                            .push((ri, off + n, off + expect, ItemError::Missing));
                    }
                }
                Some(Err(e)) => bufs.errors.push((ri, off, off + expect, *e)),
                None => bufs
                    .errors
                    .push((ri, off, off + expect, ItemError::Missing)),
            }
        }
    }

    /// Mark every chunk of a job as failed (used when the job itself could not be sent).
    pub fn fail(&self, job: usize, err: ItemError, bufs: &mut PlanBuffers) {
        let n = self.jobs[job].items.len();
        self.store(job, vec![Err(err); n], bufs);
    }

    /// Bytes for every tag: `(caller index, data or error, shares its range with other tags)`.
    pub fn results<'b>(
        &'b self,
        bufs: &'b PlanBuffers,
    ) -> impl Iterator<Item = (usize, Result<&'b [u8], ItemError>, bool)> + 'b {
        self.slots.iter().map(move |s| {
            let end = s.offset + s.len;
            let err = bufs
                .errors
                .iter()
                .find(|(ri, a, b, _)| *ri == s.range && s.offset < *b && end > *a)
                .map(|e| e.3);
            match err {
                Some(e) => (s.tag, Err(e), s.shared),
                None => (s.tag, Ok(&bufs.data[s.range][s.offset..end]), s.shared),
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addrs(list: &[&str]) -> Vec<S7Address> {
        list.iter()
            .map(|s| s.parse().unwrap_or_else(|e| panic!("{s}: {e}")))
            .collect()
    }

    fn plan(list: &[S7Address], pdu: u16, gap: u32) -> ReadPlan {
        ReadPlan::build(
            list.iter().enumerate(),
            PlanConfig {
                pdu_size: pdu,
                max_gap: gap,
            },
            &HashSet::new(),
        )
    }

    #[test]
    fn neighbours_merge_into_one_item() {
        let a = addrs(&[
            "DB10.DBX0.0",
            "DB10.DBX0.1",
            "DB10.DBW2",
            "DB10.DBD4:REAL",
            "DB10.DBW20",
        ]);
        let p = plan(&a, 240, 16);
        assert_eq!(p.jobs.len(), 1);
        assert_eq!(
            p.jobs[0].items,
            vec![ReadItem {
                area: Area::DataBlock,
                db: 10,
                start: 0,
                len: 22
            }]
        );
    }

    #[test]
    fn gap_and_area_split_ranges() {
        let a = addrs(&["DB10.DBW0", "DB10.DBW100", "DB11.DBW0", "MW0", "IB0"]);
        let p = plan(&a, 240, 16);
        assert_eq!(p.jobs.len(), 1);
        assert_eq!(p.jobs[0].items.len(), 5);
    }

    #[test]
    fn large_range_is_chunked_to_fit_the_pdu() {
        let a = addrs(&["DB1.DBW0", "DB1.DBW500"]);
        let p = plan(&a, 240, 1000);
        // 502 bytes, at most 222 per item, and every job response must fit 240.
        let items: Vec<_> = p
            .jobs
            .iter()
            .flat_map(|j| j.items.iter().copied())
            .collect();
        assert_eq!(items.iter().map(|i| usize::from(i.len)).sum::<usize>(), 502);
        for j in &p.jobs {
            let resp: usize = proto::RESPONSE_OVERHEAD
                + j.items.iter().map(ReadItem::response_size).sum::<usize>();
            assert!(resp <= 240, "{resp}");
        }
    }

    #[test]
    fn at_most_twenty_items_per_job() {
        let list: Vec<String> = (0..45).map(|i| format!("DB{}.DBB0", i + 1)).collect();
        let refs: Vec<&str> = list.iter().map(String::as_str).collect();
        let p = plan(&addrs(&refs), 960, 0);
        assert_eq!(
            p.jobs.iter().map(|j| j.items.len()).collect::<Vec<_>>(),
            vec![20, 20, 5]
        );
    }

    #[test]
    fn results_map_back_to_tags_and_errors_stay_local() {
        let a = addrs(&["DB1.DBW0", "DB1.DBW2", "DB2.DBW0"]);
        let p = plan(&a, 240, 8);
        let mut bufs = p.buffers();
        p.store(
            0,
            vec![
                Ok(Bytes::from_static(&[0, 1, 0, 2])),
                Err(ItemError::ObjectDoesNotExist),
            ],
            &mut bufs,
        );
        let mut r: Vec<_> = p
            .results(&bufs)
            .map(|(i, d, _)| (i, d.map(<[u8]>::to_vec)))
            .collect();
        r.sort_by_key(|x| x.0);
        assert_eq!(r[0], (0, Ok(vec![0, 1])));
        assert_eq!(r[1], (1, Ok(vec![0, 2])));
        assert_eq!(r[2], (2, Err(ItemError::ObjectDoesNotExist)));
    }

    #[test]
    fn isolated_tags_get_their_own_range() {
        let a = addrs(&["DB1.DBW0", "DB1.DBW2", "DB1.DBW4"]);
        let iso: HashSet<usize> = [1].into();
        let p = ReadPlan::build(
            a.iter().enumerate(),
            PlanConfig {
                pdu_size: 240,
                max_gap: 8,
            },
            &iso,
        );
        assert_eq!(p.jobs[0].items.len(), 3);
    }

    #[test]
    fn knows_which_tags_share_a_range() {
        let a = addrs(&["DB1.DBW0", "DB1.DBW2", "DB1.DBW4", "DB2.DBW0"]);
        let p = plan(&a, 240, 8);
        let bufs = p.buffers();
        let shared: Vec<_> = p.results(&bufs).map(|(i, _, s)| (i, s)).collect();
        assert_eq!(shared, [(0, true), (1, true), (2, true), (3, false)]);
    }

    #[test]
    fn timers_use_element_addressing() {
        let a = addrs(&["T1", "T2", "T3", "C1"]);
        let p = plan(&a, 240, 8);
        assert_eq!(
            p.jobs[0].items,
            vec![
                ReadItem {
                    area: Area::Counter,
                    db: 0,
                    start: 1,
                    len: 1
                },
                ReadItem {
                    area: Area::Timer,
                    db: 0,
                    start: 1,
                    len: 3
                },
            ]
        );
    }
}
