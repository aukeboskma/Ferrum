//! Reading files into the central I/O list: STEP 7 sources and symbol tables, CSV and Excel.
//!
//! Nothing is saved here. The result goes back to the screen, where the engineer looks at
//! it and saves it like any other edit.

use calamine::{Data, Reader};
use serde::{Deserialize, Serialize};
use skipper_aveva::item;
use skipper_core::DataType;
use skipper_model::IoPoint;
use skipper_model::{AddressKind, TagAddress};
use skipper_s7::S7Address;
use skipper_step7::{symbols, Source, Target};
use std::io::Cursor;

/// Problems listed one by one; the rest is only counted.
const MAX_PROBLEMS: usize = 200;

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Options {
    /// PLC of lines that do not name one.
    pub device: String,
    /// Put in front of every tag name, e.g. to keep the same symbols of two PLCs apart.
    pub prefix: String,
    /// STEP 7: take the members of these DBs (names as in [`Parsed::dbs`]).
    pub dbs: Vec<String>,
    /// STEP 7: take the operands (I, Q, M, PI, T, C) of the symbol table.
    pub operands: bool,
}

#[derive(Debug, Default, Serialize)]
pub struct Parsed {
    pub points: Vec<IoPoint>,
    /// Data blocks found in STEP 7 sources, to choose from.
    pub dbs: Vec<Db>,
    /// Operands found in a symbol table.
    pub operands: usize,
    pub problems: Vec<String>,
    pub problem_count: usize,
}

#[derive(Debug, Serialize)]
pub struct Db {
    pub name: String,
    pub number: u16,
    pub members: usize,
}

impl Parsed {
    fn problem(&mut self, p: impl Into<String>) {
        self.problem_count += 1;
        if self.problems.len() < MAX_PROBLEMS {
            self.problems.push(p.into());
        }
    }

    fn add(&mut self, at: &str, p: IoPoint) {
        match p.normalized() {
            Ok(p) => self.points.push(p),
            Err(e) => self.problem(format!("{at}{e}")),
        }
    }
}

/// Read one or more files; STEP 7 symbols and sources that belong together go in one call.
pub fn parse(files: &[(String, Vec<u8>)], opts: &Options) -> Parsed {
    let mut out = Parsed::default();
    let mut source = Source::default();
    let mut table = Vec::new();
    let mut step7 = false;
    for (name, bytes) in files {
        let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
        match ext.as_str() {
            "awl" | "scl" | "db" | "udt" => {
                step7 = true;
                if let Err(e) = source.add(&text(bytes)) {
                    out.problem(format!("{name}: {e}"));
                }
            }
            "sdf" | "asc" | "seq" => {
                step7 = true;
                table.extend(symbols::parse(&text(bytes)));
            }
            "xlsx" | "xlsm" | "xlsb" | "xls" | "ods" => match sheet(bytes) {
                Ok(rows) => lines(name, rows, opts, &mut out),
                Err(e) => out.problem(format!("{name}: {e}")),
            },
            _ => lines(name, csv(&text(bytes)), opts, &mut out),
        }
    }
    if step7 {
        from_step7(&source, &table, opts, &mut out);
    }
    out
}

fn from_step7(source: &Source, table: &[symbols::Symbol], opts: &Options, out: &mut Parsed) {
    let (layouts, problems) = skipper_step7::layouts(source, table);
    for p in problems {
        out.problem(p);
    }
    for db in &layouts {
        let Some(number) = db.number else { continue };
        out.dbs.push(Db {
            name: db.name.clone(),
            number,
            members: db.members.len(),
        });
        if !opts.dbs.contains(&db.name) {
            continue;
        }
        for m in &db.members {
            let p = IoPoint {
                name: format!("{}{}.{}", opts.prefix, db.name, m.path),
                device: opts.device.clone(),
                address: item::step7(&m.address, m.address.data_type),
                data_type: m.address.data_type,
                description: m.comment.clone(),
            };
            out.add("", p);
        }
    }
    for s in table {
        let Target::Operand(a) = s.target() else {
            continue;
        };
        out.operands += 1;
        if opts.operands {
            let p = IoPoint {
                name: format!("{}{}", opts.prefix, s.name),
                device: opts.device.clone(),
                // As written in the table: a German project keeps its E and A.
                address: s.address.clone(),
                data_type: a.data_type,
                description: s.comment.clone(),
            };
            out.add("", p);
        }
    }
}

/// UTF-16 with a byte order mark (Excel's "Unicode text"), UTF-8, or else Latin-1, which is
/// close enough to Windows-1252 for names and comments.
fn text(bytes: &[u8]) -> String {
    let utf16 = |le: bool| -> String {
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| {
                let b = [c[0], c[1]];
                if le {
                    u16::from_le_bytes(b)
                } else {
                    u16::from_be_bytes(b)
                }
            })
            .collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xFF, 0xFE, ..] => utf16(true),
        [0xFE, 0xFF, ..] => utf16(false),
        _ => match std::str::from_utf8(bytes) {
            Ok(s) => s.trim_start_matches('\u{feff}').to_string(),
            Err(_) => bytes.iter().map(|&b| char::from(b)).collect(),
        },
    }
}

/// First sheet of a workbook that has anything in it.
fn sheet(bytes: &[u8]) -> Result<Vec<Vec<String>>, String> {
    let mut book =
        calamine::open_workbook_auto_from_rs(Cursor::new(bytes)).map_err(|e| e.to_string())?;
    for name in book.sheet_names() {
        let range = book.worksheet_range(&name).map_err(|e| e.to_string())?;
        if range.is_empty() {
            continue;
        }
        return Ok(range
            .rows()
            .map(|r| {
                r.iter()
                    .map(|c| match c {
                        Data::Empty | Data::Error(_) => String::new(),
                        c => c.to_string().trim().to_string(),
                    })
                    .collect()
            })
            .collect());
    }
    Err("the workbook is empty".into())
}

/// CSV with quotes; the separator (`;`, tab or `,`) is taken from the first line.
fn csv(text: &str) -> Vec<Vec<String>> {
    let first = text.lines().next().unwrap_or("");
    let sep = [';', '\t', ',']
        .into_iter()
        .find(|s| first.contains(*s))
        .unwrap_or(';');
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                cell.push('"');
            }
            '"' if quoted => quoted = false,
            // Only at the start of a cell: `3" valve` is an ordinary text.
            '"' if cell.trim().is_empty() => {
                cell.clear();
                quoted = true;
            }
            c if c == sep && !quoted => row.push(std::mem::take(&mut cell).trim().to_string()),
            '\n' if !quoted => {
                row.push(std::mem::take(&mut cell).trim().to_string());
                rows.push(std::mem::take(&mut row));
            }
            c => cell.push(c),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell.trim().to_string());
        rows.push(row);
    }
    rows
}

/// Column headings, in English and Dutch.
const HEADINGS: [&[&str]; 5] = [
    &[
        "name", "tag", "tagname", "tag name", "symbol", "naam", "tagnaam", "symbool",
    ],
    &["plc", "device"],
    &["address", "adres", "plc address", "plc-adres"],
    &["type", "data type", "datatype", "data_type"],
    &["description", "comment", "omschrijving", "commentaar"],
];

/// Table rows to points. Without headings the columns are name, PLC, address, type and
/// description, the order in which the screen copies and exports them.
fn lines(file: &str, rows: Vec<Vec<String>>, opts: &Options, out: &mut Parsed) {
    let mut rows = rows
        .into_iter()
        .enumerate()
        .filter(|(_, r)| r.iter().any(|c| !c.is_empty()))
        .peekable();
    let mut columns: [Option<usize>; 5] = std::array::from_fn(Some);
    if let Some((_, first)) = rows.peek() {
        let found = HEADINGS.map(|h| {
            first
                .iter()
                .position(|c| h.contains(&c.to_lowercase().as_str()))
        });
        if found[0].is_some() && found[2].is_some() {
            columns = found;
            rows.next();
        }
    }
    for (n, row) in rows {
        let at = format!("{file}, line {}: ", n + 1);
        let get = |i: usize| {
            columns[i]
                .and_then(|c| row.get(c))
                .map(String::as_str)
                .unwrap_or("")
        };
        let (address, named) = match address(get(2), get(3)) {
            Ok(a) => a,
            Err(e) => {
                out.problem(format!("{at}{e}"));
                continue;
            }
        };
        let device = [get(1), &opts.device, named.as_deref().unwrap_or("")]
            .into_iter()
            .find(|d| !d.is_empty())
            .unwrap_or("")
            .to_string();
        if device.is_empty() {
            out.problem(format!("{at}no PLC"));
            continue;
        }
        let p = IoPoint {
            name: format!("{}{}", opts.prefix, get(0)),
            device,
            address: address.0,
            data_type: address.1,
            description: get(4).to_string(),
        };
        out.add(&at, p);
    }
}

type Address = ((String, DataType), Option<String>);

/// Address and type as written in a file. Also takes System Platform references such as
/// `PLC01.Slow.DB10,X4.02`, and then returns the DI object they name.
fn address(text: &str, data_type: &str) -> Result<Address, String> {
    let ty = match data_type {
        "" => None,
        t => Some(t.parse::<DataType>().map_err(|e| e.to_string())?),
    };
    let kind = AddressKind::of(text);
    if kind != AddressKind::S7 {
        let a = TagAddress::parse(text, ty)?;
        return Ok(((kind.tidy(text), a.data_type()), None));
    }
    let base = text.split(':').next().unwrap_or("").trim();
    let written = match ty {
        Some(t) => format!("{base}:{t}").parse::<S7Address>(),
        None => text.parse::<S7Address>(),
    };
    match written {
        Ok(a) => Ok(((base.to_string(), a.data_type), None)),
        // A STEP 7 address that does not fit its type stays an error.
        Err(e) if base.parse::<S7Address>().is_ok() => Err(e.to_string()),
        Err(e) => match item::parse_source(text) {
            item::Source::Io(r) => {
                let t = ty.unwrap_or(r.address.data_type);
                if !skipper_model::io::compatible(r.address.data_type, t) {
                    return Err(format!("`{text}` is not {t}"));
                }
                Ok(((item::step7(&r.address, t), t), r.di_object))
            }
            _ => Err(e.to_string()),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(name: &str, text: &str, opts: &Options) -> Parsed {
        parse(&[(name.to_string(), text.as_bytes().to_vec())], opts)
    }

    fn show(p: &Parsed) -> Vec<String> {
        p.points
            .iter()
            .map(|p| {
                format!(
                    "{}|{}|{}|{}|{}",
                    p.name, p.device, p.address, p.data_type, p.description
                )
            })
            .collect()
    }

    #[test]
    fn csv_with_headings_in_any_order() {
        let p = run(
            "io.csv",
            "Omschrijving;Tagnaam;Type;Adres;PLC\n\"klep; open\";YV1.Open;BOOL;db1.dbx0.0;PLC1\n\
             niveau;LT1;;DB1.DBD4:REAL;\n;;;;\nfout;X;;DB1.DBQ4;PLC1\nfout;Y;REAL;DB1.DBW4;PLC1\n",
            &Options {
                device: "PLC9".into(),
                ..Default::default()
            },
        );
        assert_eq!(
            show(&p),
            [
                "YV1.Open|PLC1|DB1.DBX0.0|BOOL|klep; open",
                "LT1|PLC9|DB1.DBD4|REAL|niveau",
            ]
        );
        assert_eq!(p.problem_count, 2);
        assert!(
            p.problems[0].starts_with("io.csv, line 5: "),
            "{:?}",
            p.problems
        );
    }

    #[test]
    fn rows_without_headings_and_a_plc() {
        let p = run(
            "clip.txt",
            "A\tPLC1\tMW2\tINT\tx\nB\t\tM0.1\n",
            &Options::default(),
        );
        assert_eq!(show(&p), ["A|PLC1|MW2|INT|x"]);
        assert_eq!(p.problems, ["clip.txt, line 2: no PLC"]);
    }

    #[test]
    fn system_platform_references() {
        let p = run(
            "io.csv",
            "name;address\nA;PLC01.Slow.DB10,X4.02\nB;PLC01.Slow.DB10,REAL8\n",
            &Options {
                prefix: "P1_".into(),
                ..Default::default()
            },
        );
        assert_eq!(
            show(&p),
            ["P1_A|PLC01|DB10.DBX4.2|BOOL|", "P1_B|PLC01|DB10.DBD8|REAL|"]
        );
    }

    #[test]
    fn step7_symbols_with_a_source() {
        let files = [
            (
                "s.SDF".to_string(),
                b"\"Pump_On\",\"A 4.1\",\"BOOL\",\"pump\"\r\n\"Motors\",\"DB 10\",\"DB 10\",\"\"\r\n"
                    .to_vec(),
            ),
            (
                "m.AWL".to_string(),
                b"DATA_BLOCK \"Motors\"\nSTRUCT\n Run : BOOL ; //running\n Speed : REAL ;\nEND_STRUCT ;\nBEGIN\nEND_DATA_BLOCK\n"
                    .to_vec(),
            ),
        ];
        let mut opts = Options {
            device: "PLC1".into(),
            ..Default::default()
        };
        let p = parse(&files, &opts);
        assert!(p.points.is_empty(), "nothing chosen yet");
        assert_eq!((p.operands, p.dbs.len(), p.dbs[0].members), (1, 1, 2));

        opts.operands = true;
        opts.dbs = vec!["Motors".into()];
        assert_eq!(
            show(&parse(&files, &opts)),
            [
                "Motors.Run|PLC1|DB10.DBX0.0|BOOL|running",
                "Motors.Speed|PLC1|DB10.DBD2|REAL|",
                "Pump_On|PLC1|A4.1|BOOL|pump",
            ]
        );
    }

    #[test]
    fn utf16_text() {
        let mut b = vec![0xFF, 0xFE];
        for u in "name\taddress\tplc\nK\u{e9}\tM0.0\tPLC1\n".encode_utf16() {
            b.extend(u.to_le_bytes());
        }
        let p = parse(&[("x.txt".into(), b)], &Options::default());
        assert_eq!(show(&p), ["K\u{e9}|PLC1|M0.0|BOOL|"]);
    }
}
