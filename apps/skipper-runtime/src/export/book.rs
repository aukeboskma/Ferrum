//! One table and a sheet about it, as an Excel file.

use chrono::{DateTime, NaiveDate, Utc};
use rust_xlsxwriter::{Format, FormatBorder, Workbook, XlsxError};
use serde_json::Value;

/// Longest text that Excel takes in one cell.
const MAX_TEXT: usize = 32_767;

#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    Empty,
    Number(f64),
    Text(String),
    Time(DateTime<Utc>),
}

impl Cell {
    pub fn minutes(from: DateTime<Utc>, to: DateTime<Utc>) -> Cell {
        let m = (to - from).num_milliseconds() as f64 / 60_000.0;
        Cell::Number((m * 100.0).round() / 100.0)
    }

    /// A value from the audit trail or the alarm history. A number that was stored as text
    /// becomes a number, unless that would change it (`007`).
    pub fn value(v: &Value) -> Cell {
        match v {
            Value::Null => Cell::Empty,
            Value::Number(n) => n.as_f64().map_or(Cell::Empty, Cell::Number),
            Value::String(s) => match s.parse::<f64>() {
                Ok(n) if n.is_finite() && n.to_string() == *s => Cell::Number(n),
                _ => Cell::Text(s.clone()),
            },
            other => Cell::Text(other.to_string()),
        }
    }
}

pub struct Table {
    pub title: String,
    pub heads: Vec<String>,
    pub rows: Vec<Vec<Cell>>,
    /// There was more than fits.
    pub cut: bool,
}

impl Table {
    pub fn new(heads: Vec<String>, rows: Vec<Vec<Cell>>, cut: bool) -> Table {
        Table {
            title: String::new(),
            heads,
            rows,
            cut,
        }
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }
}

/// Excel counts days from 30 December 1899, without a time zone.
fn serial(t: DateTime<Utc>, zone: chrono_tz::Tz) -> f64 {
    let zero = NaiveDate::from_ymd_opt(1899, 12, 30).unwrap_or_default();
    let local = t.with_timezone(&zone).naive_local();
    (local - zero.and_time(chrono::NaiveTime::MIN)).num_milliseconds() as f64 / 86_400_000.0
}

fn fits(s: &str) -> &str {
    s.char_indices().nth(MAX_TEXT).map_or(s, |(i, _)| &s[..i])
}

pub fn write(
    table: Table,
    about: &str,
    info: Vec<(String, Cell)>,
    zone: chrono_tz::Tz,
) -> Result<Vec<u8>, XlsxError> {
    let bold = Format::new()
        .set_bold()
        .set_border_bottom(FormatBorder::Thin);
    let time = Format::new().set_num_format("yyyy-mm-dd hh:mm:ss.000");
    let plain = Format::new();
    let mut wb = Workbook::new();

    // Rows go to a temporary file as they are written, so a big export needs little memory.
    let ws = wb.add_worksheet_with_constant_memory()?;
    ws.set_name(&table.title)?;
    ws.set_freeze_panes(1, 0)?;
    let last = u16::try_from(table.heads.len().max(1) - 1).unwrap_or(u16::MAX);
    ws.autofilter(
        0,
        0,
        u32::try_from(table.rows.len()).unwrap_or(u32::MAX),
        last,
    )?;
    for (i, h) in (0u16..).zip(&table.heads) {
        let column = table
            .rows
            .iter()
            .take(200)
            .filter_map(|r| r.get(usize::from(i)));
        let width = column.map(|c| match c {
            Cell::Time(_) => 23,
            Cell::Text(t) => t.chars().count() + 1,
            _ => 10,
        });
        let width = width.max().unwrap_or(10).max(h.chars().count() + 3).min(60);
        ws.set_column_width(i, width as f64)?;
        ws.write_string_with_format(0, i, fits(h), &bold)?;
    }
    for (r, row) in (1u32..).zip(&table.rows) {
        for (c, cell) in (0u16..).zip(row) {
            match cell {
                Cell::Empty => {}
                Cell::Number(n) if n.is_finite() => {
                    ws.write_number(r, c, *n)?;
                }
                Cell::Number(n) => {
                    ws.write_string(r, c, n.to_string())?;
                }
                Cell::Text(t) => {
                    ws.write_string(r, c, fits(t))?;
                }
                Cell::Time(t) => {
                    ws.write_number_with_format(r, c, serial(*t, zone), &time)?;
                }
            }
        }
    }

    let ws = wb.add_worksheet();
    ws.set_name(about)?;
    ws.set_column_width(0, 24)?;
    ws.set_column_width(1, 40)?;
    for (r, (label, cell)) in (0u32..).zip(&info) {
        ws.write_string_with_format(r, 0, fits(label), &plain)?;
        match cell {
            Cell::Empty => {}
            Cell::Number(n) => {
                ws.write_number(r, 1, *n)?;
            }
            Cell::Text(t) => {
                ws.write_string(r, 1, fits(t))?;
            }
            Cell::Time(t) => {
                ws.write_number_with_format(r, 1, serial(*t, zone), &time)?;
            }
        }
    }
    wb.save_to_buffer()
}
