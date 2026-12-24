//! Reading a Galaxy dump file.
//!
//! The IDE writes the file as UTF-16 (with byte order mark) on most versions and as
//! ANSI on old ones; both are accepted, as is UTF-8. Fields are comma separated and
//! quoted with `"` when they contain a comma, a quote or a line break (scripts do).
//! A line `:TEMPLATE=<name>` starts a block; the next row starting with `:` is its
//! header (`:Tagname,Area,...`). Lines starting with `;` are comments.
//!
//! Since System Platform 2014 every column name carries its AVEVA data type:
//! `CMD(MxInteger)`, `Level.InputSource(MxReferenceType)`. The type is split off into
//! [`Section::types`]; [`Section::columns`] holds the bare names.

use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum DumpError {
    #[error("this is not a Galaxy dump: no `:TEMPLATE=` line found")]
    NotADump,
    #[error("line {line}: block for template `{template}` has no header row (`:Tagname,...`)")]
    NoHeader { line: usize, template: String },
    #[error("line {line}: unclosed quote")]
    Quote { line: usize },
    #[error("{0}")]
    Templates(String),
}

/// One `:TEMPLATE=` block: the instances of one template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    /// Template name as in AVEVA, including the `$`.
    pub template: String,
    /// Column names, without the leading `:` of the first one and without the type.
    pub columns: Vec<String>,
    /// AVEVA data type per column (`MxInteger`, ...) when the header names it.
    pub types: Vec<Option<String>>,
    pub rows: Vec<Row>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// Line number in the file (1-based), for messages.
    pub line: usize,
    pub values: Vec<String>,
}

impl Section {
    /// AVEVA type of a column, ignoring case of the name.
    pub fn col_type(&self, name: &str) -> Option<&str> {
        self.col(name)
            .and_then(|i| self.types.get(i))
            .and_then(|t| t.as_deref())
    }

    /// Index of a column, ignoring case.
    pub fn col(&self, name: &str) -> Option<usize> {
        self.columns
            .iter()
            .position(|c| c.eq_ignore_ascii_case(name))
    }
}

impl Row {
    pub fn get(&self, i: Option<usize>) -> &str {
        i.and_then(|i| self.values.get(i))
            .map(|s| s.trim())
            .unwrap_or("")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Dump {
    pub sections: Vec<Section>,
    /// Templates and scripts from the export tool (`templates.json`), when given.
    pub templates: Option<crate::templates::GalaxyTemplates>,
}

impl Dump {
    pub fn instance_count(&self) -> usize {
        self.sections.iter().map(|s| s.rows.len()).sum()
    }
}

/// Decode the file bytes to text (UTF-16 LE/BE with BOM, UTF-8, else Windows-1252).
pub fn decode(bytes: &[u8]) -> String {
    let utf16 = |be: bool, b: &[u8]| {
        let units: Vec<u16> = b
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| {
                if be {
                    u16::from_be_bytes([c[0], c[1]])
                } else {
                    u16::from_le_bytes([c[0], c[1]])
                }
            })
            .collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xFF, 0xFE, rest @ ..] => utf16(false, rest),
        [0xFE, 0xFF, rest @ ..] => utf16(true, rest),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        // UTF-16 LE without BOM: ASCII text with every second byte zero.
        [a, 0, b, 0, ..] if *a != 0 && *b != 0 => utf16(false, bytes),
        _ => match std::str::from_utf8(bytes) {
            Ok(s) => s.to_string(),
            Err(_) => bytes.iter().map(|&b| cp1252(b)).collect(),
        },
    }
}

/// Windows-1252 to Unicode (the 0x80..0x9F block differs from Latin-1).
fn cp1252(b: u8) -> char {
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8D}', 'Ž',
        '\u{8F}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9D}',
        'ž', 'Ÿ',
    ];
    match b {
        0x80..=0x9F => HIGH[(b - 0x80) as usize],
        _ => b as char,
    }
}

/// Split CSV text into records, honouring quotes (also across line breaks).
/// Returns (line number of the record's first line, fields).
fn records(text: &str) -> Result<Vec<(usize, Vec<String>)>, DumpError> {
    let mut out = Vec::new();
    let mut fields = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut line = 1usize;
    let mut start = 1usize;
    let mut chars = text.chars().peekable();
    let mut at_field_start = true;
    while let Some(c) = chars.next() {
        if quoted {
            match c {
                '"' if chars.peek() == Some(&'"') => {
                    chars.next();
                    field.push('"');
                }
                '"' => quoted = false,
                '\n' => {
                    line += 1;
                    field.push('\n');
                }
                '\r' => {}
                c => field.push(c),
            }
            continue;
        }
        match c {
            '"' if at_field_start => {
                quoted = true;
                at_field_start = false;
            }
            ',' => {
                fields.push(std::mem::take(&mut field));
                at_field_start = true;
            }
            '\r' => {}
            '\n' => {
                fields.push(std::mem::take(&mut field));
                out.push((start, std::mem::take(&mut fields)));
                line += 1;
                start = line;
                at_field_start = true;
            }
            c => {
                field.push(c);
                at_field_start = false;
            }
        }
    }
    if quoted {
        return Err(DumpError::Quote { line: start });
    }
    if !field.is_empty() || !fields.is_empty() {
        fields.push(field);
        out.push((start, fields));
    }
    Ok(out)
}

/// Parse a Galaxy dump from its raw bytes.
pub fn parse(bytes: &[u8]) -> Result<Dump, DumpError> {
    parse_text(&decode(bytes))
}

/// Parse a Galaxy dump that is already text.
pub fn parse_text(text: &str) -> Result<Dump, DumpError> {
    let mut dump = Dump::default();
    let mut current: Option<(usize, Section, bool)> = None;
    let finish = |cur: Option<(usize, Section, bool)>, dump: &mut Dump| -> Result<(), DumpError> {
        if let Some((line, s, has_header)) = cur {
            if !has_header {
                return Err(DumpError::NoHeader {
                    line,
                    template: s.template,
                });
            }
            dump.sections.push(s);
        }
        Ok(())
    };
    for (line, rec) in records(text)? {
        let first = rec.first().map(|s| s.trim()).unwrap_or("");
        if rec.iter().all(|f| f.trim().is_empty()) || first.starts_with(';') {
            continue;
        }
        if let Some(t) = strip_prefix_ci(first, ":TEMPLATE=") {
            finish(current.take(), &mut dump)?;
            current = Some((
                line,
                Section {
                    template: t.trim().to_string(),
                    columns: Vec::new(),
                    types: Vec::new(),
                    rows: Vec::new(),
                },
                false,
            ));
            continue;
        }
        let Some((_, sec, has_header)) = current.as_mut() else {
            continue; // text before the first block
        };
        if !*has_header {
            if let Some(h) = first.strip_prefix(':') {
                let mut cols: Vec<String> = rec.iter().map(|c| c.trim().to_string()).collect();
                cols[0] = h.trim().to_string();
                let (names, types) = cols.iter().map(|c| split_type(c)).unzip();
                sec.columns = names;
                sec.types = types;
                *has_header = true;
                continue;
            }
            return Err(DumpError::NoHeader {
                line,
                template: sec.template.clone(),
            });
        }
        sec.rows.push(Row { line, values: rec });
    }
    finish(current.take(), &mut dump)?;
    if dump.sections.is_empty() {
        return Err(DumpError::NotADump);
    }
    Ok(dump)
}

/// `CMD(MxInteger)` -> (`CMD`, `MxInteger`).
fn split_type(c: &str) -> (String, Option<String>) {
    if let Some(open) = c.rfind('(') {
        let ty = &c[open + 1..];
        if let Some(ty) = ty.strip_suffix(')') {
            // `MxString[]` is an array.
            let base = ty.strip_suffix("[]").unwrap_or(ty);
            if base.starts_with("Mx") && base.chars().all(|ch| ch.is_ascii_alphanumeric()) {
                return (c[..open].trim().to_string(), Some(ty.to_string()));
            }
        }
    }
    (c.to_string(), None)
}

/// Parse several dump files (e.g. a unit and its contained objects, exported
/// separately) as one: their blocks are put after each other.
pub fn parse_many(files: &[&[u8]]) -> Result<Dump, DumpError> {
    let mut all = Dump::default();
    for f in files {
        // `templates.json` of the export tool can come with the dump files.
        if crate::templates::GalaxyTemplates::looks_like(f) {
            let t = crate::templates::GalaxyTemplates::parse(f).map_err(DumpError::Templates)?;
            match all.templates.as_mut() {
                Some(have) => have.templates.extend(t.templates),
                None => all.templates = Some(t),
            }
            continue;
        }
        all.sections.extend(parse(f)?.sections);
    }
    Ok(all)
}

fn strip_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    (s.len() >= prefix.len() && s[..prefix.len()].eq_ignore_ascii_case(prefix))
        .then(|| &s[prefix.len()..])
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = ":TEMPLATE=$Valve\n:Tagname,Area,ShortDesc,Open.InputSource,Script1.ExecuteText\nYV110311,A1101,\"Inlet, tank 1\",PLC01.Fast.DB110,\"me.X = 1;\nme.Y = \"\"a\"\";\"\n; comment\n\n:TEMPLATE=$Pump\n:Tagname,Area\nPU110301,A1101\n";

    #[test]
    fn blocks_quotes_and_multiline() {
        let d = parse_text(SAMPLE).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(d.sections.len(), 2);
        let v = &d.sections[0];
        assert_eq!(v.template, "$Valve");
        assert_eq!(v.columns[0], "Tagname");
        assert_eq!(v.rows.len(), 1);
        let r = &v.rows[0];
        assert_eq!(r.line, 3);
        assert_eq!(r.values[2], "Inlet, tank 1");
        assert_eq!(r.values[4], "me.X = 1;\nme.Y = \"a\";");
        assert_eq!(d.sections[1].rows[0].line, 9);
        assert_eq!(d.instance_count(), 2);
    }

    #[test]
    fn typed_columns() {
        let d = parse_text(":TEMPLATE=$U.Phase\n:Tagname,UDAs(MxBigString),CMD(MxInteger),CMD.InputSource(MxReferenceType),Odd(name)\nX,<UDAInfo/>,0,---,1\n")
            .unwrap_or_else(|e| panic!("{e}"));
        let s = &d.sections[0];
        assert_eq!(s.template, "$U.Phase");
        assert_eq!(
            s.columns,
            vec!["Tagname", "UDAs", "CMD", "CMD.InputSource", "Odd(name)"]
        );
        assert_eq!(s.col_type("cmd"), Some("MxInteger"));
        assert_eq!(s.col_type("Tagname"), None);
        let two = parse_many(&[
            b":TEMPLATE=$A\n:Tagname\nA1\n",
            b":TEMPLATE=$B\n:Tagname\nB1\n",
        ])
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(two.sections.len(), 2);
    }

    #[test]
    fn utf16_with_bom() {
        let text = ":TEMPLATE=$T\r\n:Tagname,Area\r\nAB123456,Zone é\r\n";
        let mut bytes = vec![0xFF, 0xFE];
        for u in text.encode_utf16() {
            bytes.extend_from_slice(&u.to_le_bytes());
        }
        let d = parse(&bytes).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(d.sections[0].rows[0].values[1], "Zone é");
    }

    #[test]
    fn ansi_fallback() {
        assert_eq!(decode(b"caf\xe9 \x80"), "café €");
    }

    #[test]
    fn errors() {
        assert_eq!(parse_text("a,b\n1,2\n"), Err(DumpError::NotADump));
        assert!(matches!(
            parse_text(":TEMPLATE=$X\nfoo,bar\n"),
            Err(DumpError::NoHeader { line: 2, .. })
        ));
        assert!(matches!(
            parse_text(":TEMPLATE=$X\n:Tagname\n\"open\n"),
            Err(DumpError::Quote { line: 3 })
        ));
    }
}
