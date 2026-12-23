//! A trend in the PDF: step lines with the steps of the batch as background, like the
//! trend tool draws them.

use super::doc::{Color, Doc, BLACK, LEFT, MUTED, RULE, SHADE, WIDTH};
use super::Texts;
use crate::batchreport::gather::{Curves, Point};
use crate::batchreport::{Chart, Report};
use chrono::{Offset, TimeZone, Timelike};

/// The pen colours of `trend-embed.js`.
const PENS: [Color; 6] = [
    [47, 98, 184],
    [184, 106, 30],
    [46, 125, 79],
    [123, 74, 166],
    [138, 115, 0],
    [22, 128, 140],
];
const HOLD: Color = [250, 226, 190];
const PLOT: f32 = 120.0;
/// Room for the numbers left of the plot.
const AXIS: f32 = 46.0;
const LEGEND_LINE: f32 = 11.0;

/// Steps between grid lines in time, in minutes.
const MINUTES: [i64; 15] = [
    1, 2, 5, 10, 15, 30, 60, 120, 180, 360, 720, 1440, 2880, 10_080, 43_200,
];

/// A round step (1, 2, 2.5 or 5 times a power of ten) of at least `raw`.
fn nice(raw: f64) -> f64 {
    let e = 10_f64.powf(raw.log10().floor());
    let f = raw / e;
    let round = [1.0, 2.0, 2.5, 5.0].into_iter().find(|r| f <= *r);
    round.unwrap_or(10.0) * e
}

/// Lowest and highest value of a curve.
fn range(points: &[Point]) -> Option<(f64, f64)> {
    points
        .iter()
        .filter_map(|p| p.v.as_ref())
        .map(|v| (v.lo, v.hi))
        .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
}

/// The lines of a curve; a gap where there is no good value.
fn trace(
    points: &[Point],
    end: i64,
    x: impl Fn(i64) -> f32,
    y: impl Fn(f64) -> f32,
) -> Vec<Vec<(f32, f32)>> {
    let mut out: Vec<Vec<(f32, f32)>> = Vec::new();
    let mut line: Vec<(f32, f32)> = Vec::new();
    for p in points {
        let px = x(p.t);
        // A value holds until the next one.
        if let Some(last) = line.last().copied() {
            line.push((px, last.1));
        }
        match &p.v {
            None => out.push(std::mem::take(&mut line)),
            Some(v) => {
                line.push((px, y(v.first)));
                if v.lo < v.hi {
                    line.push((px, y(v.lo)));
                    line.push((px, y(v.hi)));
                }
                line.push((px, y(v.last)));
            }
        }
        line.dedup();
    }
    if let Some(last) = line.last().copied() {
        line.push((x(end), last.1));
    }
    out.push(line);
    out.retain(|l| l.len() > 1);
    out
}

pub const HEIGHT: f32 = PLOT + 60.0;

pub fn draw(d: &mut Doc, t: &Texts, r: &Report, chart: &Chart, curves: &Curves) {
    let empty = Vec::new();
    let pens: Vec<(&String, &Vec<Point>)> = chart
        .tags
        .iter()
        .map(|tag| (tag, curves.get(tag).unwrap_or(&empty)))
        .collect();
    d.need(PLOT + 24.0 + pens.len() as f32 * LEGEND_LINE);

    let own = format!("{}.", r.run.unit);
    let unit = chart.unit.as_deref().unwrap_or_default();
    for (i, (tag, points)) in pens.iter().enumerate() {
        let y = d.y + 8.0;
        d.line(
            vec![(LEFT + AXIS, y - 2.5), (LEFT + AXIS + 14.0, y - 2.5)],
            1.6,
            PENS[i % PENS.len()],
        );
        let name = tag.strip_prefix(&own).unwrap_or(tag);
        let values = match range(points) {
            Some((lo, hi)) => t.with(
                "chart_range",
                &[
                    ("min", &t.number(lo)),
                    ("max", &t.number(hi)),
                    ("unit", unit),
                ],
            ),
            None => t.get("chart_no_data"),
        };
        d.text(LEFT + AXIS + 18.0, y, 8.0, true, BLACK, name);
        let x = LEFT + AXIS + 24.0 + d.width(name, 8.0, true);
        d.text(x, y, 8.0, false, MUTED, values.trim_end());
        d.y += LEGEND_LINE;
    }
    d.y += 3.0;

    let (left, right, top) = (LEFT + AXIS, LEFT + WIDTH, d.y);
    let bottom = top + PLOT;
    let (from, to) = (r.run.start, r.to.max(r.run.start + 1));
    let x = |ms: i64| {
        let part = (ms.clamp(from, to) - from) as f64 / (to - from) as f64;
        left + part as f32 * (right - left)
    };

    // Steps: every other one shaded, with its number when there is room.
    for (i, s) in r.steps.iter().enumerate() {
        let (x0, x1) = (x(s.span.start), x(s.span.end.unwrap_or(to)));
        if i % 2 == 0 {
            d.rect(x0, top, x1 - x0, PLOT, SHADE);
        }
    }
    for h in &r.holds {
        let (x0, x1) = (x(h.start), x(h.end.unwrap_or(to)));
        d.rect(x0, top, (x1 - x0).max(0.6), PLOT, HOLD);
    }
    let mut free = left;
    for s in &r.steps {
        let (x0, x1) = (x(s.span.start), x(s.span.end.unwrap_or(to)));
        let Some(no) = s.span.step_no.map(|n| n.to_string()) else {
            continue;
        };
        if x0 >= free && x1 - x0 > d.width(&no, 6.5, false) + 3.0 {
            d.text(x0 + 2.0, top + 7.5, 6.5, false, MUTED, &no);
            free = x1;
        }
    }

    // Value axis.
    let (lo, hi) = pens
        .iter()
        .filter_map(|(_, p)| range(p))
        .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
        .unwrap_or((0.0, 1.0));
    let (lo, hi) = if hi - lo > f64::EPSILON * hi.abs().max(1.0) {
        (lo, hi)
    } else {
        (lo - 1.0, hi + 1.0)
    };
    let pad = (hi - lo) * 0.08;
    let (lo, hi) = (lo - pad, hi + pad);
    let y = |v: f64| bottom - ((v - lo) / (hi - lo)) as f32 * PLOT;
    let step = nice((hi - lo) / 5.0);
    for i in 0..12 {
        let v = ((lo / step).ceil() + f64::from(i)) * step;
        if v > hi {
            break;
        }
        d.line(vec![(left, y(v)), (right, y(v))], 0.3, RULE);
        // `+ 0.0` turns -0 into 0.
        let label = t.number(v + 0.0);
        let w = d.width(&label, 7.0, false);
        d.text(left - 4.0 - w, y(v) + 2.5, 7.0, false, MUTED, &label);
    }
    if !unit.is_empty() {
        d.text(LEFT, top + 6.0, 7.0, true, MUTED, unit);
    }

    // Time axis, on round local times.
    let room = ((right - left) / 48.0).max(1.0) as i64;
    let step = MINUTES
        .iter()
        .map(|m| m * 60_000)
        .find(|s| (to - from) / s <= room)
        .unwrap_or(((to - from) / room).max(1));
    let zone = |ms: i64| t.zone.timestamp_millis_opt(ms).single();
    let offset = zone(from).map_or(0, |z| i64::from(z.offset().fix().local_minus_utc()) * 1000);
    let mut at = (from + offset).div_euclid(step) * step - offset;
    while at <= to {
        if at >= from {
            d.line(vec![(x(at), top), (x(at), bottom)], 0.3, RULE);
            if let Some(z) = zone(at) {
                let midnight = z.hour() == 0 && z.minute() == 0;
                let label = z
                    .format(if midnight { "%m-%d" } else { "%H:%M" })
                    .to_string();
                let w = d.width(&label, 7.0, false);
                let lx = (x(at) - w / 2.0).min(right - w);
                d.text(lx, bottom + 9.0, 7.0, false, MUTED, &label);
            }
        }
        at += step;
    }

    for (i, (_, points)) in pens.iter().enumerate() {
        for l in trace(points, to, x, y) {
            d.line(l, 1.0, PENS[i % PENS.len()]);
        }
    }
    let frame = [
        (left, top),
        (right, top),
        (right, bottom),
        (left, bottom),
        (left, top),
    ];
    d.line(frame.to_vec(), 0.5, RULE);
    d.y = bottom + 22.0;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::batchreport::gather::Envelope;

    #[test]
    fn round_axis_steps() {
        for (raw, step) in [
            (0.9, 1.0),
            (1.2, 2.0),
            (2.2, 2.5),
            (30.0, 50.0),
            (0.07, 0.1),
        ] {
            assert!((nice(raw) - step).abs() < 1e-9, "{raw}");
        }
    }

    #[test]
    fn values_hold_and_bad_values_are_a_gap() {
        let p = |t, v: Option<f64>| Point {
            t,
            v: v.map(|v| Envelope {
                first: v,
                last: v,
                lo: v,
                hi: v,
            }),
        };
        let points = [
            p(0, Some(1.0)),
            p(2, Some(3.0)),
            p(4, None),
            p(6, Some(2.0)),
        ];
        let lines = trace(&points, 9, |t| t as f32, |v| v as f32);
        assert_eq!(
            lines,
            [
                vec![(0.0, 1.0), (2.0, 1.0), (2.0, 3.0), (4.0, 3.0)],
                vec![(6.0, 2.0), (9.0, 2.0)]
            ]
        );
    }
}
