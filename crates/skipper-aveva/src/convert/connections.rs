//! Objects in the dump that are connections, not equipment.
//!
//! - **DI objects** (`$DDESuiteLinkClient`, `$OPCClient`, a redundant DI object with a
//!   primary and a backup source): recognised by their scan group list. They become a
//!   Skipper PLC with the scan rates of their groups, not a template.
//! - **SQL data objects** (`$SQLData`): the object writes its attributes into a table of
//!   a Microsoft SQL Server database. The connection settings are left out of the
//!   template; the report gives the table, its columns and an `INSERT` statement to
//!   paste into a Skipper database request. The login (user name and the encrypted
//!   password) is never copied.

use super::*;

/// Columns of a DI object; any one of them marks the block as DI objects.
const DI_MARKERS: [&str; 3] = ["ScanGroupList", "DISourcePrimary", "DISourceBackup"];

/// Attributes of the SQL data primitive itself (connection and table settings).
const SQL_PROPS: [&str; 28] = [
    "DBName",
    "DBTableName",
    "DBServerName",
    "TableDef",
    "DBWriteTimeout",
    "AttrWriteInhibitDelay",
    "UserPassword",
    "UserName",
    "QueryColumnName",
    "QueryColumnValue",
    "QueryStringEnable",
    "QueryFilter",
    "IdentityColumnName",
    "Domain",
    "AuthenticationMode",
    "TempToDBQualityIgnore",
    "TempToAttrQualityIgnore",
    "AttrToDBQualityIgnore",
    "DBAutoConnect",
    "DBReadOnly",
    "AutoUpdateSelection",
    "EnableDCMDiagnostics",
    "UseDatabaseView",
    "DatabaseConnectionTimeout",
    "MaxConnections",
    "CommandTimeout",
    "MaxRecords",
    "DCMDiagnostics",
];

/// Commands of the SQL data object that scripts set.
const SQL_APPEND: &str = "TempToDBAppendCmd";
const SQL_OTHER: [&str; 4] = [
    "TempToDBUpdateCmd",
    "TempToDBDeleteCmd",
    "DBToTempCmd",
    "SelectCmd",
];

/// A table that an SQL data object writes to.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct SqlTable {
    /// Skipper object.
    pub object: String,
    pub database: String,
    pub table: String,
    /// Server as named in AVEVA (enter its address in Skipper).
    pub server: String,
    /// `SQL Server Authentication` or `Windows Authentication`; the login itself is not copied.
    pub authentication: String,
    /// Table column -> attribute of the object.
    pub columns: Vec<(String, String)>,
    /// Statement for a Skipper database request.
    pub statement: String,
    /// Scripts that append a row (`TempToDBAppendCmd`).
    pub appended_by: Vec<String>,
    /// Other table commands the scripts use (read, update, delete): not converted.
    pub other_commands: Vec<String>,
}

pub fn is_di(sec: &Section) -> bool {
    DI_MARKERS.iter().any(|m| sec.col(m).is_some())
}

pub fn is_sql(sec: &Section) -> bool {
    sec.col("TableDef").is_some() && sec.col("DBTableName").is_some()
}

/// A column of the SQL data primitive (`UserPassword`, `DCMDiagnostics.QueryPeriod`).
pub fn is_sql_column(name: &str) -> bool {
    let top = name.split('.').next().unwrap_or(name);
    SQL_PROPS.iter().any(|p| p.eq_ignore_ascii_case(top))
}

/// The dump writes line breaks in scripts as `\n` (and tabs as `\t`) when the field
/// holds no real line break.
pub fn script_text(text: &str) -> String {
    if text.contains('\n') || !text.contains("\\n") {
        return text.to_string();
    }
    text.replace("\\r\\n", "\n")
        .replace("\\n", "\n")
        .replace("\\t", "\t")
        .lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
        .trim_end()
        .to_string()
}

/// A DI object found as an object in the dump.
#[derive(Debug, Clone, Default)]
pub struct DiDef {
    pub primary: Option<String>,
    pub backup: Option<String>,
    /// Scan group -> update rate in ms (when the dump has it).
    pub groups: Vec<(String, Option<u64>)>,
}

/// DI objects in the dump, by AVEVA name.
pub fn di_objects(dump: &Dump, opts: &Options) -> BTreeMap<String, DiDef> {
    let mut out = BTreeMap::new();
    for sec in dump.sections.iter().filter(|s| is_di(s)) {
        if opts.skip.contains(&sec.template) {
            continue;
        }
        let (i_tag, i_list) = (sec.col("Tagname"), sec.col("ScanGroupList"));
        for row in &sec.rows {
            let name = row.get(i_tag);
            if name.is_empty() {
                continue;
            }
            let src = |c: &str| {
                let v = row.get(sec.col(c));
                (!v.is_empty() && !v.eq_ignore_ascii_case("No Data")).then(|| v.to_string())
            };
            let mut def = DiDef {
                primary: src("DISourcePrimary"),
                backup: src("DISourceBackup"),
                groups: Vec::new(),
            };
            let list = row.get(i_list);
            for g in list.split(',').map(str::trim).filter(|g| !g.is_empty()) {
                let rate = row
                    .get(
                        sec.col(&format!("{g}.UpdateRateCmd"))
                            .or_else(|| sec.col(&format!("{g}.UpdateInterval"))),
                    )
                    .parse::<u64>()
                    .ok()
                    .filter(|r| *r > 0);
                def.groups.push((g.to_string(), rate));
            }
            out.insert(name.to_string(), def);
        }
    }
    out
}

/// One spelling per scan group of a DI object: AVEVA ignores case (`stat` and `Stat` are
/// the same group), Skipper does not. The DI object's own list wins, then the first seen.
#[derive(Default)]
pub struct GroupNames(HashMap<(String, String), String>);

impl GroupNames {
    pub fn new(dump: &Dump, defs: &BTreeMap<String, DiDef>) -> Self {
        let mut s = Self::default();
        for (di, d) in defs {
            for (g, _) in &d.groups {
                s.0.entry(key(di, g)).or_insert_with(|| g.clone());
            }
        }
        // Otherwise the spelling most I/O uses.
        let mut count: BTreeMap<(String, String), BTreeMap<String, usize>> = BTreeMap::new();
        for sec in &dump.sections {
            for (i, c) in sec.columns.iter().enumerate() {
                let lc = c.to_ascii_lowercase();
                if !lc.ends_with("inputsource") && !lc.ends_with("outputdest") {
                    continue;
                }
                for row in &sec.rows {
                    if let Source::Io(io) = item::parse_source(row.get(Some(i))) {
                        if let (Some(d), Some(g)) = (io.di_object, io.scan_group) {
                            *count.entry(key(&d, &g)).or_default().entry(g).or_default() += 1;
                        }
                    }
                }
            }
        }
        for (k, spellings) in count {
            if let Some((g, _)) = spellings
                .into_iter()
                .max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0)))
            {
                s.0.entry(k).or_insert(g);
            }
        }
        s
    }

    pub fn canonical(&mut self, di: &str, group: &mut Option<String>) {
        if let Some(g) = group.as_mut() {
            *g = self
                .0
                .entry(key(di, g))
                .or_insert_with(|| g.clone())
                .clone();
        }
    }
}

fn key(di: &str, g: &str) -> (String, String) {
    (di.to_ascii_lowercase(), g.to_ascii_lowercase())
}

/// Adds the DI objects of the dump to those the I/O refers to.
pub fn merge_di(
    di: &mut BTreeMap<String, DiObject>,
    defs: &BTreeMap<String, DiDef>,
    opts: &Options,
) {
    for (name, d) in defs {
        let e = di.entry(name.clone()).or_insert_with(|| DiObject {
            name: name.clone(),
            device: opts
                .devices
                .get(name)
                .map(|m| m.name.clone())
                .unwrap_or_else(|| clean_name(name)),
            ..Default::default()
        });
        e.in_dump = true;
        e.primary = d.primary.clone();
        e.backup = d.backup.clone();
        for (g, rate) in &d.groups {
            if !e.scan_groups.iter().any(|x| x.eq_ignore_ascii_case(g)) {
                e.scan_groups.push(g.clone());
            }
            if let Some(r) = rate {
                e.scan_rates.insert(g.clone(), *r);
            }
        }
    }
}

/// Tables written by the SQL data objects in the dump.
pub fn sql_tables(dump: &Dump, names: &HashMap<String, String>, opts: &Options) -> Vec<SqlTable> {
    let mut out = Vec::new();
    for sec in dump.sections.iter().filter(|s| is_sql(s)) {
        if opts.skip.contains(&sec.template) {
            continue;
        }
        let scripts: Vec<(&str, usize)> = sec
            .columns
            .iter()
            .enumerate()
            .filter_map(|(i, c)| {
                let (n, p) = c.rsplit_once('.')?;
                p.eq_ignore_ascii_case("ExecuteText").then_some((n, i))
            })
            .collect();
        for row in &sec.rows {
            let tag = row.get(sec.col("Tagname"));
            if tag.is_empty() {
                continue;
            }
            let def = row.get(sec.col("TableDef"));
            let mut t = SqlTable {
                object: names.get(tag).cloned().unwrap_or_else(|| clean_name(tag)),
                database: row.get(sec.col("DBName")).to_string(),
                table: row.get(sec.col("DBTableName")).to_string(),
                server: row.get(sec.col("DBServerName")).to_string(),
                authentication: row.get(sec.col("AuthenticationMode")).to_string(),
                columns: table_columns(def),
                ..Default::default()
            };
            if t.table.is_empty() {
                t.table = xml_attr(def, "tablename").unwrap_or_default();
            }
            for (n, i) in &scripts {
                let text = row.get(Some(*i));
                if text.contains(SQL_APPEND) {
                    t.appended_by.push(n.to_string());
                }
                for c in SQL_OTHER {
                    if text.contains(c) && !t.other_commands.iter().any(|x| x == c) {
                        t.other_commands.push(c.to_string());
                    }
                }
            }
            t.statement = insert_statement(&t.table, &t.columns);
            out.push(t);
        }
    }
    out
}

/// `<FIELD fieldname="Level" tag="Me.Level" .../>`: columns filled from an attribute.
fn table_columns(def: &str) -> Vec<(String, String)> {
    def.split("<FIELD")
        .skip(1)
        .filter_map(|f| {
            let f = f.split("/>").next().unwrap_or(f);
            let col = xml_attr(f, "fieldname")?;
            let tag = xml_attr(f, "tag")?;
            let attr = tag
                .strip_prefix("Me.")
                .or_else(|| tag.strip_prefix("me."))
                .or_else(|| tag.strip_prefix("ME."))?;
            Some((col, clean_name(&attr.replace('.', "_"))))
        })
        .collect()
}

fn xml_attr(s: &str, name: &str) -> Option<String> {
    let start = s.find(&format!("{name}=\""))? + name.len() + 2;
    let end = s[start..].find('"')? + start;
    Some(s[start..end].to_string())
}

fn insert_statement(table: &str, cols: &[(String, String)]) -> String {
    if table.is_empty() || cols.is_empty() {
        return String::new();
    }
    format!(
        "INSERT INTO {table} ({}) VALUES ({})",
        cols.iter()
            .map(|(c, _)| c.as_str())
            .collect::<Vec<_>>()
            .join(", "),
        cols.iter()
            .map(|(_, a)| format!("{{me.{a}}}"))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

#[cfg(test)]
mod t {
    use super::*;

    #[test]
    fn script_line_breaks() {
        assert_eq!(
            script_text("me.A = 1; \\n\\tme.B = 2;\\n"),
            "me.A = 1;\n\tme.B = 2;"
        );
        assert_eq!(
            script_text("me.A = 1;\nme.B = \"\\n\";"),
            "me.A = 1;\nme.B = \"\\n\";"
        );
    }

    #[test]
    fn columns_from_the_table_definition() {
        let def = r#"<TABLE servername="SRV1" database="Reports" tablename="dbo.Clean"> \n  <FIELD fieldname="ID" fieldtype="Not Supported" tag="---" primary="1" /> \n  <FIELD fieldname="Line" tag="Me.Line" /><FIELD fieldname="Temp" tag="Me.Temp" /></TABLE>"#;
        let cols = table_columns(def);
        assert_eq!(
            cols,
            vec![
                ("Line".to_string(), "Line".to_string()),
                ("Temp".to_string(), "Temp".to_string())
            ]
        );
        assert_eq!(
            insert_statement("dbo.Clean", &cols),
            "INSERT INTO dbo.Clean (Line, Temp) VALUES ({me.Line}, {me.Temp})"
        );
    }
}
