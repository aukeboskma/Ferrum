//! Values that go along with a request to other software, and requests that run on command:
//! a stored procedure or statement that is started by a button, a script, a change, a
//! condition or the clock.
//!
//! In the text of a request `{...}` is a value. It goes to the database beside the text, so
//! whatever is in it cannot change the text itself.
//!
//! | Written as          | Value                                                  |
//! |---------------------|--------------------------------------------------------|
//! | `{TA100100.Level}`  | That tag                                               |
//! | `{me.Level}`        | Attribute of the object for which the request is asked |
//! | `{me}`              | Name of that object                                    |
//! | `{batch}`           | Given by the button, script or start                   |
//! | `{me.Level?}`       | The same, but it may be missing: then it is NULL       |

use crate::operate::{valid_function, Confirm};
use serde::{Deserialize, Serialize};
use skipper_analytics::Formula;
use std::collections::BTreeMap;
use std::fmt;

/// Function ([`crate::operate`]) of a procedure without its own.
pub const FUNCTION: &str = "procedure.run";
/// The object for which a request is asked.
pub const ME: &str = "me";
/// Words that `run()` in a script needs itself.
const TAKEN: [&str; 3] = [ME, "object", "wait"];
const LONGEST_S: u32 = 86_400;

/// What a value in a text is.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Name {
    Object,
    /// Attribute of the object.
    Own(String),
    Tag(String),
    /// By who starts the request.
    Given(String),
}

impl Name {
    /// `None`: this is no name.
    pub fn parse(s: &str) -> Option<Name> {
        let ok = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '.');
        if !s.starts_with(|c: char| c.is_alphabetic() || c == '_') || !s.chars().all(ok) {
            return None;
        }
        Some(match s.split_once('.') {
            _ if s == ME => Name::Object,
            Some((ME, "")) => return None,
            Some((ME, own)) => Name::Own(own.into()),
            Some(_) => Name::Tag(s.into()),
            None => Name::Given(s.into()),
        })
    }

    /// The tag it comes from, if any.
    pub fn tag(&self, object: Option<&str>) -> Option<String> {
        match self {
            Name::Tag(t) => Some(t.clone()),
            Name::Own(a) => Some(format!("{}.{a}", object?)),
            _ => None,
        }
    }

    pub fn needs_object(&self) -> bool {
        matches!(self, Name::Object | Name::Own(_))
    }
}

impl fmt::Display for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Name::Object => f.write_str(ME),
            Name::Own(a) => write!(f, "{ME}.{a}"),
            Name::Tag(s) | Name::Given(s) => f.write_str(s),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Param {
    pub name: Name,
    /// NULL when there is no value; otherwise that is an error.
    pub optional: bool,
}

/// A text cut at its values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Piece {
    Text(String),
    Value(Param),
}

/// The value at the start of `rest`, and how long it is with its braces.
fn param(rest: &str) -> Option<(Param, usize)> {
    let end = rest.find('}')?;
    let inside = rest.get(1..end)?.trim();
    let name = inside.trim_end_matches('?');
    let p = Param {
        name: Name::parse(name)?,
        optional: name.len() < inside.len(),
    };
    Some((p, end + 1))
}

/// Cut a text at its values. In SQL those in comments do not count, and between quotes they
/// are a mistake: there the database would see the name and not the value.
pub fn pieces(text: &str, sql: bool) -> Result<Vec<Piece>, String> {
    let mut out = Vec::new();
    let mut plain = String::new();
    let mut at = 0;
    while let Some(c) = text[at..].chars().next() {
        let rest = &text[at..];
        // How much to take over as it is.
        let mut take = c.len_utf8();
        if c == '{' {
            if let Some((p, n)) = param(rest) {
                if !plain.is_empty() {
                    out.push(Piece::Text(std::mem::take(&mut plain)));
                }
                out.push(Piece::Value(p));
                at += n;
                continue;
            }
        } else if sql && matches!(c, '\'' | '"') {
            let end = rest[1..].find(c).map_or(rest.len(), |i| i + 2);
            take = end;
            let found = rest[..end]
                .match_indices('{')
                .find_map(|(i, _)| param(&rest[i..end]));
            if let Some((p, _)) = found {
                return Err(format!(
                    "write {{{}}} without quotes around it: it goes to the database as a value",
                    p.name
                ));
            }
        } else if sql && c == '[' {
            // A name of SQL Server, or an index in PostgreSQL that may have a value in it.
            let end = rest.find(']').map_or(rest.len(), |i| i + 1);
            if !rest[..end].contains('{') {
                take = end;
            }
        } else if sql && rest.starts_with("--") {
            take = rest.find('\n').unwrap_or(rest.len());
        } else if sql && rest.starts_with("/*") {
            take = rest.find("*/").map_or(rest.len(), |i| i + 2);
        }
        plain.push_str(&rest[..take]);
        at += take;
    }
    if !plain.is_empty() {
        out.push(Piece::Text(plain));
    }
    Ok(out)
}

/// The values of a text, each once.
pub fn params(pieces: &[Piece]) -> Vec<&Param> {
    let mut out: Vec<&Param> = Vec::new();
    for p in pieces {
        if let Piece::Value(p) = p {
            match out.iter_mut().find(|o| o.name == p.name) {
                // Required in one place is required.
                Some(o) if !p.optional => *o = p,
                Some(_) => {}
                None => out.push(p),
            }
        }
    }
    out
}

/// A value that an engineer types for [`Name::Given`]: `{me.Batch}` is a tag, `12.5` a
/// number, `true` a yes or no, `'0012'` and everything else a text.
#[derive(Debug, Clone, PartialEq)]
pub enum Typed {
    Value(serde_json::Value),
    From(Param),
}

impl Typed {
    pub fn parse(text: &str) -> Typed {
        let t = text.trim();
        if t.starts_with('{') {
            if let Some((p, n)) = param(t) {
                if n == t.len() {
                    return Typed::From(p);
                }
            }
        }
        if t.len() > 1 && t.starts_with('\'') && t.ends_with('\'') {
            return Typed::Value(t[1..t.len() - 1].replace("''", "'").into());
        }
        // Only a number that stays the same: 0012 is a code.
        let number = t.parse::<serde_json::Number>().ok();
        Typed::Value(match (t, number) {
            ("true", _) => true.into(),
            ("false", _) => false.into(),
            (_, Some(n)) => n.into(),
            _ => t.into(),
        })
    }
}

/// What starts a procedure by itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "on", rename_all = "snake_case")]
pub enum When {
    /// Another good value of a tag: `TA100100.State` or `me.State`.
    Change {
        tag: String,
    },
    /// A formula becomes true: `me.State == 5 and {TA100100.Level} > 80`.
    True {
        condition: String,
    },
    Interval {
        every_s: u32,
    },
    /// Every day at this time, `06:00` or `06:00:30`.
    Daily {
        at: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Start {
    #[serde(flatten)]
    pub when: When,
    /// For which object, or for every object of which template (`me`). Empty: for none.
    #[serde(default, rename = "for", skip_serializing_if = "String::is_empty")]
    pub object: String,
    /// Wait this long before the values are read: other tags may change just after this one.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub wait_ms: u32,
    /// Values for the names that have to be given, see [`Typed`].
    #[serde(default, rename = "with", skip_serializing_if = "BTreeMap::is_empty")]
    pub values: BTreeMap<String, String>,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// The time of day in [`When::Daily`], in seconds since midnight.
pub fn time_of_day(s: &str) -> Option<u32> {
    let parts: Vec<u32> = s
        .trim()
        .split(':')
        .map(|p| p.parse().ok().filter(|_| p.len() == 2))
        .collect::<Option<_>>()?;
    match parts[..] {
        [h, m] if h < 24 && m < 60 => Some(h * 3600 + m * 60),
        [h, m, s] if h < 24 && m < 60 && s < 60 => Some(h * 3600 + m * 60 + s),
        _ => None,
    }
}

/// A condition for one object, with full tag names.
pub fn condition(text: &str, object: Option<&str>) -> Result<Formula, String> {
    let read = |t: &str| Formula::parse(t).map_err(|e| format!("condition: {e}"));
    let f = read(text)?;
    if f.back().iter().any(|b| *b > 0) {
        let e = "condition: it looks at the values of now; make a calculated attribute for a function over time";
        return Err(e.into());
    }
    let own = |n: &str| n.strip_prefix(ME)?.strip_prefix('.').map(str::to_string);
    for n in f.tags() {
        if own(n).is_some() && object.is_none() {
            return Err(format!("condition: `{n}` needs an object"));
        }
        if !n.contains('.') {
            return Err(format!("condition: write `{ME}.{n}` or the whole tag"));
        }
    }
    read(&f.renamed(|n| Some(format!("{}.{}", object?, own(n)?))))
}

/// A request that runs on command and not with the scan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    /// An engineer allows it to change data. Otherwise everything it changes is undone.
    #[serde(default)]
    pub writes: bool,
    /// The right that an operator needs, see [`crate::operate`].
    #[serde(default = "default_function")]
    pub function: String,
    #[serde(default)]
    pub confirm: Confirm,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub start: Vec<Start>,
}

fn default_function() -> String {
    FUNCTION.into()
}

impl Default for Run {
    fn default() -> Self {
        Run {
            writes: false,
            function: default_function(),
            confirm: Confirm::None,
            start: Vec::new(),
        }
    }
}

/// What an engineer has to correct in the text of a request and in how it starts.
pub fn check(text: &str, sql: bool, run: Option<&Run>) -> Result<(), String> {
    let pieces = pieces(text, sql)?;
    let params = params(&pieces);
    let given: Vec<&str> = params
        .iter()
        .filter_map(|p| match &p.name {
            Name::Given(n) => Some(n.as_str()),
            _ => None,
        })
        .collect();
    if let Some(n) = given.iter().find(|n| TAKEN.contains(n)) {
        return Err(format!("choose another name than `{n}`"));
    }
    let Some(run) = run else {
        return match given.first() {
            Some(n) => Err(format!(
                "nobody gives `{n}`: write a tag, such as {{{ME}.{n}}}, or let the request run on command"
            )),
            None => Ok(()),
        };
    };
    if !valid_function(&run.function) {
        return Err(format!("`{}` is not a name of a function", run.function));
    }
    for (i, s) in run.start.iter().enumerate() {
        check_start(s, &params, &given).map_err(|e| format!("start {}: {e}", i + 1))?;
    }
    Ok(())
}

fn check_start(s: &Start, params: &[&Param], given: &[&str]) -> Result<(), String> {
    let object = Some(s.object.trim()).filter(|o| !o.is_empty());
    let needs = |n: &Name| match object {
        None if n.needs_object() => Err(format!("`{n}` needs an object or a template")),
        _ => Ok(()),
    };
    match &s.when {
        When::Change { tag } => match Name::parse(tag.trim()) {
            Some(n @ (Name::Tag(_) | Name::Own(_))) => needs(&n)?,
            _ => return Err(format!("`{tag}` is not a tag")),
        },
        When::True { condition: c } => drop(condition(c, object)?),
        When::Interval { every_s } => {
            if !(1..=LONGEST_S).contains(every_s) {
                return Err(format!("choose 1 to {LONGEST_S} seconds"));
            }
        }
        When::Daily { at } => {
            time_of_day(at).ok_or_else(|| format!("`{at}` is not a time such as 06:00"))?;
        }
    }
    for p in params {
        needs(&p.name)?;
    }
    for n in given {
        let optional = params
            .iter()
            .any(|p| p.optional && p.name == Name::Given((*n).into()));
        match s.values.get(*n).map(|v| Typed::parse(v)) {
            None if optional => {}
            None => return Err(format!("`{n}` has no value")),
            Some(Typed::Value(serde_json::Value::String(t))) if t.is_empty() && !optional => {
                return Err(format!("`{n}` has no value (write '' for an empty text)"))
            }
            Some(Typed::Value(_)) => {}
            Some(Typed::From(p)) if matches!(p.name, Name::Given(_)) => {
                return Err(format!("`{n}`: `{}` is not a tag", p.name))
            }
            Some(Typed::From(p)) => needs(&p.name)?,
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn shown(text: &str) -> String {
        match pieces(text, true) {
            Ok(p) => p
                .iter()
                .map(|p| match p {
                    Piece::Text(t) => t.clone(),
                    Piece::Value(p) => format!("<{}{}>", p.name, if p.optional { "?" } else { "" }),
                })
                .collect(),
            Err(e) => format!("error: {e}"),
        }
    }

    #[test]
    fn values_in_a_text() {
        for (text, want) in [
            (
                "EXEC dbo.Report @batch = {PL100100.BatchId}, @line = {me}, @n = { me.Count? }, @x={x}",
                "EXEC dbo.Report @batch = <PL100100.BatchId>, @line = <me>, @n = <me.Count?>, @x=<x>",
            ),
            // Braces that are something else.
            (r#"SELECT '{"a": 1}', '{1,2}', {d '2026-01-01'}, {fn now()}, '{}'"#, r#"SELECT '{"a": 1}', '{1,2}', {d '2026-01-01'}, {fn now()}, '{}'"#),
            ("SELECT 1 -- {a.b}\n, {a.b} /* {c.d} */", "SELECT 1 -- {a.b}\n, <a.b> /* {c.d} */"),
            ("SELECT [it's], v[{a.i}] FROM t WHERE n = 'it''s' AND x = {a.b}", "SELECT [it's], v[<a.i>] FROM t WHERE n = 'it''s' AND x = <a.b>"),
            ("SELECT '{a.b", "SELECT '{a.b"),
            ("{", "{"),
        ] {
            assert_eq!(shown(text), want);
        }
        assert!(shown("SELECT 'line {me.Line}'").contains("without quotes"));
        // In a path everything counts.
        let p = pieces("/orders/'{me}'", false).unwrap_or_default();
        assert_eq!(params(&p).len(), 1);
        let p = pieces("{a?} {b} {a}", true).unwrap_or_default();
        let names: Vec<(String, bool)> = params(&p)
            .iter()
            .map(|p| (p.name.to_string(), p.optional))
            .collect();
        assert_eq!(names, [("a".into(), false), ("b".into(), false)]);
    }

    #[test]
    fn typed_values() {
        for (text, want) in [
            ("12.5", json!(12.5)),
            ("-3", json!(-3)),
            ("0012", json!("0012")),
            ("'12'", json!("12")),
            ("''", json!("")),
            ("'it''s'", json!("it's")),
            ("true", json!(true)),
            ("Ready for use", json!("Ready for use")),
        ] {
            assert_eq!(Typed::parse(text), Typed::Value(want), "{text}");
        }
        let Typed::From(p) = Typed::parse(" {me.Batch?} ") else {
            panic!("a tag")
        };
        assert_eq!((p.name, p.optional), (Name::Own("Batch".into()), true));
    }

    fn run(start: serde_json::Value) -> Run {
        serde_json::from_value(json!({ "writes": true, "start": [start] }))
            .unwrap_or_else(|e| panic!("{e}"))
    }

    #[test]
    fn starts() {
        let text = "EXEC dbo.Report {me.BatchId}, {state}";
        let ok = |s| check(text, true, Some(&run(s)));
        for s in [
            json!({ "on": "change", "tag": "me.State", "for": "Line", "with": { "state": "done" } }),
            json!({ "on": "true", "condition": "me.State == 5 and {PL1.A} > 2", "for": "Line", "with": { "state": "{me.State}" } }),
            json!({ "on": "interval", "every_s": 60, "for": "PL1", "with": { "state": "5" } }),
            json!({ "on": "daily", "at": "06:00", "for": "PL1", "with": { "state": "'  '" }, "wait_ms": 500 }),
        ] {
            assert_eq!(ok(s.clone()), Ok(()), "{s}");
            let back = serde_json::to_value(&run(s.clone()).start[0]);
            assert_eq!(back.ok(), Some(s));
        }
        for s in [
            json!({ "on": "change", "tag": "me.State", "with": { "state": "done" } }),
            json!({ "on": "change", "tag": "State", "for": "Line", "with": { "state": "done" } }),
            json!({ "on": "change", "tag": "PL1.State", "for": "Line" }),
            json!({ "on": "change", "tag": "PL1.State", "for": "Line", "with": { "state": "{x}" } }),
            json!({ "on": "true", "condition": "avg(me.State, 1h) > 2", "for": "Line", "with": { "state": "1" } }),
            json!({ "on": "true", "condition": "State > 2", "for": "Line", "with": { "state": "1" } }),
            json!({ "on": "interval", "every_s": 0, "for": "Line", "with": { "state": "1" } }),
            json!({ "on": "daily", "at": "24:00", "for": "Line", "with": { "state": "1" } }),
        ] {
            assert!(ok(s.clone()).is_err(), "{s}");
        }
        // With the scan nobody can give a value.
        assert!(check(text, true, None).is_err());
        assert_eq!(check("SELECT {me.BatchId}, {A.b}", true, None), Ok(()));
        assert!(check("SELECT {wait}", true, Some(&Run::default())).is_err());
        let f =
            condition("me.State == 5 and {PL1.A-b} > 2", Some("PL2")).map(|f| f.tags().to_vec());
        assert_eq!(f, Ok(vec!["PL2.State".to_string(), "PL1.A-b".into()]));
    }
}
