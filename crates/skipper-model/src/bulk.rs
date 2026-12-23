//! Creating many instances at once.
//!
//! * **CSV** (from Excel or a script): a header row, then one instance per row.
//!   Fixed columns `name`, `template`, and optional `parent`, `device`,
//!   `description`; every other column is a template parameter.
//!
//!   ```text
//!   name;template;parent;device;db;base
//!   P101;Pomp;Tank1;PLC1;10;0
//!   P102;Pomp;Tank1;PLC1;10;10
//!   ```
//!
//! * **JSON**: an array of instances, as produced by any script.
//! * **Series**: `P{n}` for n in 101..=120 with parameters computed from `n`,
//!   e.g. `base = {n-101}*10` written as [`SeriesParam::Linear`].

use crate::object::Instance;
use std::collections::BTreeMap;
use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum BulkError {
    #[error("line {line}: {msg}")]
    Line { line: usize, msg: String },
    #[error("CSV needs a header with at least `name` and `template`")]
    Header,
    #[error("JSON: {0}")]
    Json(String),
}

const FIXED: [&str; 5] = ["name", "template", "parent", "device", "description"];

/// Parse instances from CSV (`;` or `,` separated, chosen from the header).
pub fn from_csv(text: &str) -> Result<Vec<Instance>, BulkError> {
    let mut lines = text
        .lines()
        .enumerate()
        .filter(|(_, l)| !l.trim().is_empty() && !l.trim_start().starts_with('#'));
    let (_, header) = lines.next().ok_or(BulkError::Header)?;
    let sep = if header.contains(';') { ';' } else { ',' };
    let cols: Vec<String> = header
        .split(sep)
        .map(|c| c.trim().to_ascii_lowercase())
        .collect();
    let idx = |n: &str| cols.iter().position(|c| c == n);
    let (Some(i_name), Some(i_tpl)) = (idx("name"), idx("template")) else {
        return Err(BulkError::Header);
    };
    let (i_parent, i_dev, i_desc) = (idx("parent"), idx("device"), idx("description"));
    // Keep the original spelling of parameter names from the header.
    let raw_cols: Vec<String> = header.split(sep).map(|c| c.trim().to_string()).collect();

    let mut out = Vec::new();
    for (n, line) in lines {
        let line_no = n + 1;
        let vals: Vec<&str> = line.split(sep).map(str::trim).collect();
        let get = |i: Option<usize>| {
            i.and_then(|i| vals.get(i))
                .filter(|v| !v.is_empty())
                .map(|v| v.to_string())
        };
        let name = get(Some(i_name)).ok_or_else(|| BulkError::Line {
            line: line_no,
            msg: "name is empty".into(),
        })?;
        let template = get(Some(i_tpl)).ok_or_else(|| BulkError::Line {
            line: line_no,
            msg: "template is empty".into(),
        })?;
        let mut inst = Instance::new(name, template);
        inst.parent = get(i_parent);
        inst.device = get(i_dev);
        inst.description = get(i_desc).unwrap_or_default();
        for (i, c) in cols.iter().enumerate() {
            if FIXED.contains(&c.as_str()) {
                continue;
            }
            if let Some(v) = vals.get(i).filter(|v| !v.is_empty()) {
                inst.parameters.insert(raw_cols[i].clone(), v.to_string());
            }
        }
        out.push(inst);
    }
    Ok(out)
}

/// Write instances as CSV (round-trips with [`from_csv`]); handy to edit in Excel.
pub fn to_csv(instances: &[Instance]) -> String {
    let mut params: Vec<String> = instances
        .iter()
        .flat_map(|i| i.parameters.keys().cloned())
        .collect();
    params.sort();
    params.dedup();
    let mut s = String::from("name;template;parent;device;description");
    for p in &params {
        s.push(';');
        s.push_str(p);
    }
    s.push('\n');
    for i in instances {
        let row = [
            i.name.as_str(),
            i.template.as_str(),
            i.parent.as_deref().unwrap_or(""),
            i.device.as_deref().unwrap_or(""),
            i.description.as_str(),
        ];
        s.push_str(&row.join(";"));
        for p in &params {
            s.push(';');
            s.push_str(i.parameters.get(p).map(String::as_str).unwrap_or(""));
        }
        s.push('\n');
    }
    s
}

pub fn from_json(text: &str) -> Result<Vec<Instance>, BulkError> {
    serde_json::from_str(text).map_err(|e| BulkError::Json(e.to_string()))
}

/// How a parameter is computed in a series.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SeriesParam {
    Fixed(String),
    /// `start + (n - first) * step`
    Linear {
        start: i64,
        step: i64,
    },
}

/// Generate instances `name_pattern` with `{n}` (or `{n:03}` for zero padding) for every n in `range`.
pub fn series(
    name_pattern: &str,
    template: &str,
    range: std::ops::RangeInclusive<i64>,
    parent: Option<&str>,
    device: Option<&str>,
    params: &BTreeMap<String, SeriesParam>,
) -> Vec<Instance> {
    let first = *range.start();
    range
        .map(|n| {
            let name = render_n(name_pattern, n);
            let mut inst = Instance::new(name, template);
            inst.parent = parent.map(str::to_string);
            inst.device = device.map(str::to_string);
            for (k, p) in params {
                let v = match p {
                    SeriesParam::Fixed(v) => v.clone(),
                    SeriesParam::Linear { start, step } => (start + (n - first) * step).to_string(),
                };
                inst.parameters.insert(k.clone(), v);
            }
            inst
        })
        .collect()
}

fn render_n(pattern: &str, n: i64) -> String {
    if let Some(i) = pattern.find("{n") {
        if let Some(j) = pattern[i..].find('}') {
            let spec = &pattern[i + 2..i + j];
            let num = match spec
                .strip_prefix(":0")
                .and_then(|w| w.parse::<usize>().ok())
            {
                Some(width) => format!("{n:0width$}"),
                None => n.to_string(),
            };
            return format!("{}{}{}", &pattern[..i], num, &pattern[i + j + 1..]);
        }
    }
    format!("{pattern}{n}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_roundtrip() {
        let text = "name;template;parent;device;db;base\n# pompen\nP101;Pomp;Tank1;PLC1;10;0\nP102;Pomp;Tank1;PLC1;10;10\n";
        let list = from_csv(text).unwrap_or_default();
        assert_eq!(list.len(), 2);
        assert_eq!(
            list[1].parameters.get("base").map(String::as_str),
            Some("10")
        );
        assert_eq!(list[0].parent.as_deref(), Some("Tank1"));
        let again = from_csv(&to_csv(&list)).unwrap_or_default();
        assert_eq!(again, list);
    }

    #[test]
    fn csv_errors() {
        assert_eq!(from_csv("foo;bar\n1;2"), Err(BulkError::Header));
        assert!(matches!(
            from_csv("name,template\n,Pomp"),
            Err(BulkError::Line { line: 2, .. })
        ));
    }

    #[test]
    fn series_generation() {
        let params: BTreeMap<String, SeriesParam> = [
            ("db".to_string(), SeriesParam::Fixed("10".into())),
            (
                "base".to_string(),
                SeriesParam::Linear { start: 0, step: 20 },
            ),
        ]
        .into();
        let list = series(
            "P{n:03}",
            "Pomp",
            1..=50,
            Some("Tank1"),
            Some("PLC1"),
            &params,
        );
        assert_eq!(list.len(), 50);
        assert_eq!(list[0].name, "P001");
        assert_eq!(list[49].name, "P050");
        assert_eq!(
            list[49].parameters.get("base").map(String::as_str),
            Some("980")
        );
    }

    #[test]
    fn json_import() {
        let list = from_json(r#"[{"name":"V1","template":"Klep","parameters":{"db":"5"}}]"#)
            .unwrap_or_default();
        assert_eq!(list[0].parameters.get("db").map(String::as_str), Some("5"));
    }
}
