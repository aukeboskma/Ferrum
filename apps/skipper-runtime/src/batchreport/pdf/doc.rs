//! A small page layout on top of `krilla`: text with measured widths, tables that go on over
//! pages, boxes and lines. Pages are kept as lists of shapes until the end, because the
//! footer needs the number of pages.
//!
//! The file is PDF/A-2b, the archive format, so the fonts are inside. Units are points
//! (1/72 inch), `y` goes down.

use chrono::{DateTime, Datelike, Timelike, Utc};
use krilla::color::rgb;
use krilla::configure::{validate::Archival, ConfigurationBuilder};
use krilla::geom::{PathBuilder, Point, Rect};
use krilla::metadata::Metadata;
use krilla::page::PageSettings;
use krilla::paint::{Fill, Stroke};
use krilla::text::{Font, TextDirection};
use krilla::{Document, SerializeSettings};

const REGULAR: &[u8] = include_bytes!("../../../fonts/LiberationSans-Regular.ttf");
const BOLD: &[u8] = include_bytes!("../../../fonts/LiberationSans-Bold.ttf");

/// A4.
const PAGE: (f32, f32) = (595.0, 842.0);
pub const LEFT: f32 = 40.0;
/// Width between the margins.
pub const WIDTH: f32 = PAGE.0 - 2.0 * LEFT;
const TOP: f32 = 40.0;
const BOTTOM: f32 = PAGE.1 - 52.0;
const LINE: f32 = 1.3;
/// Longest piece of a table row that is kept together, in lines.
const MAX_LINES: usize = 40;

pub type Color = [u8; 3];
pub const BLACK: Color = [29, 35, 41];
pub const MUTED: Color = [90, 99, 108];
pub const RULE: Color = [200, 206, 212];
pub const SHADE: Color = [240, 242, 244];

enum Op {
    Text {
        x: f32,
        /// Baseline.
        y: f32,
        size: f32,
        bold: bool,
        color: Color,
        text: String,
    },
    Rect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        color: Color,
    },
    Line {
        points: Vec<(f32, f32)>,
        width: f32,
        color: Color,
    },
}

pub struct Column {
    pub title: String,
    pub width: f32,
    pub right: bool,
}

impl Column {
    pub fn new(title: String, width: f32) -> Column {
        Column {
            title,
            width,
            right: false,
        }
    }

    pub fn right(mut self) -> Column {
        self.right = true;
        self
    }
}

pub struct Info {
    pub title: String,
    pub language: String,
    pub made: DateTime<Utc>,
}

pub struct Doc {
    faces: [ttf_parser::Face<'static>; 2],
    pages: Vec<Vec<Op>>,
    /// Where the next thing comes on the last page.
    pub y: f32,
}

impl Doc {
    pub fn new() -> Result<Doc, String> {
        let face = |data| ttf_parser::Face::parse(data, 0).map_err(|e| e.to_string());
        Ok(Doc {
            faces: [face(REGULAR)?, face(BOLD)?],
            pages: vec![Vec::new()],
            y: TOP,
        })
    }

    fn face(&self, bold: bool) -> &ttf_parser::Face<'static> {
        &self.faces[usize::from(bold)]
    }

    /// The text as the font can show it. PDF/A does not allow characters without a glyph.
    fn clean(&self, text: &str, bold: bool) -> String {
        let private = |c: char| ('\u{e000}'..='\u{f8ff}').contains(&c);
        text.chars()
            .map(|c| match c {
                c if c.is_whitespace() => ' ',
                c if c.is_control() || private(c) => '?',
                c if self.face(bold).glyph_index(c).is_none() => '?',
                c => c,
            })
            .collect()
    }

    pub fn width(&self, text: &str, size: f32, bold: bool) -> f32 {
        let face = self.face(bold);
        let units: u32 = text
            .chars()
            .filter_map(|c| face.glyph_hor_advance(face.glyph_index(c)?))
            .map(u32::from)
            .sum();
        units as f32 * size / f32::from(face.units_per_em())
    }

    /// Break at spaces, and inside a word when it is wider than a line of its own.
    fn wrap(&self, text: &str, size: f32, bold: bool, width: f32) -> Vec<String> {
        let mut out = Vec::new();
        for paragraph in text.lines() {
            let mut line = String::new();
            for word in self.clean(paragraph, bold).split_whitespace() {
                let longer = if line.is_empty() {
                    word.to_string()
                } else {
                    format!("{line} {word}")
                };
                if self.width(&longer, size, bold) <= width {
                    line = longer;
                    continue;
                }
                if !line.is_empty() {
                    out.push(std::mem::take(&mut line));
                }
                for c in word.chars() {
                    line.push(c);
                    if line.chars().count() > 1 && self.width(&line, size, bold) > width {
                        line.pop();
                        out.push(std::mem::replace(&mut line, c.to_string()));
                    }
                }
            }
            out.push(line);
        }
        if out.is_empty() {
            out.push(String::new());
        }
        out
    }

    fn push(&mut self, op: Op) {
        if let Some(p) = self.pages.last_mut() {
            p.push(op);
        }
    }

    pub fn new_page(&mut self) {
        self.pages.push(Vec::new());
        self.y = TOP;
    }

    /// Start a new page unless `height` still fits on this one.
    pub fn need(&mut self, height: f32) {
        if self.y + height > BOTTOM && self.y > TOP {
            self.new_page();
        }
    }

    pub fn text(&mut self, x: f32, y: f32, size: f32, bold: bool, color: Color, text: &str) {
        let text = self.clean(text, bold);
        self.push(Op::Text {
            x,
            y,
            size,
            bold,
            color,
            text,
        });
    }

    pub fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: Color) {
        if w > 0.0 && h > 0.0 {
            self.push(Op::Rect { x, y, w, h, color });
        }
    }

    pub fn line(&mut self, points: Vec<(f32, f32)>, width: f32, color: Color) {
        if points.len() > 1 {
            self.push(Op::Line {
                points,
                width,
                color,
            });
        }
    }

    /// Text over the full width, or indented, below what is there.
    pub fn paragraph(&mut self, text: &str, size: f32, bold: bool, color: Color) {
        for l in self.wrap(text, size, bold, WIDTH) {
            self.need(size * LINE);
            self.text(LEFT, self.y + size, size, bold, color, &l);
            self.y += size * LINE;
        }
    }

    /// Heading of a section; `keep` is the height that must follow on the same page.
    pub fn heading(&mut self, text: &str, keep: f32) {
        self.y += 14.0;
        self.need(20.0 + keep);
        self.paragraph(text, 12.0, true, BLACK);
        self.y += 4.0;
    }

    pub fn table(&mut self, columns: &[Column], rows: &[Vec<String>]) {
        const SIZE: f32 = 8.0;
        const PAD: f32 = 3.0;
        let line = SIZE * LINE;
        let cells = |d: &Doc, row: &[String], bold: bool| -> Vec<Vec<String>> {
            columns
                .iter()
                .zip(row)
                .map(|(c, t)| d.wrap(t, SIZE, bold, c.width - 2.0 * PAD))
                .collect()
        };
        let height = |lines: usize| lines as f32 * line + 2.0 * PAD;
        let tallest = |cells: &[Vec<String>]| cells.iter().map(Vec::len).max().unwrap_or(1);
        let draw = |d: &mut Doc, cells: &[Vec<String>], bold: bool| {
            let mut x = LEFT;
            for (c, lines) in columns.iter().zip(cells) {
                for (i, l) in lines.iter().enumerate() {
                    let tx = if c.right {
                        x + c.width - PAD - d.width(l, SIZE, bold)
                    } else {
                        x + PAD
                    };
                    let y = d.y + PAD + SIZE + i as f32 * line;
                    d.text(tx, y, SIZE, bold, if bold { MUTED } else { BLACK }, l);
                }
                x += c.width;
            }
            d.y += height(tallest(cells));
            d.line(vec![(LEFT, d.y), (x, d.y)], 0.4, RULE);
        };
        let titles: Vec<String> = columns.iter().map(|c| c.title.clone()).collect();
        let head = cells(self, &titles, true);
        let head_height = height(tallest(&head));
        self.need(head_height + height(1));
        draw(self, &head, true);
        for row in rows {
            let all = cells(self, row, false);
            for start in (0..tallest(&all)).step_by(MAX_LINES) {
                let part: Vec<Vec<String>> = all
                    .iter()
                    .map(|l| l.iter().skip(start).take(MAX_LINES).cloned().collect())
                    .collect();
                let page = self.pages.len();
                self.need(height(tallest(&part)));
                if self.pages.len() > page {
                    draw(self, &head, true);
                }
                draw(self, &part, false);
            }
        }
    }

    /// Put `footer(page, pages)` (left, right) below every page and write the file.
    pub fn finish(
        mut self,
        info: Info,
        footer: impl Fn(usize, usize) -> (String, String),
    ) -> Result<Vec<u8>, String> {
        let count = self.pages.len();
        let size = 7.5;
        for i in 0..count {
            let (left, right) = footer(i + 1, count);
            let right = self.clean(&right, false);
            let x = LEFT + WIDTH - self.width(&right, size, false);
            let y = PAGE.1 - 30.0;
            let text = |x, text| Op::Text {
                x,
                y,
                size,
                bold: false,
                color: MUTED,
                text,
            };
            let ops = [
                Op::Line {
                    points: vec![(LEFT, y - 11.0), (LEFT + WIDTH, y - 11.0)],
                    width: 0.4,
                    color: RULE,
                },
                text(LEFT, self.clean(&left, false)),
                text(x, right),
            ];
            self.pages[i].extend(ops);
        }
        write(self.pages, info)
    }

    /// Everything written on the pages, for tests.
    #[cfg(test)]
    pub fn all_text(&self) -> Vec<&str> {
        self.pages
            .iter()
            .flatten()
            .filter_map(|o| match o {
                Op::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    /// The lowest and rightmost points used, for tests.
    #[cfg(test)]
    pub fn extent(&self) -> (f32, f32) {
        let mut e = (0.0_f32, 0.0_f32);
        for o in self.pages.iter().flatten() {
            let (x, y) = match o {
                Op::Text {
                    x,
                    y,
                    size,
                    bold,
                    text,
                    ..
                } => (x + self.width(text, *size, *bold), *y),
                Op::Rect { x, y, w, h, .. } => (x + w, y + h),
                Op::Line { points, .. } => points
                    .iter()
                    .fold((0.0, 0.0), |a, p| (p.0.max(a.0), p.1.max(a.1))),
            };
            e = (e.0.max(x), e.1.max(y));
        }
        e
    }
}

fn write(pages: Vec<Vec<Op>>, info: Info) -> Result<Vec<u8>, String> {
    let font = |data: &'static [u8]| {
        Font::new(data.to_vec().into(), 0).ok_or_else(|| "font not usable".to_string())
    };
    let fonts = [font(REGULAR)?, font(BOLD)?];
    let configuration = ConfigurationBuilder::new()
        .with_archival_validator(Archival::A2_B)
        .finish()
        .map_err(|e| format!("{e:?}"))?;
    let mut doc = Document::new_with(SerializeSettings {
        configuration,
        ..Default::default()
    });
    let color = |c: Color| rgb::Color::new(c[0], c[1], c[2]);
    let fill = |c: Color| Fill {
        paint: color(c).into(),
        ..Default::default()
    };
    for ops in pages {
        let settings = PageSettings::from_wh(PAGE.0, PAGE.1).ok_or("page size")?;
        let mut page = doc.start_page_with(settings);
        let mut s = page.surface();
        for op in ops {
            match op {
                Op::Text {
                    x,
                    y,
                    size,
                    bold,
                    color,
                    text,
                } => {
                    s.set_stroke(None);
                    s.set_fill(Some(fill(color)));
                    s.draw_text(
                        Point::from_xy(x, y),
                        fonts[usize::from(bold)].clone(),
                        size,
                        &text,
                        false,
                        TextDirection::Auto,
                    );
                }
                Op::Rect { x, y, w, h, color } => {
                    let Some(r) = Rect::from_xywh(x, y, w, h) else {
                        continue;
                    };
                    let mut p = PathBuilder::new();
                    p.push_rect(r);
                    s.set_stroke(None);
                    s.set_fill(Some(fill(color)));
                    if let Some(p) = p.finish() {
                        s.draw_path(&p);
                    }
                }
                Op::Line {
                    points,
                    width,
                    color: c,
                } => {
                    let mut p = PathBuilder::new();
                    for (i, (x, y)) in points.iter().enumerate() {
                        if i == 0 {
                            p.move_to(*x, *y);
                        } else {
                            p.line_to(*x, *y);
                        }
                    }
                    s.set_fill(None);
                    s.set_stroke(Some(Stroke {
                        paint: color(c).into(),
                        width,
                        ..Default::default()
                    }));
                    if let Some(p) = p.finish() {
                        s.draw_path(&p);
                    }
                }
            }
        }
        s.finish();
        page.finish();
    }
    let t = info.made;
    let number = |n: u32| u8::try_from(n).unwrap_or_default();
    let made = krilla::metadata::DateTime::new(u16::try_from(t.year()).unwrap_or(1970))
        .month(number(t.month()))
        .day(number(t.day()))
        .hour(number(t.hour()))
        .minute(number(t.minute()))
        .second(number(t.second()))
        .utc_offset_hour(0)
        .utc_offset_minute(0);
    doc.set_metadata(
        Metadata::new()
            .title(info.title)
            .language(info.language)
            .creator(format!("Skipper {}", env!("CARGO_PKG_VERSION")))
            .creation_date(made),
    );
    doc.finish().map_err(|e| format!("{e:?}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc() -> Doc {
        Doc::new().unwrap_or_else(|e| panic!("{e}"))
    }

    #[test]
    fn wraps_words_and_long_tags() {
        let d = doc();
        assert_eq!(d.wrap("a b", 8.0, false, 100.0), ["a b"]);
        assert_eq!(d.wrap("", 8.0, false, 100.0), [""]);
        assert_eq!(d.wrap("one\ntwo", 8.0, false, 100.0), ["one", "two"]);
        let tag = "WW100100_TA100200_Xfer.Status";
        let lines = d.wrap(tag, 8.0, false, 50.0);
        assert!(lines.len() > 1);
        assert_eq!(lines.concat(), tag);
        assert!(lines.iter().all(|l| d.width(l, 8.0, false) <= 50.0));
        // Narrower than a single character: no endless loop, nothing lost.
        assert_eq!(d.wrap("abc", 8.0, false, 1.0).concat(), "abc");
    }

    #[test]
    fn unknown_characters_are_replaced() {
        let d = doc();
        assert_eq!(d.clean("°C é → 日\u{1}\t\u{f001}", false), "°C é → ?? ?");
    }

    #[test]
    fn long_rows_stay_on_the_page() {
        let mut d = doc();
        let cols = [
            Column::new("A".into(), 60.0),
            Column::new("B".into(), 100.0).right(),
        ];
        let rows: Vec<_> = (0..80)
            .map(|i| vec!["word ".repeat(if i == 7 { 900 } else { 3 }), i.to_string()])
            .collect();
        d.table(&cols, &rows);
        assert!(d.pages.len() > 2);
        let (x, y) = d.extent();
        assert!(x <= LEFT + WIDTH && y <= BOTTOM, "{x} {y}");
        // The titles are on every page.
        assert_eq!(
            d.all_text().iter().filter(|t| **t == "A").count(),
            d.pages.len()
        );
    }
}
