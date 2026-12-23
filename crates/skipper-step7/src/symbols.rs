//! STEP 7 Classic symbol table exports: `.SDF` (quoted, comma separated), `.ASC`
//! (fixed width, `126,` prefix) and `.SEQ` (tab separated).

use serde::Serialize;
use skipper_s7::S7Address;

/// One row of the symbol table.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Symbol {
    pub name: String,
    /// Address as written in the table, e.g. `M 10.0`, `DB 10`, `FB 1`.
    pub address: String,
    pub data_type: String,
    pub comment: String,
}

/// What a symbol refers to.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    /// An operand that can be read as a tag (I, Q, M, PI/PQ, T, C).
    Operand(S7Address),
    /// A block: `DB`, `FB`, `FC`, `OB`, `UDT`, `SFB`, `SFC`, `VAT`.
    Block {
        kind: String,
        number: u16,
    },
    Unknown,
}

impl Symbol {
    pub fn target(&self) -> Target {
        let compact: String = self.address.split_whitespace().collect();
        let up = compact.to_ascii_uppercase();
        for kind in ["UDT", "SFB", "SFC", "VAT", "DB", "FB", "FC", "OB"] {
            if let Some(n) = up.strip_prefix(kind) {
                if let Ok(number) = n.parse::<u16>() {
                    return Target::Block {
                        kind: kind.to_string(),
                        number,
                    };
                }
            }
        }
        let with_type = format!("{compact}:{}", self.data_type.trim());
        match with_type.parse::<S7Address>() {
            Ok(a) => Target::Operand(a),
            Err(_) => compact
                .parse::<S7Address>()
                .map_or(Target::Unknown, Target::Operand),
        }
    }
}

fn unquote(s: &str) -> String {
    s.trim()
        .strip_prefix('"')
        .and_then(|x| x.strip_suffix('"'))
        .unwrap_or(s.trim())
        .trim()
        .to_string()
}

/// Split a `.SDF` line: `"name","address","type","comment"` (quotes may contain commas).
fn sdf_fields(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    for c in line.chars() {
        match c {
            '"' => quoted = !quoted,
            ',' if !quoted => out.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    out.push(cur);
    out.into_iter().map(|f| f.trim().to_string()).collect()
}

/// `.ASC`: `126,` + symbol (24) + address (12) + data type (10) + comment (80).
fn asc_fields(rest: &str) -> Vec<String> {
    let chars: Vec<char> = rest.chars().collect();
    let take = |a: usize, b: usize| -> String {
        chars
            .get(a.min(chars.len())..b.min(chars.len()))
            .map(|s| s.iter().collect::<String>().trim().to_string())
            .unwrap_or_default()
    };
    vec![take(0, 24), take(24, 36), take(36, 46), take(46, 126)]
}

/// Parse any of the three formats (detected per line).
pub fn parse(text: &str) -> Vec<Symbol> {
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|line| {
            let f = if let Some(rest) = line.strip_prefix("126,") {
                asc_fields(rest)
            } else if line.contains('\t') {
                line.split('\t').map(unquote).collect()
            } else {
                sdf_fields(line)
            };
            let name = unquote(f.first()?);
            let address = unquote(f.get(1)?);
            if name.is_empty() || address.is_empty() {
                return None;
            }
            Some(Symbol {
                name,
                address,
                data_type: f.get(2).map(|s| unquote(s)).unwrap_or_default(),
                comment: f.get(3).map(|s| unquote(s)).unwrap_or_default(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use skipper_core::DataType;

    #[test]
    fn sdf() {
        let t =
            "\"Motor1_Run          \",\"M      10.0\",\"BOOL      \",\"Motor 1 draait, ok\"\r\n\
                 \"DB_Motoren\",\"DB     10\",\"DB     10\",\"\"\r\n\
                 \"TT101\",\"PIW  256\",\"INT\",\"temperatuur\"\r\n";
        let s = parse(t);
        assert_eq!(s.len(), 3);
        assert_eq!(s[0].name, "Motor1_Run");
        assert_eq!(s[0].comment, "Motor 1 draait, ok");
        match s[0].target() {
            Target::Operand(a) => {
                assert_eq!((a.start, a.bit, a.data_type), (10, 0, DataType::Bool))
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(
            s[1].target(),
            Target::Block {
                kind: "DB".into(),
                number: 10
            }
        );
        assert!(
            matches!(s[2].target(), Target::Operand(a) if a.start == 256 && a.data_type == DataType::Int)
        );
    }

    #[test]
    fn asc_and_german_mnemonics() {
        let line = format!(
            "126,{:<24}{:<12}{:<10}{:<80}",
            "Pomp_Aan", "A      4.1", "BOOL", "pomp aan"
        );
        let s = parse(&line);
        assert_eq!(s[0].name, "Pomp_Aan");
        assert!(matches!(s[0].target(), Target::Operand(a) if a.start == 4 && a.bit == 1));
    }
}
