//! STEP 7 Classic AWL/STL sources: UDTs (`TYPE`), data blocks (`DATA_BLOCK`) and the
//! interfaces of function blocks (`FUNCTION_BLOCK`), so that every DB member gets its
//! absolute address, e.g. `"DB_Motoren".M[3].Speed` -> `DB10.DBD26`.
//!
//! Memory layout follows S7-300/400 rules: BOOLs are packed bit by bit, BYTE and CHAR take
//! the next whole byte, everything else starts on an even byte; STRUCT, ARRAY and UDT
//! start on an even byte and occupy an even number of bytes; `STRING[n]` takes n+2 bytes.
//! In instance DBs every declaration section (IN, OUT, IN_OUT, STAT) starts on an even
//! byte, and IN_OUT parameters of a complex type are a 6-byte pointer.

use std::collections::HashMap;

use serde::Serialize;
use skipper_core::DataType;
use skipper_s7::{Area, S7Address};
use thiserror::Error;

use crate::symbols::{Symbol, Target};

#[derive(Debug, Error, PartialEq, Eq)]
pub enum AwlError {
    #[error("line {line}: {msg}")]
    Syntax { line: usize, msg: String },
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Ident(String),
    Quoted(String),
    Number(String),
    Str,
    Punct(&'static str),
}

#[derive(Debug, Clone)]
struct Token {
    tok: Tok,
    line: usize,
    /// `// comment` following this token on the same line (kept for `;`).
    comment: Option<String>,
}

fn tokenize(src: &str) -> Vec<Token> {
    let chars: Vec<char> = src.chars().collect();
    let mut out: Vec<Token> = Vec::new();
    let mut i = 0;
    let mut line = 1;
    let puncts: [&'static str; 13] = [
        ":=", "..", ":", ";", "[", "]", ",", "(", ")", ".", "=", "-", "+",
    ];
    while i < chars.len() {
        let c = chars[i];
        if c == '\n' {
            line += 1;
            i += 1;
        } else if c.is_whitespace() {
            i += 1;
        } else if c == '/' && chars.get(i + 1) == Some(&'/') {
            let start = i + 2;
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            let text: String = chars[start..i].iter().collect();
            if let Some(last) = out.last_mut().filter(|t| t.line == line) {
                last.comment = Some(text.trim().to_string());
            }
        } else if c == '(' && chars.get(i + 1) == Some(&'*') {
            // Block comment, e.g. the `(*$PDIAG <?xml ...> *)` ProDiag data at the end
            // of a generated source.
            i += 2;
            while i < chars.len() && !(chars[i] == '*' && chars.get(i + 1) == Some(&')')) {
                if chars[i] == '\n' {
                    line += 1;
                }
                i += 1;
            }
            i += 2;
        } else if c == '{' {
            // Attributes such as { S7_m_c := 'true' }.
            while i < chars.len() && chars[i] != '}' {
                if chars[i] == '\n' {
                    line += 1;
                }
                i += 1;
            }
            i += 1;
        } else if c == '"' || c == '\'' {
            let start = i + 1;
            i += 1;
            while i < chars.len() && chars[i] != c && chars[i] != '\n' {
                i += 1;
            }
            let text: String = chars[start..i.min(chars.len())].iter().collect();
            // Skip the closing quote, but leave a newline of an unterminated quote
            // (e.g. an apostrophe in a TITLE) so that the line count stays right.
            if chars.get(i) == Some(&c) {
                i += 1;
            }
            out.push(Token {
                tok: if c == '"' {
                    Tok::Quoted(text)
                } else {
                    Tok::Str
                },
                line,
                comment: None,
            });
        } else if c.is_ascii_alphabetic() || c == '_' {
            let start = i;
            while i < chars.len()
                && (chars[i].is_ascii_alphanumeric() || chars[i] == '_' || chars[i] == '#')
            {
                i += 1;
            }
            out.push(Token {
                tok: Tok::Ident(chars[start..i].iter().collect()),
                line,
                comment: None,
            });
        } else if c.is_ascii_digit() {
            let start = i;
            while i < chars.len() {
                let d = chars[i];
                let decimal = d == '.' && chars.get(i + 1).is_some_and(|n| n.is_ascii_digit());
                if d.is_ascii_alphanumeric() || d == '#' || d == '_' || decimal {
                    i += 1;
                } else {
                    break;
                }
            }
            out.push(Token {
                tok: Tok::Number(chars[start..i].iter().collect()),
                line,
                comment: None,
            });
        } else {
            let rest: String = chars[i..(i + 2).min(chars.len())].iter().collect();
            let p = puncts.iter().find(|p| rest.starts_with(**p)).copied();
            let p = p.unwrap_or("?");
            i += if p == "?" { 1 } else { p.len() };
            out.push(Token {
                tok: Tok::Punct(p),
                line,
                comment: None,
            });
        }
    }
    out
}

/// A declared type.
#[derive(Debug, Clone, PartialEq)]
pub enum Ty {
    Elem(DataType),
    /// POINTER, ANY, TIMER, COUNTER, BLOCK_xx: occupies space but is not a tag.
    Opaque(u32),
    Struct(Vec<Decl>),
    Array {
        dims: Vec<(i32, i32)>,
        elem: Box<Ty>,
    },
    /// A UDT or FB, by key (`"Name"` -> `Name`, `UDT 1` -> `UDT 1`).
    Named(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Decl {
    pub name: String,
    pub ty: Ty,
    pub comment: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct FbInterface {
    pub input: Vec<Decl>,
    pub output: Vec<Decl>,
    pub in_out: Vec<Decl>,
    pub stat: Vec<Decl>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum DbBody {
    Struct(Vec<Decl>),
    /// Instance DB of an FB, or DB of a UDT type.
    Of(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct DbSource {
    /// Key as written: `DB 10` or the symbolic name.
    pub key: String,
    pub body: DbBody,
}

/// Everything of interest in one or more AWL source files.
#[derive(Debug, Default, Clone)]
pub struct Source {
    pub udts: HashMap<String, Vec<Decl>>,
    pub fbs: HashMap<String, FbInterface>,
    pub dbs: Vec<DbSource>,
}

struct Parser {
    toks: Vec<Token>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos).map(|t| &t.tok)
    }

    fn line(&self) -> usize {
        self.toks
            .get(self.pos)
            .or(self.toks.last())
            .map_or(0, |t| t.line)
    }

    fn err<T>(&self, msg: impl Into<String>) -> Result<T, AwlError> {
        Err(AwlError::Syntax {
            line: self.line(),
            msg: msg.into(),
        })
    }

    fn next(&mut self) -> Option<Token> {
        let t = self.toks.get(self.pos).cloned();
        self.pos += 1;
        t
    }

    fn is_kw(&self, kw: &str) -> bool {
        matches!(self.peek(), Some(Tok::Ident(s)) if s.eq_ignore_ascii_case(kw))
    }

    fn expect_punct(&mut self, p: &str) -> Result<Token, AwlError> {
        match self.next() {
            Some(t) if t.tok == Tok::Punct(match_punct(p)) => Ok(t),
            other => {
                self.pos -= 1;
                self.err(format!("expected `{p}`, found {:?}", other.map(|t| t.tok)))
            }
        }
    }

    fn skip_to_kw(&mut self, kw: &str) {
        while self.peek().is_some() && !self.is_kw(kw) {
            self.pos += 1;
        }
        self.pos += 1;
    }

    fn skip_line(&mut self) {
        let line = self.line();
        while self.toks.get(self.pos).is_some_and(|t| t.line == line) {
            self.pos += 1;
        }
    }

    /// `"Name"`, `DB 10`, `UDT 1`, `FB 5`, `SFB 4`. Returns the key.
    fn block_ref(&mut self) -> Option<String> {
        match self.peek()?.clone() {
            Tok::Quoted(s) => {
                self.pos += 1;
                Some(s)
            }
            Tok::Ident(kind) => {
                let up = kind.to_ascii_uppercase();
                // `DB10` written without a space comes as one identifier.
                for k in ["UDT", "SFB", "DB", "FB"] {
                    if let Some(n) = up.strip_prefix(k).filter(|n| n.parse::<u16>().is_ok()) {
                        self.pos += 1;
                        return Some(format!("{k} {n}"));
                    }
                }
                if ["UDT", "SFB", "DB", "FB"].contains(&up.as_str()) {
                    if let Some(Tok::Number(n)) = self.toks.get(self.pos + 1).map(|t| &t.tok) {
                        let key = format!("{up} {n}");
                        self.pos += 2;
                        return Some(key);
                    }
                }
                None
            }
            _ => None,
        }
    }

    fn int(&mut self) -> Result<i32, AwlError> {
        let neg = matches!(self.peek(), Some(Tok::Punct("-")));
        if neg {
            self.pos += 1;
        }
        match self.next().map(|t| t.tok) {
            Some(Tok::Number(n)) => match n.parse::<i32>() {
                Ok(v) => Ok(if neg { -v } else { v }),
                Err(_) => self.err(format!("bad number `{n}`")),
            },
            other => self.err(format!("expected a number, found {other:?}")),
        }
    }

    fn ty(&mut self) -> Result<Ty, AwlError> {
        if self.is_kw("STRUCT") {
            self.pos += 1;
            let decls = self.decls("END_STRUCT")?;
            return Ok(Ty::Struct(decls));
        }
        if self.is_kw("ARRAY") {
            self.pos += 1;
            self.expect_punct("[")?;
            let mut dims = Vec::new();
            loop {
                let a = self.int()?;
                self.expect_punct("..")?;
                let b = self.int()?;
                if b < a || (i64::from(b) - i64::from(a)) > 65_535 {
                    return self.err(format!("bad array bounds {a}..{b}"));
                }
                dims.push((a, b));
                if matches!(self.peek(), Some(Tok::Punct(","))) {
                    self.pos += 1;
                    continue;
                }
                break;
            }
            self.expect_punct("]")?;
            if !self.is_kw("OF") {
                return self.err("expected OF");
            }
            self.pos += 1;
            let elem = Box::new(self.ty()?);
            return Ok(Ty::Array { dims, elem });
        }
        if self.is_kw("STRING") {
            self.pos += 1;
            let mut n = 254;
            if matches!(self.peek(), Some(Tok::Punct("["))) {
                self.pos += 1;
                n = self.int()?;
                self.expect_punct("]")?;
            }
            let n = u8::try_from(n).ok().filter(|n| *n <= 254);
            return match n {
                Some(n) => Ok(Ty::Elem(DataType::String(n))),
                None => self.err("STRING length must be 0..254"),
            };
        }
        if let Some(key) = self.block_ref() {
            return Ok(Ty::Named(key));
        }
        let Some(Tok::Ident(name)) = self.peek().cloned() else {
            return self.err(format!("expected a type, found {:?}", self.peek()));
        };
        self.pos += 1;
        let up = name.to_ascii_uppercase();
        let opaque = match up.as_str() {
            "POINTER" => Some(6),
            "ANY" => Some(10),
            "TIMER" | "COUNTER" | "BLOCK_DB" | "BLOCK_FB" | "BLOCK_FC" | "BLOCK_SDB" => Some(2),
            _ => None,
        };
        if let Some(n) = opaque {
            return Ok(Ty::Opaque(n));
        }
        match up.parse::<DataType>() {
            Ok(dt) => Ok(Ty::Elem(dt)),
            Err(_) => self.err(format!("unknown type `{name}`")),
        }
    }

    /// Declarations up to and including `end` (`END_STRUCT` or `END_VAR`).
    fn decls(&mut self, end: &str) -> Result<Vec<Decl>, AwlError> {
        let mut out = Vec::new();
        loop {
            if self.is_kw(end) {
                self.pos += 1;
                return Ok(out);
            }
            let name = match self.next().map(|t| t.tok) {
                Some(Tok::Ident(n)) | Some(Tok::Quoted(n)) => n,
                None => return self.err(format!("missing {end}")),
                Some(other) => {
                    self.pos -= 1;
                    return self.err(format!("expected a name, found {other:?}"));
                }
            };
            self.expect_punct(":")?;
            let ty = self.ty()?;
            // Initial value: skip to `;`.
            while !matches!(self.peek(), Some(Tok::Punct(";")) | None) {
                self.pos += 1;
            }
            let semi = self.expect_punct(";")?;
            out.push(Decl {
                name,
                ty,
                comment: semi.comment.unwrap_or_default(),
            });
        }
    }

    fn data_block(&mut self, src: &mut Source) -> Result<(), AwlError> {
        let Some(key) = self.block_ref() else {
            return self.err("DATA_BLOCK without a name or number");
        };
        loop {
            match self.peek() {
                None => return self.err("missing END_DATA_BLOCK"),
                Some(Tok::Ident(s)) if s.eq_ignore_ascii_case("STRUCT") => {
                    self.pos += 1;
                    let decls = self.decls("END_STRUCT")?;
                    src.dbs.push(DbSource {
                        key,
                        body: DbBody::Struct(decls),
                    });
                    break;
                }
                Some(Tok::Ident(s)) if s.eq_ignore_ascii_case("BEGIN") => {
                    return self.err("data block without a structure");
                }
                _ => {
                    if let Some(of) = self.block_ref() {
                        src.dbs.push(DbSource {
                            key,
                            body: DbBody::Of(of),
                        });
                        break;
                    }
                    // Header line: TITLE, AUTHOR, VERSION, ...
                    self.skip_line();
                }
            }
        }
        self.skip_to_kw("END_DATA_BLOCK");
        Ok(())
    }

    fn function_block(&mut self, src: &mut Source) -> Result<(), AwlError> {
        let Some(key) = self.block_ref() else {
            return self.err("FUNCTION_BLOCK without a name or number");
        };
        let mut fb = FbInterface::default();
        loop {
            let section = match self.peek() {
                None => return self.err("missing END_FUNCTION_BLOCK"),
                Some(Tok::Ident(s)) => s.to_ascii_uppercase(),
                _ => {
                    self.pos += 1;
                    continue;
                }
            };
            match section.as_str() {
                "VAR_INPUT" | "VAR_OUTPUT" | "VAR_IN_OUT" | "VAR" | "VAR_TEMP" => {
                    self.pos += 1;
                    let d = self.decls("END_VAR")?;
                    match section.as_str() {
                        "VAR_INPUT" => fb.input.extend(d),
                        "VAR_OUTPUT" => fb.output.extend(d),
                        "VAR_IN_OUT" => fb.in_out.extend(d),
                        "VAR" => fb.stat.extend(d),
                        _ => {}
                    }
                }
                "BEGIN" | "END_FUNCTION_BLOCK" => break,
                _ => self.skip_line(),
            }
        }
        src.fbs.insert(key, fb);
        self.skip_to_kw("END_FUNCTION_BLOCK");
        Ok(())
    }

    fn type_block(&mut self, src: &mut Source) -> Result<(), AwlError> {
        let Some(key) = self.block_ref() else {
            return self.err("TYPE without a name or number");
        };
        while !self.is_kw("STRUCT") {
            if self.peek().is_none() {
                return self.err("missing STRUCT in TYPE");
            }
            self.skip_line();
        }
        self.pos += 1;
        let decls = self.decls("END_STRUCT")?;
        src.udts.insert(key, decls);
        self.skip_to_kw("END_TYPE");
        Ok(())
    }
}

fn match_punct(p: &str) -> &'static str {
    [
        ":=", "..", ":", ";", "[", "]", ",", "(", ")", ".", "=", "-", "+",
    ]
    .into_iter()
    .find(|x| *x == p)
    .unwrap_or("?")
}

impl Source {
    /// Parse a source file and add its blocks. Can be called for several files.
    pub fn add(&mut self, text: &str) -> Result<(), AwlError> {
        let mut p = Parser {
            toks: tokenize(text),
            pos: 0,
        };
        while let Some(t) = p.peek().cloned() {
            let Tok::Ident(kw) = t else {
                p.pos += 1;
                continue;
            };
            p.pos += 1;
            match kw.to_ascii_uppercase().as_str() {
                "TYPE" => p.type_block(self)?,
                "DATA_BLOCK" => p.data_block(self)?,
                "FUNCTION_BLOCK" => p.function_block(self)?,
                "FUNCTION" => p.skip_to_kw("END_FUNCTION"),
                "ORGANIZATION_BLOCK" => p.skip_to_kw("END_ORGANIZATION_BLOCK"),
                _ => {}
            }
        }
        Ok(())
    }

    pub fn parse(text: &str) -> Result<Source, AwlError> {
        let mut s = Source::default();
        s.add(text)?;
        Ok(s)
    }
}

/// One addressable member of a DB.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Member {
    /// e.g. `M[3].Speed`
    pub path: String,
    #[serde(serialize_with = "ser_addr")]
    pub address: S7Address,
    pub comment: String,
}

fn ser_addr<S: serde::Serializer>(a: &S7Address, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&a.to_string())
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DbLayout {
    /// Symbolic name if known, else `DB n`.
    pub name: String,
    pub number: Option<u16>,
    pub size: u32,
    pub members: Vec<Member>,
}

struct Cursor {
    off: u32,
    bit: u8,
}

impl Cursor {
    fn byte(&mut self) {
        if self.bit > 0 {
            self.off += 1;
            self.bit = 0;
        }
    }

    fn even(&mut self) {
        self.byte();
        if self.off % 2 == 1 {
            self.off += 1;
        }
    }
}

struct Layouter<'a> {
    src: &'a Source,
    alias: &'a HashMap<String, String>,
    db: u16,
    out: Vec<Member>,
}

impl Layouter<'_> {
    fn find<'s, T>(&self, map: &'s HashMap<String, T>, key: &str) -> Option<&'s T> {
        map.get(key)
            .or_else(|| self.alias.get(key).and_then(|k| map.get(k)))
    }

    fn place(
        &mut self,
        ty: &Ty,
        path: &str,
        comment: &str,
        c: &mut Cursor,
        depth: usize,
    ) -> Result<(), String> {
        if depth > 32 {
            return Err(format!("{path}: types nested too deep (recursive UDT?)"));
        }
        match ty {
            Ty::Elem(DataType::Bool) => {
                self.push(path, comment, c.off, c.bit, DataType::Bool);
                c.bit += 1;
                if c.bit == 8 {
                    c.off += 1;
                    c.bit = 0;
                }
            }
            Ty::Elem(dt @ (DataType::Byte | DataType::Char)) => {
                c.byte();
                self.push(path, comment, c.off, 0, *dt);
                c.off += 1;
            }
            Ty::Elem(dt) => {
                c.even();
                self.push(path, comment, c.off, 0, *dt);
                c.off += dt.byte_size() as u32;
            }
            Ty::Opaque(n) => {
                c.even();
                c.off += n;
            }
            Ty::Struct(decls) => {
                c.even();
                for d in decls {
                    self.place(&d.ty, &join(path, &d.name), &d.comment, c, depth + 1)?;
                }
                c.even();
            }
            Ty::Array { dims, elem } => {
                c.even();
                let mut idx: Vec<i32> = dims.iter().map(|d| d.0).collect();
                'outer: loop {
                    let p = format!(
                        "{path}[{}]",
                        idx.iter().map(i32::to_string).collect::<Vec<_>>().join(",")
                    );
                    self.place(elem, &p, comment, c, depth + 1)?;
                    // Row-major: last index runs fastest.
                    for k in (0..idx.len()).rev() {
                        if idx[k] < dims[k].1 {
                            idx[k] += 1;
                            continue 'outer;
                        }
                        idx[k] = dims[k].0;
                    }
                    break;
                }
                c.even();
            }
            Ty::Named(key) => {
                if let Some(decls) = self.find(&self.src.udts, key) {
                    let decls = decls.clone();
                    self.place(&Ty::Struct(decls), path, comment, c, depth + 1)?;
                } else if let Some(fb) = self.find(&self.src.fbs, key) {
                    let fb = fb.clone();
                    self.instance(&fb, path, c, depth + 1)?;
                } else {
                    return Err(format!("{path}: type `{key}` not found in the sources"));
                }
            }
        }
        Ok(())
    }

    fn instance(
        &mut self,
        fb: &FbInterface,
        path: &str,
        c: &mut Cursor,
        depth: usize,
    ) -> Result<(), String> {
        let sections: [(&[Decl], bool); 4] = [
            (&fb.input, false),
            (&fb.output, false),
            (&fb.in_out, true),
            (&fb.stat, false),
        ];
        for (decls, by_ref) in sections {
            c.even();
            for d in decls {
                let complex = !matches!(d.ty, Ty::Elem(dt) if !matches!(dt, DataType::String(_) | DataType::DateTime));
                if by_ref && complex {
                    self.place(&Ty::Opaque(6), "", "", c, depth)?;
                } else {
                    self.place(&d.ty, &join(path, &d.name), &d.comment, c, depth)?;
                }
            }
        }
        c.even();
        Ok(())
    }

    fn push(&mut self, path: &str, comment: &str, start: u32, bit: u8, dt: DataType) {
        self.out.push(Member {
            path: path.to_string(),
            address: S7Address {
                area: Area::DataBlock,
                db: self.db,
                start,
                bit,
                data_type: dt,
            },
            comment: comment.to_string(),
        });
    }
}

fn join(path: &str, name: &str) -> String {
    if path.is_empty() {
        name.to_string()
    } else {
        format!("{path}.{name}")
    }
}

/// Compute the layout of every DB in `src`. Symbolic DB, UDT and FB names are resolved to
/// numbers (and back) with the symbol table. DBs that fail are reported in the second list.
pub fn layouts(src: &Source, symbols: &[Symbol]) -> (Vec<DbLayout>, Vec<String>) {
    // name <-> "KIND n" in both directions.
    let mut alias: HashMap<String, String> = HashMap::new();
    for s in symbols {
        if let Target::Block { kind, number } = s.target() {
            let key = format!("{kind} {number}");
            alias.insert(s.name.clone(), key.clone());
            alias.insert(key, s.name.clone());
        }
    }
    let mut out = Vec::new();
    let mut problems = Vec::new();
    for db in &src.dbs {
        let numeric = db
            .key
            .strip_prefix("DB ")
            .and_then(|n| n.parse::<u16>().ok());
        let number = numeric.or_else(|| {
            alias
                .get(&db.key)
                .and_then(|k| k.strip_prefix("DB "))
                .and_then(|n| n.parse().ok())
        });
        let name = if numeric.is_some() {
            alias
                .get(&db.key)
                .cloned()
                .unwrap_or_else(|| db.key.clone())
        } else {
            db.key.clone()
        };
        let mut l = Layouter {
            src,
            alias: &alias,
            db: number.unwrap_or(0),
            out: Vec::new(),
        };
        let mut c = Cursor { off: 0, bit: 0 };
        let ty = match &db.body {
            DbBody::Struct(d) => Ty::Struct(d.clone()),
            DbBody::Of(k) => Ty::Named(k.clone()),
        };
        match l.place(&ty, "", "", &mut c, 0) {
            Ok(()) => {
                if number.is_none() {
                    problems.push(format!("{name}: DB number unknown (add the symbol table)"));
                }
                out.push(DbLayout {
                    name,
                    number,
                    size: c.off,
                    members: l.out,
                });
            }
            Err(e) => problems.push(format!("{name}: {e}")),
        }
    }
    (out, problems)
}
