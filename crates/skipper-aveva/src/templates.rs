//! Templates and scripts read from the Galaxy by the export tool (`tools/galaxy-export`).
//!
//! A Galaxy dump only holds instances, and AVEVA leaves out the code of a script that is
//! locked in a parent template. The export tool therefore also writes `templates.json`:
//! every template with its parent, toolset and scripts, read through GRAccess from the
//! template itself (where the code lives). Give that file to the import together with the
//! dump: scripts that the dump has without code are filled in from it.
//!
//! ```json
//! { "format": "skipper-galaxy-templates", "version": 1, "galaxy": "Demo",
//!   "templates": [ { "name": "$Valve", "derived_from": "$UserDefined", "toolset": "Lib",
//!     "instances": 12,
//!     "scripts": [ { "name": "Init", "trigger_type": "OnScan", "expression": "",
//!       "execute": "me.X = 1;", "declarations": "", "startup": "", "shutdown": "",
//!       "on_scan": "", "off_scan": "" } ] } ] }
//! ```

use serde::{Deserialize, Serialize};

/// What the export tool writes in `format`.
pub const FORMAT: &str = "skipper-galaxy-templates";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GalaxyTemplates {
    #[serde(default)]
    pub format: String,
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub galaxy: String,
    #[serde(default)]
    pub templates: Vec<TemplateInfo>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateInfo {
    /// AVEVA name, with `$` (`$Valve`, `$Unit.Phase` for a contained template).
    pub name: String,
    #[serde(default)]
    pub derived_from: String,
    #[serde(default)]
    pub toolset: String,
    /// Number of instances in the Galaxy (all of them, not only the exported ones).
    #[serde(default)]
    pub instances: usize,
    #[serde(default)]
    pub scripts: Vec<TemplateScript>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateScript {
    pub name: String,
    #[serde(default)]
    pub trigger_type: String,
    #[serde(default)]
    pub expression: String,
    #[serde(default)]
    pub declarations: String,
    #[serde(default)]
    pub execute: String,
    #[serde(default)]
    pub startup: String,
    #[serde(default)]
    pub shutdown: String,
    #[serde(default)]
    pub on_scan: String,
    #[serde(default)]
    pub off_scan: String,
}

impl TemplateScript {
    /// All code of the script, the parts AVEVA shows on separate tabs, in one text.
    pub fn text(&self) -> String {
        let parts = [
            ("Declarations", &self.declarations),
            ("Execute", &self.execute),
            ("Startup", &self.startup),
            ("OnScan", &self.on_scan),
            ("OffScan", &self.off_scan),
            ("Shutdown", &self.shutdown),
        ];
        let used: Vec<_> = parts.iter().filter(|(_, t)| !is_empty(t)).collect();
        match used.as_slice() {
            [] => String::new(),
            [(name, t)] if *name == "Execute" => t.trim_end().to_string(),
            _ => used
                .iter()
                .map(|(name, t)| format!("' --- {name} ---\n{}", t.trim_end()))
                .collect::<Vec<_>>()
                .join("\n\n"),
        }
    }

    pub fn trigger(&self) -> String {
        let e = if is_empty(&self.expression) {
            ""
        } else {
            self.expression.trim()
        };
        format!("{} {e}", self.trigger_type.trim())
            .trim()
            .to_string()
    }
}

/// GRAccess reads a value that was never set as `No Data`.
fn is_empty(s: &str) -> bool {
    let t = s.trim();
    t.is_empty() || t.eq_ignore_ascii_case("no data")
}

impl GalaxyTemplates {
    /// Whether a file is a templates file (JSON) rather than a dump.
    pub fn looks_like(bytes: &[u8]) -> bool {
        let text = crate::dump::decode(bytes);
        let t = text.trim_start();
        t.starts_with('{') && t.contains(FORMAT)
    }

    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        let text = crate::dump::decode(bytes);
        let t: Self = serde_json::from_str(text.trim_start_matches('\u{feff}'))
            .map_err(|e| format!("templates file: {e}"))?;
        if t.format != FORMAT {
            return Err(format!(
                "templates file: format is `{}`, expected `{FORMAT}`",
                t.format
            ));
        }
        Ok(t)
    }

    pub fn find(&self, template: &str) -> Option<&TemplateInfo> {
        self.templates
            .iter()
            .find(|t| t.name.eq_ignore_ascii_case(template))
    }

    /// A script of a template, looking up the parents too.
    pub fn script(&self, template: &str, script: &str) -> Option<&TemplateScript> {
        let mut name = template.to_string();
        for _ in 0..32 {
            let t = self.find(&name)?;
            if let Some(s) = t
                .scripts
                .iter()
                .find(|s| s.name.eq_ignore_ascii_case(script) && !s.text().is_empty())
            {
                return Some(s);
            }
            if t.derived_from.is_empty() {
                return None;
            }
            name = t.derived_from.clone();
        }
        None
    }

    /// Own templates (derived from `$UserDefined`) without instances: the dump cannot
    /// rebuild them. AVEVA's own base templates (`$AppEngine`, `$Area`, ...) are left out.
    pub fn without_instances(&self) -> Vec<String> {
        self.templates
            .iter()
            .filter(|t| t.instances == 0 && self.is_user_template(t))
            .map(|t| t.name.clone())
            .collect()
    }

    fn is_user_template(&self, t: &TemplateInfo) -> bool {
        let mut parent = t.derived_from.clone();
        for _ in 0..32 {
            if parent.eq_ignore_ascii_case("$UserDefined") {
                return true;
            }
            match self.find(&parent) {
                Some(p) if !p.derived_from.is_empty() => parent = p.derived_from.clone(),
                _ => return false,
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> GalaxyTemplates {
        let json = r#"{ "format": "skipper-galaxy-templates", "version": 1, "galaxy": "Demo",
          "templates": [
            { "name": "$AppEngine", "derived_from": "", "instances": 0 },
            { "name": "$Base", "derived_from": "$UserDefined", "instances": 0,
              "scripts": [ { "name": "Init", "trigger_type": "OnScan", "execute": "me.A = 1;",
                             "declarations": "No Data" } ] },
            { "name": "$Valve", "derived_from": "$Base", "toolset": "Lib", "instances": 3,
              "scripts": [ { "name": "Init", "execute": "No Data" },
                           { "name": "Count", "trigger_type": "WhileTrue", "expression": "me.Run",
                             "declarations": "dim n as integer;", "execute": "n = n + 1;" } ] }
          ] }"#;
        GalaxyTemplates::parse(json.as_bytes()).unwrap_or_else(|e| panic!("{e}"))
    }

    #[test]
    fn scripts_from_the_template_or_its_parents() {
        let t = sample();
        // Locked in the parent: the child has no code, the parent has.
        let init = t.script("$Valve", "init").expect("Init");
        assert_eq!(init.text(), "me.A = 1;");
        assert_eq!(init.trigger(), "OnScan");
        let count = t.script("$VALVE", "Count").expect("Count");
        assert_eq!(count.trigger(), "WhileTrue me.Run");
        assert_eq!(
            count.text(),
            "' --- Declarations ---\ndim n as integer;\n\n' --- Execute ---\nn = n + 1;"
        );
        assert!(t.script("$Valve", "Missing").is_none());
        assert!(t.script("$Other", "Init").is_none());
        assert_eq!(t.without_instances(), vec!["$Base".to_string()]);
    }

    /// The export tool runs against a production galaxy: it may only read. Calls that check
    /// out, change, deploy or move objects must never appear in it.
    #[test]
    fn export_tool_only_reads() {
        let source = include_str!("../../../tools/galaxy-export/GalaxyExport.cs");
        let code: String = source
            .lines()
            .map(|l| l.split("//").next().unwrap_or(""))
            .collect::<Vec<_>>()
            .join("\n");
        let forbidden = [
            ".CheckOut(",
            ".CheckIn(",
            ".UndoCheckOut(",
            ".Save(",
            ".Unload(",
            ".Deploy(",
            ".Undeploy(",
            ".Upload(",
            ".SetValue(",
            ".SetLocked(",
            ".AddUDA(",
            ".UpdateUDA(",
            ".DeleteUDA(",
            ".RenameUDA(",
            ".AddExtensionPrimitive(",
            ".DeleteExtensionPrimitive(",
            ".CreateInstance(",
            ".CreateTemplate(",
            ".DeleteObject",
            ".Delete(",
            ".ImportObjects(",
            ".Backup(",
            ".Put",
            ".Area =",
            ".Host =",
            ".Container =",
            ".ContainedName =",
            ".Tagname =",
            ".Description =",
            ".EngUnits =",
            "GetGalaxyConfiguration",
        ];
        for f in forbidden {
            assert!(!code.contains(f), "the export tool must not call `{f}`");
        }
        assert!(code.contains("ExportObjects(EExportType.exportAsCSV"));
    }

    #[test]
    fn recognises_the_file() {
        let json = br#"{"format":"skipper-galaxy-templates","templates":[]}"#;
        assert!(GalaxyTemplates::looks_like(json));
        assert!(!GalaxyTemplates::looks_like(
            b":TEMPLATE=$Valve\n:Tagname\n"
        ));
        assert!(GalaxyTemplates::parse(br#"{"format":"other"}"#).is_err());
    }
}
