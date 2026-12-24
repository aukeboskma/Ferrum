//! The formula language: that of the process displays (`web/hmi-expr.js`) without texts, plus
//! functions over time.
//!
//! * Names are tags. One with other characters than letters, digits, `_` and `.` goes between
//!   braces: `{TA100100.PL100100-Out}`.
//! * `+ - * / %`, `== != < <= > >=` (also `=` and `<>`), `and or not` (also `&& || !` and
//!   `en of niet`), `true false`.
//! * `min max avg abs round(x, decimals) floor ceil clamp(x, lo, hi) if(cond, a, b) bit(x, n)`
//! * Over time, with a tag and a period (`30s`, `10m`, `8h`, `7d`, or `hour`, `day`, `week`,
//!   `month` for "since it began"): [`Over`].
//!
//! A tag without a value makes the result unknown, unless the outcome does not depend on it
//! (`false and x`). True is 1 and false is 0.

use crate::series::Series;
use crate::time::{Period, Span, DAY, HOUR, MAX_SPAN, SECOND};
use chrono_tz::Tz;
use std::ops::Range;

/// Longer formulas are refused.
const MAX_LEN: usize = 2000;
/// Deepest nesting.
const MAX_DEPTH: usize = 50;
/// Below this part of a period with a value there is no result over it...
const LEAST_KNOWN: f64 = 0.5;
/// ...and below this one the result is uncertain.
const WELL_KNOWN: f64 = 0.9;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{msg} (position {at})")]
pub struct FormulaError {
    pub msg: String,
    /// Character of the formula, counted from 1.
    pub at: usize,
}

/// A function over a period of one tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Over {
    /// Time-weighted average.
    Avg,
    Min,
    Max,
    /// Sum of a flow or power given per hour: m³/h gives m³, kW gives kWh.
    Total,
    /// Hours that the tag was not zero.
    Hours,
    /// How often the tag went from zero to something else.
    Count,
    /// How much a counter went up, also when it started again in between.
    Increase,
    /// The value at the beginning of the period.
    Ago,
}

impl Over {
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "avg" => Self::Avg,
            "min" => Self::Min,
            "max" => Self::Max,
            "total" => Self::Total,
            "hours" => Self::Hours,
            "count" => Self::Count,
            "increase" => Self::Increase,
            "ago" => Self::Ago,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fun {
    Min,
    Max,
    Avg,
    Abs,
    Round,
    Floor,
    Ceil,
    Clamp,
    If,
    Bit,
}

impl Fun {
    /// With the number of arguments it takes.
    fn parse(s: &str) -> Option<(Self, Range<usize>)> {
        Some(match s {
            "min" => (Self::Min, 1..100),
            "max" => (Self::Max, 1..100),
            "avg" => (Self::Avg, 1..100),
            "abs" => (Self::Abs, 1..2),
            "round" => (Self::Round, 1..3),
            "floor" => (Self::Floor, 1..2),
            "ceil" => (Self::Ceil, 1..2),
            "clamp" => (Self::Clamp, 3..4),
            "if" => (Self::If, 3..4),
            "bit" => (Self::Bit, 2..3),
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Or,
    And,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Add,
    Sub,
    Mul,
    Div,
    Rem,
}

#[derive(Debug, Clone, PartialEq)]
enum Expr {
    Num(f64),
    Tag(usize),
    Over(Over, usize, Span),
    Neg(Box<Expr>),
    Not(Box<Expr>),
    Bin(Op, Box<Expr>, Box<Expr>),
    Call(Fun, Vec<Expr>),
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Span(i64),
    Name(String),
    /// Between braces: never a function or a period.
    Quoted(String),
    Op(&'static str),
}

struct Token {
    tok: Tok,
    /// Bytes in the source.
    range: Range<usize>,
}

/// The result at one moment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Outcome {
    pub value: Option<f64>,
    /// Part of a period had no value.
    pub uncertain: bool,
}

/// A formula that was understood.
#[derive(Debug, Clone, PartialEq)]
pub struct Formula {
    root: Expr,
    source: String,
    tags: Vec<String>,
    /// Longest period per tag.
    back: Vec<i64>,
    /// Where the names are in the source, with the braces.
    names: Vec<(Range<usize>, usize)>,
}

impl Formula {
    pub fn parse(source: &str) -> Result<Self, FormulaError> {
        if source.len() > MAX_LEN {
            return Err(FormulaError {
                msg: format!("a formula has at most {MAX_LEN} characters"),
                at: MAX_LEN,
            });
        }
        let mut p = Parser {
            tokens: lex(source)?,
            pos: 0,
            depth: 0,
            source,
            tags: Vec::new(),
            back: Vec::new(),
            names: Vec::new(),
        };
        if p.tokens.is_empty() {
            return Err(p.error("the formula is empty"));
        }
        let root = p.binary(0)?;
        if p.pos < p.tokens.len() {
            return Err(p.unexpected());
        }
        if p.tags.is_empty() {
            p.pos = 0;
            return Err(p.error("the formula has no tag"));
        }
        Ok(Formula {
            root,
            source: source.to_string(),
            tags: p.tags,
            back: p.back,
            names: p.names,
        })
    }

    /// The tags it needs, each once. [`Self::eval`] takes their series in this order.
    pub fn tags(&self) -> &[String] {
        &self.tags
    }

    /// How long before a moment the values of each tag count, in microseconds.
    pub fn back(&self) -> &[i64] {
        &self.back
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    /// The same formula with other tag names, `None` to leave one as it is.
    pub fn renamed(&self, name: impl Fn(&str) -> Option<String>) -> String {
        let mut out = String::with_capacity(self.source.len());
        let mut from = 0;
        for (range, tag) in &self.names {
            if let Some(n) = name(&self.tags[*tag]) {
                out.push_str(&self.source[from..range.start]);
                out.push_str(&quote(&n));
                from = range.end;
            }
        }
        out.push_str(&self.source[from..]);
        out
    }

    /// The result at `t` (microseconds since 1970).
    pub fn eval(&self, t: i64, tz: Tz, series: &[&Series]) -> Outcome {
        let mut e = Eval {
            t,
            tz,
            series,
            uncertain: false,
        };
        let value = e.expr(&self.root).filter(|v| v.is_finite());
        Outcome {
            value,
            uncertain: e.uncertain && value.is_some(),
        }
    }
}

/// A tag name as it is written in a formula.
pub fn quote(name: &str) -> String {
    let plain = name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
        && keyword(name).is_none();
    if plain {
        name.to_string()
    } else {
        format!("{{{name}}}")
    }
}

fn keyword(w: &str) -> Option<Tok> {
    Some(match w.to_ascii_lowercase().as_str() {
        "and" | "en" => Tok::Op("and"),
        "or" | "of" => Tok::Op("or"),
        "not" | "niet" => Tok::Op("not"),
        "true" | "waar" => Tok::Num(1.0),
        "false" | "onwaar" => Tok::Num(0.0),
        _ => return None,
    })
}

fn lex(src: &str) -> Result<Vec<Token>, FormulaError> {
    let fail = |i: usize, msg: String| FormulaError {
        msg,
        at: src[..i].chars().count() + 1,
    };
    let b = src.as_bytes();
    let mut out: Vec<Token> = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let start = i;
        let c = b[i];
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let two = match b.get(i..i + 2) {
            Some(b"==") => Some("=="),
            Some(b"!=" | b"<>") => Some("!="),
            Some(b"<=") => Some("<="),
            Some(b">=") => Some(">="),
            Some(b"&&") => Some("and"),
            Some(b"||") => Some("or"),
            _ => None,
        };
        let one = match c {
            b'+' => Some("+"),
            b'-' => Some("-"),
            b'*' => Some("*"),
            b'/' => Some("/"),
            b'%' => Some("%"),
            b'<' => Some("<"),
            b'>' => Some(">"),
            b'(' => Some("("),
            b')' => Some(")"),
            b',' => Some(","),
            b'=' => Some("=="),
            b'!' => Some("not"),
            _ => None,
        };
        let digit = |i: usize| b.get(i).is_some_and(u8::is_ascii_digit);
        let tok = if let Some(op) = two {
            i += 2;
            Tok::Op(op)
        } else if let Some(op) = one {
            i += 1;
            Tok::Op(op)
        } else if digit(i) || (c == b'.' && digit(i + 1)) {
            while digit(i) {
                i += 1;
            }
            if b.get(i) == Some(&b'.') && digit(i + 1) {
                i += 1;
                while digit(i) {
                    i += 1;
                }
            }
            if matches!(b.get(i), Some(b'e' | b'E')) {
                let sign = usize::from(matches!(b.get(i + 1), Some(b'+' | b'-')));
                if digit(i + 1 + sign) {
                    i += 1 + sign;
                    while digit(i) {
                        i += 1;
                    }
                }
            }
            let n: f64 = src[start..i]
                .parse()
                .map_err(|_| fail(start, "this is not a number".into()))?;
            let word = |b: Option<&u8>| b.is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_');
            if word(b.get(i)) {
                let unit = match b[i].to_ascii_lowercase() {
                    b's' => SECOND,
                    b'm' => 60 * SECOND,
                    b'h' | b'u' => HOUR,
                    b'd' => DAY,
                    _ => 0,
                };
                if unit == 0 || word(b.get(i + 1)) {
                    return Err(fail(
                        i,
                        "a period is a number with s, m, h or d, for example 10m".into(),
                    ));
                }
                i += 1;
                let us = n * unit as f64;
                if !(SECOND as f64..=MAX_SPAN as f64).contains(&us) {
                    return Err(fail(start, "a period is 1s to 31d".into()));
                }
                Tok::Span(us as i64)
            } else {
                Tok::Num(n)
            }
        } else if c == b'{' {
            let end = src[i..]
                .find('}')
                .ok_or_else(|| fail(start, "`}` is missing".into()))?;
            i += end + 1;
            let name = src[start + 1..i - 1].trim();
            if name.is_empty() {
                return Err(fail(start, "a tag name is missing".into()));
            }
            Tok::Quoted(name.to_string())
        } else if c.is_ascii_alphabetic() || c == b'_' {
            while b
                .get(i)
                .is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.'))
            {
                i += 1;
            }
            let w = &src[start..i];
            keyword(w).unwrap_or_else(|| Tok::Name(w.to_string()))
        } else {
            let c = src[i..].chars().next().unwrap_or_default();
            let msg = match c {
                '\'' | '"' => "texts cannot be used in a calculation".to_string(),
                c => format!("unexpected `{c}`"),
            };
            return Err(fail(i, msg));
        };
        out.push(Token {
            tok,
            range: start..i,
        });
    }
    Ok(out)
}

/// Loosest first.
const LEVELS: &[&[(&str, Op)]] = &[
    &[("or", Op::Or)],
    &[("and", Op::And)],
    &[
        ("==", Op::Eq),
        ("!=", Op::Ne),
        ("<", Op::Lt),
        ("<=", Op::Le),
        (">", Op::Gt),
        (">=", Op::Ge),
    ],
    &[("+", Op::Add), ("-", Op::Sub)],
    &[("*", Op::Mul), ("/", Op::Div), ("%", Op::Rem)],
];

struct Parser<'a> {
    tokens: Vec<Token>,
    pos: usize,
    depth: usize,
    source: &'a str,
    tags: Vec<String>,
    back: Vec<i64>,
    names: Vec<(Range<usize>, usize)>,
}

impl Parser<'_> {
    fn error(&self, msg: impl Into<String>) -> FormulaError {
        let byte = self
            .tokens
            .get(self.pos)
            .map_or(self.source.len(), |t| t.range.start);
        FormulaError {
            msg: msg.into(),
            at: self.source[..byte].chars().count() + 1,
        }
    }

    fn unexpected(&self) -> FormulaError {
        match self.tokens.get(self.pos) {
            Some(t) => self.error(format!("unexpected `{}`", &self.source[t.range.clone()])),
            None => self.error("the formula is not finished"),
        }
    }

    fn peek(&self, op: &str) -> bool {
        matches!(self.tokens.get(self.pos), Some(Token { tok: Tok::Op(o), .. }) if *o == op)
    }

    fn take(&mut self, op: &str) -> bool {
        let yes = self.peek(op);
        self.pos += usize::from(yes);
        yes
    }

    fn expect(&mut self, op: &str) -> Result<(), FormulaError> {
        if self.take(op) {
            Ok(())
        } else if self.pos >= self.tokens.len() {
            Err(self.error(format!("`{op}` is missing")))
        } else {
            Err(self.unexpected())
        }
    }

    fn binary(&mut self, level: usize) -> Result<Expr, FormulaError> {
        let Some(ops) = LEVELS.get(level) else {
            return self.unary();
        };
        let mut left = self.binary(level + 1)?;
        while let Some((_, op)) = ops.iter().find(|(s, _)| self.peek(s)) {
            self.pos += 1;
            let right = self.binary(level + 1)?;
            left = Expr::Bin(*op, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn unary(&mut self) -> Result<Expr, FormulaError> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(self.error("the formula is nested too deeply"));
        }
        let e = if self.take("not") {
            Expr::Not(Box::new(self.unary()?))
        } else if self.take("-") {
            Expr::Neg(Box::new(self.unary()?))
        } else {
            self.primary()?
        };
        self.depth -= 1;
        Ok(e)
    }

    fn primary(&mut self) -> Result<Expr, FormulaError> {
        let Some(t) = self.tokens.get(self.pos) else {
            return Err(self.unexpected());
        };
        let range = t.range.clone();
        match t.tok.clone() {
            Tok::Num(n) => {
                self.pos += 1;
                Ok(Expr::Num(n))
            }
            Tok::Op("(") => {
                self.pos += 1;
                let e = self.binary(0)?;
                self.expect(")")?;
                Ok(e)
            }
            Tok::Quoted(name) => {
                self.pos += 1;
                Ok(Expr::Tag(self.tag(name, range, 0)))
            }
            Tok::Name(name) => {
                self.pos += 1;
                if self.peek("(") {
                    self.call(&name.to_ascii_lowercase())
                } else {
                    Ok(Expr::Tag(self.tag(name, range, 0)))
                }
            }
            Tok::Span(_) => {
                Err(self.error("a period goes in a function over time, for example avg(tag, 10m)"))
            }
            Tok::Op(_) => Err(self.unexpected()),
        }
    }

    fn tag(&mut self, name: String, range: Range<usize>, back: i64) -> usize {
        let i = self
            .tags
            .iter()
            .position(|t| *t == name)
            .unwrap_or_else(|| {
                self.tags.push(name);
                self.back.push(0);
                self.tags.len() - 1
            });
        self.back[i] = self.back[i].max(back);
        self.names.push((range, i));
        i
    }

    /// After the name of the function.
    fn call(&mut self, name: &str) -> Result<Expr, FormulaError> {
        let at = self.pos - 1;
        self.pos += 1;
        let over = Over::parse(name);
        let fun = Fun::parse(name);
        if let Some(over) = over {
            if let Some((tag, range, span)) = self.period() {
                let tag = self.tag(tag, range, span.longest());
                return Ok(Expr::Over(over, tag, span));
            }
        }
        let Some((fun, count)) = fun else {
            if over.is_some() {
                return Err(self.error(format!(
                    "`{name}` needs a tag and a period, for example {name}(tag, 1h)"
                )));
            }
            self.pos = at;
            return Err(self.error(format!("unknown function `{name}`")));
        };
        let mut args = Vec::new();
        if !self.peek(")") {
            args.push(self.binary(0)?);
            while self.take(",") {
                args.push(self.binary(0)?);
            }
        }
        self.expect(")")?;
        if !count.contains(&args.len()) {
            self.pos = at;
            return Err(self.error(format!("`{name}` has the wrong number of values")));
        }
        Ok(Expr::Call(fun, args))
    }

    /// `tag, 1h)` or `tag, day)`; takes nothing when it is something else.
    fn period(&mut self) -> Option<(String, Range<usize>, Span)> {
        let [a, comma, b, close] = self.tokens.get(self.pos..self.pos + 4)? else {
            return None;
        };
        if comma.tok != Tok::Op(",") || close.tok != Tok::Op(")") {
            return None;
        }
        let (Tok::Name(tag) | Tok::Quoted(tag)) = &a.tok else {
            return None;
        };
        let span = match &b.tok {
            Tok::Span(d) => Span::Last(*d),
            Tok::Name(n) => Span::Current(Period::parse(n)?),
            _ => return None,
        };
        let found = (tag.clone(), a.range.clone(), span);
        self.pos += 4;
        Some(found)
    }
}

struct Eval<'a> {
    t: i64,
    tz: Tz,
    series: &'a [&'a Series],
    uncertain: bool,
}

impl Eval<'_> {
    fn expr(&mut self, e: &Expr) -> Option<f64> {
        let v = match e {
            Expr::Num(n) => *n,
            Expr::Tag(i) => self.series.get(*i)?.value(self.t)?,
            Expr::Over(f, i, span) => self.over(*f, *i, *span)?,
            Expr::Neg(a) => -self.expr(a)?,
            Expr::Not(a) => truth(self.expr(a)? == 0.0),
            Expr::Bin(op, a, b) => self.bin(*op, a, b)?,
            Expr::Call(f, args) => self.call(*f, args)?,
        };
        (!v.is_nan()).then_some(v)
    }

    fn bin(&mut self, op: Op, a: &Expr, b: &Expr) -> Option<f64> {
        let (a, b) = (self.expr(a), self.expr(b));
        match op {
            // One side can be enough.
            Op::And if a == Some(0.0) || b == Some(0.0) => return Some(0.0),
            Op::Or if a.is_some_and(|v| v != 0.0) || b.is_some_and(|v| v != 0.0) => {
                return Some(1.0)
            }
            _ => {}
        }
        let (a, b) = (a?, b?);
        Some(match op {
            Op::And => 1.0,
            Op::Or => 0.0,
            Op::Eq => truth(a == b),
            Op::Ne => truth(a != b),
            Op::Lt => truth(a < b),
            Op::Le => truth(a <= b),
            Op::Gt => truth(a > b),
            Op::Ge => truth(a >= b),
            Op::Add => a + b,
            Op::Sub => a - b,
            Op::Mul => a * b,
            Op::Div => a / b,
            Op::Rem => a % b,
        })
        // Divided by zero there is no answer.
        .filter(|v| v.is_finite())
    }

    fn call(&mut self, f: Fun, args: &[Expr]) -> Option<f64> {
        if f == Fun::If {
            let which = if self.expr(&args[0])? != 0.0 { 1 } else { 2 };
            return self.expr(&args[which]);
        }
        let mut v = Vec::with_capacity(args.len());
        for a in args {
            v.push(self.expr(a)?);
        }
        Some(match f {
            Fun::Min => v.iter().copied().fold(f64::INFINITY, f64::min),
            Fun::Max => v.iter().copied().fold(f64::NEG_INFINITY, f64::max),
            Fun::Avg => v.iter().sum::<f64>() / v.len() as f64,
            Fun::Abs => v[0].abs(),
            Fun::Round => {
                let f = 10f64.powi(v.get(1).map_or(0, |d| d.clamp(-15.0, 15.0) as i32));
                // As in the displays: a half goes up.
                (v[0] * f + 0.5).floor() / f
            }
            Fun::Floor => v[0].floor(),
            Fun::Ceil => v[0].ceil(),
            Fun::Clamp => v[0].max(v[1]).min(v[2]),
            Fun::Bit => {
                if !(0.0..64.0).contains(&v[1]) {
                    return None;
                }
                truth(((v[0] as i64) >> v[1] as u32) & 1 == 1)
            }
            Fun::If => return None,
        })
    }

    fn over(&mut self, f: Over, tag: usize, span: Span) -> Option<f64> {
        let s = self.series.get(tag)?;
        let (from, to) = (span.start(self.t, self.tz), self.t);
        if f == Over::Ago {
            return s.value(from);
        }
        // A period that has only just begun.
        if to <= from {
            let v = s.value(to)?;
            return Some(match f {
                Over::Avg | Over::Min | Over::Max => v,
                _ => 0.0,
            });
        }
        let sums = s.sums(from, to);
        let known = sums.known / ((to - from) as f64 / SECOND as f64);
        if known < LEAST_KNOWN {
            return None;
        }
        self.uncertain |= known < WELL_KNOWN;
        Some(match f {
            Over::Avg => sums.integral / sums.known,
            Over::Min => s.extremes(from, to)?.0,
            Over::Max => s.extremes(from, to)?.1,
            Over::Total => sums.integral / 3600.0,
            Over::Hours => sums.on / 3600.0,
            Over::Count => sums.starts,
            Over::Increase => sums.increase,
            Over::Ago => return None,
        })
    }
}

fn truth(b: bool) -> f64 {
    f64::from(u8::from(b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono_tz::Europe::Amsterdam;

    fn parse(s: &str) -> Formula {
        Formula::parse(s).unwrap_or_else(|e| panic!("{s}: {e}"))
    }

    /// The value of a formula with fixed values of its tags.
    fn value(s: &str, tags: &[(&str, Option<f64>)]) -> Option<f64> {
        let f = parse(s);
        let series: Vec<Series> = f
            .tags()
            .iter()
            .map(|n| {
                let v = tags.iter().find(|t| t.0 == n).and_then(|t| t.1);
                let mut s = Series::default();
                s.push(0, v);
                s
            })
            .collect();
        f.eval(HOUR, Amsterdam, &series.iter().collect::<Vec<_>>())
            .value
    }

    /// The same cases run against the formulas of the displays, see
    /// `scripts/tests/expr.test.cjs`.
    #[test]
    fn answers_as_the_displays_do() {
        let cases: serde_json::Value = serde_json::from_str(include_str!("../tests/formulas.json"))
            .unwrap_or_else(|e| panic!("{e}"));
        let tags: Vec<(&str, Option<f64>)> = cases["tags"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, v)| (k.as_str(), v.as_f64()))
            .collect();
        let list = cases["cases"].as_array().cloned().unwrap_or_default();
        assert!(list.len() > 20);
        for c in list {
            let formula = c[0].as_str().unwrap_or_default();
            let got = value(formula, &tags);
            match (got, c[1].as_f64()) {
                (Some(a), Some(b)) => assert!((a - b).abs() < 1e-9, "{formula}: {a}, not {b}"),
                (a, b) => assert_eq!(a, b, "{formula}"),
            }
        }
    }

    #[test]
    fn unknown_only_when_it_matters() {
        let t = [("A", None), ("B", Some(0.0)), ("C", Some(1.0))];
        assert_eq!(value("A and B", &t), Some(0.0));
        assert_eq!(value("A or C", &t), Some(1.0));
        assert_eq!(value("A and C", &t), None);
        assert_eq!(value("if(C, B, A)", &t), Some(0.0));
        assert_eq!(value("C / B", &t), None);
        assert_eq!(value("C / B > 5", &t), None);
    }

    #[test]
    fn functions_over_time() {
        // 0 for an hour, 6 for an hour, 12 from then on.
        let mut s = Series::default();
        for (h, v) in [(0, 0.0), (1, 6.0), (2, 12.0)] {
            s.push(h * HOUR, Some(v));
        }
        let at = |f: &str, h: i64| parse(f).eval(h * HOUR, Amsterdam, &[&s]);
        let v = |f: &str, h: i64| at(f, h).value;
        assert_eq!(v("avg(F, 2h)", 2), Some(3.0));
        assert_eq!(v("avg(F, 2h)", 3), Some(9.0));
        assert_eq!(v("total(F, 2h)", 3), Some(18.0));
        assert_eq!(v("hours(F, 3h)", 3), Some(2.0));
        assert_eq!(v("count(F, 3h)", 3), Some(1.0));
        assert_eq!(v("increase(F, 90m)", 3), Some(6.0));
        assert_eq!(v("max(F, 1h) - min(F, 3h)", 3), Some(12.0));
        assert_eq!(v("F - ago(F, 1h)", 2), Some(6.0));
        // The day began at 23:00 UTC, an hour before the first value.
        assert_eq!(at("total(F, day)", 3).value, Some(18.0));
        assert!(at("total(F, day)", 3).uncertain);
        assert_eq!(at("total(F, 7h)", 3).value, None);
        assert_eq!(v("total(F, hour)", 3), Some(0.0));
        // With two values these are the functions of the displays.
        assert_eq!(v("max(F, 20)", 3), Some(20.0));
        assert_eq!(parse("avg(F, 1h) + avg(F, 1d)").back(), [DAY]);
    }

    #[test]
    fn renames_tags_in_place() {
        let f = parse("avg(Energy, day) /  {Out-1} + max(Energy, TA100200.Energy)");
        assert_eq!(f.tags(), ["Energy", "Out-1", "TA100200.Energy"]);
        let own = f.renamed(|n| (!n.contains('.')).then(|| format!("TA100100.{n}")));
        assert_eq!(
            own,
            "avg(TA100100.Energy, day) /  {TA100100.Out-1} + max(TA100100.Energy, TA100200.Energy)"
        );
        assert_eq!(parse(&own).tags().len(), 3);
        // A tag that is called like a word of the language.
        assert_eq!(quote("en"), "{en}");
        assert_eq!(parse("avg({day}, day)").tags(), ["day"]);
    }

    #[test]
    fn says_where_it_goes_wrong() {
        let err = |s: &str| match Formula::parse(s) {
            Ok(_) => panic!("{s} was accepted"),
            Err(e) => (e.at, e.msg),
        };
        for (s, at, part) in [
            ("", 1, "empty"),
            ("A +", 4, "not finished"),
            ("A + * B", 5, "unexpected `*`"),
            ("(A + B", 7, "`)` is missing"),
            ("sum(A, 1h)", 1, "unknown function"),
            ("total(A + B, 1h)", 7, "needs a tag and a period"),
            ("total(A)", 7, "needs a tag and a period"),
            ("A * 10m", 5, "period goes in"),
            ("avg(A, 5x)", 9, "s, m, h or d"),
            ("avg(A, 90d)", 8, "31d"),
            ("A == 'x'", 6, "texts"),
            ("1 + 2", 1, "no tag"),
            ("if(A, 1)", 1, "wrong number"),
            ("A B", 3, "unexpected `B`"),
            ("é + A", 1, "unexpected `é`"),
        ] {
            let (pos, msg) = err(s);
            assert!(msg.contains(part), "{s}: {msg}");
            assert_eq!(pos, at, "{s}: {msg}");
        }
        assert!(Formula::parse(&format!("{}A", "(".repeat(500))).is_err());
        assert!(Formula::parse(&format!("{}A", "-".repeat(500))).is_err());
    }
}
