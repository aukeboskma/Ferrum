//! Values from other software: a web service (REST) or a database (SQL).
//!
//! The settings hold *requests* with a name; an address says which request and where in the
//! answer the value is: `rest:stock#tanks[name=TA100100].level` or `sql:order#product`.
//! What an answer looks like for each path is in the crate `skipper-fetch`.

use crate::object::{Device, DeviceKind};
use crate::procedure::{self, Run};
use crate::resolve::{ModelError, ResolvedTag};
use crate::AddressKind;
use serde::{Deserialize, Serialize};
use skipper_core::DataType;
use std::collections::HashSet;
use std::fmt;
use std::str::Chars;

/// How the certificate of the other side is checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tls {
    #[default]
    Verify,
    /// Encrypted, but not certain who is at the other end.
    Unchecked,
    /// Not encrypted. For a web service the address decides (`http://`).
    Off,
}

/// One thing to ask.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Request {
    pub name: String,
    /// Path after the address (`/orders?state=open`), or the SQL query. With values, see
    /// [`crate::procedure`].
    pub text: String,
    /// On command instead of with the scan. SQL only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<Run>,
}

/// How to log in to a web service.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RestAuth {
    #[default]
    None,
    /// User name and password.
    Basic,
    /// `Authorization: Bearer <password>`.
    Bearer,
    /// A key in a header; `user` is the name of the header.
    Header,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RestSettings {
    /// `https://server/api`; the path of a request comes after it.
    pub address: String,
    #[serde(default)]
    pub auth: RestAuth,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub user: String,
    /// The runtime stores it encrypted, for this address and login only.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub password: String,
    #[serde(default)]
    pub tls: Tls,
    /// Certificates to trust (PEM). Empty: those of the operating system.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub ca_pem: String,
    #[serde(default = "default_timeout")]
    pub timeout_ms: u64,
    #[serde(default)]
    pub requests: Vec<Request>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SqlServer {
    #[default]
    SqlServer,
    Postgres,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SqlSettings {
    #[serde(default)]
    pub server: SqlServer,
    /// `server`, `server:1433` or `server\INSTANCE`.
    pub address: String,
    pub database: String,
    #[serde(default)]
    pub user: String,
    /// The runtime stores it encrypted, for this address and user only.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub password: String,
    #[serde(default)]
    pub tls: Tls,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub ca_pem: String,
    #[serde(default = "default_timeout")]
    pub timeout_ms: u64,
    #[serde(default)]
    pub requests: Vec<Request>,
}

fn default_timeout() -> u64 {
    10_000
}

/// The settings of either kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Rest(RestSettings),
    Sql(SqlSettings),
}

impl Source {
    pub fn of(kind: &DeviceKind) -> Option<Source> {
        match kind {
            DeviceKind::Rest(s) => Some(Source::Rest(s.clone())),
            DeviceKind::Sql(s) => Some(Source::Sql(s.clone())),
            _ => None,
        }
    }

    pub fn address(&self) -> &str {
        match self {
            Source::Rest(s) => &s.address,
            Source::Sql(s) => &s.address,
        }
    }

    pub fn requests(&self) -> &[Request] {
        match self {
            Source::Rest(s) => &s.requests,
            Source::Sql(s) => &s.requests,
        }
    }

    pub fn address_kind(&self) -> AddressKind {
        match self {
            Source::Rest(_) => AddressKind::Rest,
            Source::Sql(_) => AddressKind::Sql,
        }
    }

    /// What an engineer has to correct before the settings can be stored.
    pub fn check(&self) -> Result<(), String> {
        if let Source::Rest(s) = self {
            let rest = s
                .address
                .strip_prefix("https://")
                .or_else(|| s.address.strip_prefix("http://"))
                .ok_or("the address must start with https:// or http://")?;
            let host = rest.split('/').next().unwrap_or_default();
            if host.is_empty() {
                return Err("the address has no server name".into());
            }
            if host.contains('@') {
                return Err("put the user and the password in their own fields".into());
            }
            if rest.contains(['?', '#', '\\']) || rest.contains(char::is_whitespace) {
                return Err("the address is the part that all requests share, without `?`".into());
            }
        }
        let mut names = HashSet::new();
        for r in self.requests() {
            if !is_name(&r.name) {
                return Err(format!(
                    "request `{}`: use letters, digits, `_` and `-` for the name",
                    r.name
                ));
            }
            if !names.insert(&r.name) {
                return Err(format!("two requests are called `{}`", r.name));
            }
            if matches!(self, Source::Sql(_)) && r.text.trim().is_empty() {
                return Err(format!("request `{}` has no query", r.name));
            }
            let sql = matches!(self, Source::Sql(_));
            if r.run.is_some() && !sql {
                return Err(format!(
                    "request `{}`: only a database can run something on command",
                    r.name
                ));
            }
            procedure::check(&r.text, sql, r.run.as_ref())
                .map_err(|e| format!("request `{}`: {e}", r.name))?;
        }
        Ok(())
    }
}

/// A tag that asks for a request its device does not have.
pub(crate) fn unknown_request(devices: &[Device], tag: &ResolvedTag) -> Option<ModelError> {
    let a = tag.address.as_ref()?.fetch()?;
    let device = devices
        .iter()
        .find(|d| Some(&d.name) == tag.device.as_ref())?;
    let source = Source::of(&device.kind)?;
    let msg = match source.requests().iter().find(|r| r.name == a.request) {
        None => format!("`{}` has no request `{}`", device.name, a.request),
        Some(r) => a.fits(r).err()?,
    };
    Some(ModelError::Io {
        instance: tag.instance.clone(),
        attribute: tag.attribute.clone(),
        msg,
    })
}

fn is_name(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '-')
}

/// One step from an answer towards a value.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Step {
    /// `name` or `"name with . or ["`; for a database the column.
    Field(String),
    /// `[0]`: the first one in a list.
    Index(usize),
    /// `[line=L1]`: the first one in a list with this value.
    Where(String, String),
    /// `count()`: how many there are in a list.
    Count,
    /// How the last run went, for a request that runs on command.
    Last(Last),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Last {
    /// `ok()`: whether it worked.
    Ok,
    /// `error()`: why it did not; empty when it did.
    Error,
    /// `time()`: when it was ready.
    Time,
}

impl Last {
    fn parse(s: &str) -> Option<Last> {
        Some(match s {
            "ok()" => Last::Ok,
            "error()" => Last::Error,
            "time()" => Last::Time,
            _ => return None,
        })
    }
}

/// Read a path such as `orders[line=L1].product` or `orders.count()`. Empty: the answer
/// itself.
pub fn steps(path: &str) -> Result<Vec<Step>, String> {
    if let Some(l) = Last::parse(path) {
        return Ok(vec![Step::Last(l)]);
    }
    let mut out = Vec::new();
    let mut rest = path.chars();
    while let Some(c) = rest.clone().next() {
        if out.last() == Some(&Step::Count) {
            return Err(format!("`{path}`: nothing can come after count()"));
        }
        if c == '[' {
            rest.next();
            out.push(choice(&mut rest).ok_or_else(|| {
                format!("`{path}`: write [0] for the first one or [name=value] to find one")
            })?);
            continue;
        }
        if !out.is_empty() {
            if c != '.' {
                return Err(format!("`{path}`: a `.` is missing"));
            }
            rest.next();
        }
        let quoted = rest.clone().next() == Some('"');
        let name = word(&mut rest, &['.', '[', ']'])
            .filter(|n| !n.is_empty())
            .ok_or_else(|| format!("`{path}`: a name is missing or not closed"))?;
        out.push(match name.as_str() {
            "count()" if !quoted => Step::Count,
            _ => Step::Field(name),
        });
    }
    Ok(out)
}

/// Text up to one of `ends`, or between quotes. `None`: the closing quote is missing.
fn word(rest: &mut Chars<'_>, ends: &[char]) -> Option<String> {
    let mut out = String::new();
    if rest.clone().next() == Some('"') {
        rest.next();
        loop {
            match rest.next()? {
                '"' => return Some(out),
                c => out.push(c),
            }
        }
    }
    while let Some(c) = rest.clone().next().filter(|c| !ends.contains(c)) {
        out.push(c);
        rest.next();
    }
    Some(out.trim().to_string())
}

/// What is between `[` and `]`.
fn choice(rest: &mut Chars<'_>) -> Option<Step> {
    let quoted = rest.clone().next() == Some('"');
    let name = word(rest, &['=', ']']).filter(|n| !n.is_empty())?;
    match rest.next()? {
        ']' if !quoted => name.parse().ok().map(Step::Index),
        '=' => {
            let value = word(rest, &[']'])?;
            (rest.next()? == ']').then_some(Step::Where(name, value))
        }
        _ => None,
    }
}

/// Where a value comes from.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FetchAddress {
    pub sql: bool,
    pub request: String,
    /// `sql:order@PL100100#product`: the request for this object (`{me}` in its text).
    pub object: Option<String>,
    /// As written, see [`steps`].
    pub path: String,
    pub data_type: DataType,
}

/// `order`, or `order@PL100100` for an object.
pub fn key(request: &str, object: Option<&str>) -> String {
    match object {
        Some(o) => format!("{request}@{o}"),
        None => request.to_string(),
    }
}

const REST: &str = "rest:";
const SQL: &str = "sql:";

fn after<'a>(text: &'a str, start: &str) -> Option<&'a str> {
    let head = text.get(..start.len())?;
    head.eq_ignore_ascii_case(start)
        .then(|| &text[start.len()..])
}

pub(crate) fn is_rest(text: &str) -> bool {
    after(text, REST).is_some()
}

pub(crate) fn is_sql(text: &str) -> bool {
    after(text, SQL).is_some()
}

impl FetchAddress {
    pub fn new(text: &str, data_type: Option<DataType>) -> Result<FetchAddress, String> {
        let data_type = data_type.ok_or_else(|| format!("`{text}`: the data type is missing"))?;
        let sql = is_sql(text);
        let rest = after(text, if sql { SQL } else { REST }).unwrap_or(text);
        let (request, path) = rest.split_once('#').unwrap_or((rest, ""));
        let (request, object) = match request.split_once('@') {
            Some((r, o)) => (r, Some(o.trim())),
            None => (request, None),
        };
        let (request, path) = (request.trim(), path.trim());
        if object.is_some_and(|o| !is_name(o)) {
            return Err(format!("`{text}`: after `@` comes the name of an object"));
        }
        if !is_name(request) {
            return Err(format!(
                "`{text}`: after `{}` comes the name of a request, such as {}",
                if sql { SQL } else { REST },
                if sql {
                    "sql:order#product"
                } else {
                    "rest:stock#tank.level"
                }
            ));
        }
        steps(path)?;
        Ok(FetchAddress {
            sql,
            request: request.to_string(),
            object: object.map(str::to_string),
            path: path.to_string(),
            data_type,
        })
    }

    pub fn kind(&self) -> AddressKind {
        if self.sql {
            AddressKind::Sql
        } else {
            AddressKind::Rest
        }
    }

    /// What is asked: the request, and for which object.
    pub fn key(&self) -> String {
        key(&self.request, self.object.as_deref())
    }

    /// Without the data type.
    pub fn text(&self) -> String {
        let start = if self.sql { SQL } else { REST };
        match self.path.as_str() {
            "" => format!("{start}{}", self.key()),
            path => format!("{start}{}#{path}", self.key()),
        }
    }

    fn fits(&self, r: &Request) -> Result<(), String> {
        let last = matches!(steps(&self.path).as_deref(), Ok([Step::Last(_)]));
        if last && r.run.is_none() {
            return Err(format!(
                "`{}` is only for a request that runs on command",
                self.path
            ));
        }
        let pieces = procedure::pieces(&r.text, self.sql).unwrap_or_default();
        let needs = procedure::params(&pieces)
            .iter()
            .any(|p| p.name.needs_object());
        if needs && self.object.is_none() {
            return Err(format!(
                "request `{}` is asked for an object: write `{}@{{name}}`",
                r.name, r.name
            ));
        }
        Ok(())
    }
}

impl fmt::Display for FetchAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.text(), self.data_type)
    }
}

impl Serialize for FetchAddress {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Attribute, EquipmentLevel, Instance, TagAddress, Template};

    #[test]
    fn paths() {
        let f = |s: &str| Step::Field(s.into());
        let w = |k: &str, v: &str| Step::Where(k.into(), v.into());
        for (path, want) in [
            ("", vec![]),
            ("level", vec![f("level")]),
            ("a.b c", vec![f("a"), f("b c")]),
            ("[2].x", vec![Step::Index(2), f("x")]),
            (
                "tanks[name=TA100100].level",
                vec![f("tanks"), w("name", "TA100100"), f("level")],
            ),
            (r#"[id="a]=b"]"#, vec![w("id", "a]=b")]),
            (r#""a.b"."count()""#, vec![f("a.b"), f("count()")]),
            ("open.count()", vec![f("open"), Step::Count]),
            ("count()", vec![Step::Count]),
            ("ok()", vec![Step::Last(Last::Ok)]),
        ] {
            assert_eq!(steps(path), Ok(want), "{path}");
        }
        for path in [
            ".a",
            "a.",
            "a..b",
            "a[",
            "a[]",
            "a[x]",
            "a[-1]",
            "a[=1]",
            "a[b=1",
            "a]b",
            "a[0]b",
            r#""a"#,
            r#""a"b"#,
            "count().a",
        ] {
            assert!(steps(path).is_err(), "{path}");
        }
    }

    #[test]
    fn addresses() {
        for (text, shown, kind) in [
            (
                " REST:stock#a.b:INT",
                "rest:stock#a.b:INT",
                AddressKind::Rest,
            ),
            (
                "sql:order#[at=12:30].name",
                "sql:order#[at=12:30].name:REAL",
                AddressKind::Sql,
            ),
            ("sql:count:DINT", "sql:count:DINT", AddressKind::Sql),
            (
                "sql:order @ PL100100 #ok():BOOL",
                "sql:order@PL100100#ok():BOOL",
                AddressKind::Sql,
            ),
        ] {
            assert_eq!(AddressKind::of(text), kind);
            let ty = if shown.ends_with("REAL") {
                Some(DataType::Real)
            } else {
                None
            };
            let a = TagAddress::parse(text, ty).expect(text);
            assert_eq!((a.to_string().as_str(), a.kind()), (shown, kind));
            assert_eq!(TagAddress::parse(&a.to_string(), None), Ok(a));
        }
        for text in [
            "rest:",
            "rest:#a",
            "sql:a b#c",
            "sql:a#b[",
            "rest:a",
            "sql:a@#b:INT",
            "sql:a@b.c#d:INT",
        ] {
            assert!(TagAddress::parse(text, None).is_err(), "{text}");
        }
        assert_eq!(AddressKind::of("DB1.DBW0"), AddressKind::S7);
    }

    #[test]
    fn settings_that_cannot_work() {
        let rest = |address: &str, names: &[&str]| {
            let requests = names.iter().map(|n| Request {
                name: n.to_string(),
                ..Default::default()
            });
            Source::Rest(RestSettings {
                address: address.into(),
                requests: requests.collect(),
                ..Default::default()
            })
        };
        assert_eq!(rest("https://lab.example/api", &["a", "b"]).check(), Ok(()));
        for (address, names) in [
            ("lab.example", &["a"][..]),
            ("https://", &["a"]),
            ("https://u:p@lab.example", &["a"]),
            ("https://lab.example/?key=1", &["a"]),
            ("https://lab.example", &["a", "a"]),
            ("https://lab.example", &["a#b"]),
        ] {
            assert!(rest(address, names).check().is_err(), "{address} {names:?}");
        }
    }

    #[test]
    fn a_request_must_exist() {
        let device: Device = serde_json::from_value(serde_json::json!({
            "name": "ERP", "kind": "sql", "server": "postgres", "address": "db", "database": "erp",
            "requests": [{ "name": "order", "text": "SELECT 1" }]
        }))
        .expect("device");
        let mut model = crate::deploy::Model {
            templates: vec![Template::new("Line", EquipmentLevel::Unit).attr(
                Attribute::new("Product", DataType::String(40)).io("sql:{q}#[line={name}].p"),
            )],
            instances: vec![Instance::new("PL100100", "Line")
                .on_device("ERP")
                .param("q", "order")],
            devices: vec![device],
        };
        let (configs, _) = crate::runtime::driver_configs(&model).expect("configs");
        assert_eq!(
            configs[0].groups[0].tags[0].address.text(),
            "sql:order#[line=PL100100].p"
        );
        // One request for all lines, each with its own values.
        let set = |m: &mut crate::deploy::Model, text: &str, io: &str| {
            let kind = &mut m.devices[0].kind;
            if let DeviceKind::Sql(s) = kind {
                s.requests[0].text = text.into();
            }
            m.templates[0].attributes[0].io = Some(io.into());
        };
        let text = "SELECT p FROM o WHERE line = {me} AND batch = {me.Batch}";
        for (io, ok) in [
            ("sql:order@{name}#p", true),
            ("sql:order#p", false),
            ("sql:order@{name}#ok()", false),
        ] {
            let mut m = model.clone();
            set(&mut m, text, io);
            assert_eq!(crate::runtime::driver_configs(&m).is_ok(), ok, "{io}");
        }
        model.instances[0].parameters.insert("q".into(), "x".into());
        let e = crate::runtime::driver_configs(&model)
            .expect_err("unknown")
            .to_string();
        assert!(e.contains("`ERP` has no request `x`"), "{e}");
        model.templates[0].attributes[0].io = Some("rest:order#p".into());
        assert!(crate::runtime::driver_configs(&model).is_err());
    }
}
