//! Which registers are read together.

use crate::address::{Area, ModbusAddress};
use crate::link::LinkConfig;
use std::collections::HashSet;

/// Most coils or discrete inputs in one read.
const MAX_BITS: u32 = 2000;

/// One read request and the tags in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub unit: u8,
    pub area: Area,
    pub offset: u16,
    pub count: u16,
    pub tags: Vec<usize>,
}

/// What the device has taught us: which tags cannot be read together with others.
#[derive(Debug, Default)]
pub struct Learned {
    /// Tags that need a request of their own.
    pub alone: HashSet<usize>,
    /// Parts of the device where registers in between must not be read along.
    pub no_gap: HashSet<(u8, Area)>,
}

pub fn build(addresses: &[ModbusAddress], cfg: &LinkConfig, learned: &Learned) -> Vec<Block> {
    let unit = |a: &ModbusAddress| a.unit.unwrap_or(cfg.unit);
    let mut order: Vec<usize> = (0..addresses.len()).collect();
    order.sort_by_key(|&i| {
        let a = &addresses[i];
        (unit(a), a.area, a.offset, a.count())
    });
    let mut out: Vec<Block> = Vec::new();
    // The block that the next tag may join.
    let mut open: Option<usize> = None;
    for i in order {
        let a = &addresses[i];
        let u = unit(a);
        let new = Block {
            unit: u,
            area: a.area,
            offset: a.offset,
            count: a.count(),
            tags: vec![i],
        };
        if learned.alone.contains(&i) {
            out.push(new);
            continue;
        }
        let (max, gap) = if a.area.is_bits() {
            (MAX_BITS, u32::from(cfg.max_gap) * 16)
        } else {
            (
                u32::from(cfg.max_registers.clamp(1, 125)),
                cfg.max_gap.into(),
            )
        };
        let gap = if learned.no_gap.contains(&(u, a.area)) {
            0
        } else {
            gap
        };
        if let Some(b) = open.map(|n| &mut out[n]) {
            let start = u32::from(b.offset);
            let end = start + u32::from(b.count);
            let grown = a.end().max(end) - start;
            if b.unit == u && b.area == a.area && u32::from(a.offset) <= end + gap && grown <= max {
                b.count = grown as u16;
                b.tags.push(i);
                continue;
            }
        }
        open = Some(out.len());
        out.push(new);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blocks(list: &[&str], cfg: &LinkConfig, l: &Learned) -> Vec<(u8, u16, u16, usize)> {
        let a: Vec<ModbusAddress> = list
            .iter()
            .map(|s| s.parse().unwrap_or_else(|e| panic!("{s}: {e}")))
            .collect();
        build(&a, cfg, l)
            .iter()
            .map(|b| (b.unit, b.offset, b.count, b.tags.len()))
            .collect()
    }

    #[test]
    fn joins_neighbours() {
        let mut cfg = LinkConfig::new("x");
        let l = Learned::default();
        let tags = [
            "HR2:REAL", "HR0:INT", "HR1:INT", "HR3.1", "HR10", "2/HR4", "IR4",
        ];
        assert_eq!(
            blocks(&tags, &cfg, &l),
            [(1, 4, 1, 1), (1, 0, 4, 4), (1, 10, 1, 1), (2, 4, 1, 1)]
        );
        cfg.max_gap = 6;
        assert_eq!(blocks(&tags, &cfg, &l)[1], (1, 0, 11, 5));
        let learned = Learned {
            no_gap: [(1, Area::HoldingRegister)].into(),
            alone: [1].into(),
        };
        assert_eq!(
            blocks(&tags, &cfg, &learned),
            [
                (1, 4, 1, 1),
                (1, 0, 1, 1),
                (1, 1, 3, 3),
                (1, 10, 1, 1),
                (2, 4, 1, 1)
            ]
        );
    }

    #[test]
    fn respects_the_limit() {
        let mut cfg = LinkConfig::new("x");
        cfg.max_registers = 3;
        let l = Learned::default();
        assert_eq!(
            blocks(&["HR0:DINT", "HR2:DINT", "HR4"], &cfg, &l),
            [(1, 0, 2, 1), (1, 2, 3, 2)]
        );
    }
}
