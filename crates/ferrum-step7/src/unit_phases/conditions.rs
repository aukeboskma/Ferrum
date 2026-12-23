//! Interlock and running-fault texts of standard phases, from the AWL source.
//!
//! A phase has two condition lists in the DB `<unit>_Cond`: `<phase>_IL` (interlocks) and
//! `<phase>_RF` (running faults). Each condition is a `_STD_CondType`: `Value` (true =
//! blocks) and `Text`, a number the operator screen has to translate. The program fills in
//! that number from the DB `"TextID"`, whose comments hold the text itself:
//!
//! ```text
//! EStat : INT  := 2;   //2 Incorrect equipment status
//! ```
//!
//! [`Conditions::scan`] reads which text belongs to which condition, in both ways the
//! programs do this (a call with `_1_TextID := "TextID".EStat ... Phase_IL := "X_Cond".Prod_IL`
//! and `L "TextID".EStat; T "X_Cond".Prod_IL.IL[1].Text`), and which lists belong to which
//! phase (the phase block gets both lists and the command `CMD := "X".Prod_C`).

use std::collections::{BTreeMap, HashMap};

use super::cip::Circuits;

/// Path of a condition list or command: `(DB name, member path)`.
pub type Path = (String, String);

#[derive(Debug, Clone, Default)]
pub struct Conditions {
    /// `TextID` member -> number and text.
    ids: HashMap<String, (i32, String)>,
    /// Condition list -> position (from 1) -> `TextID` member.
    slots: HashMap<Path, BTreeMap<u32, String>>,
    /// Phase command -> interlock list and running-fault list.
    phases: HashMap<Path, (Option<Path>, Option<Path>)>,
    /// CIP circuits, which are found in the same pass.
    pub(super) circuits: Circuits,
}

/// `"DB name".member.path` -> (DB name, member path).
pub(super) fn operand(s: &str) -> Option<Path> {
    let (db, path) = s.trim().strip_prefix('"')?.split_once("\".")?;
    let path = path.trim_end_matches([',', ';', ')', ' ']);
    (!path.is_empty()).then(|| (db.to_string(), path.replace('"', "")))
}

fn text_id(s: &str) -> Option<String> {
    operand(s).filter(|p| p.0 == "TextID").map(|p| p.1)
}

/// `Prod_IL.IL[3].Text` -> (`Prod_IL`, 3).
fn slot(path: &str) -> Option<(&str, u32)> {
    let rest = path.strip_suffix("].Text")?;
    let (list, n) = rest.rsplit_once('[')?;
    Some((list.rsplit_once('.')?.0, n.parse().ok()?))
}

impl Conditions {
    /// Add one AWL source.
    pub fn scan(&mut self, text: &str) {
        let mut in_ids = false;
        let mut loaded: Option<String> = None;
        let mut call: Option<Vec<(String, String)>> = None;
        for raw in text.lines() {
            let line = raw.trim();
            self.circuits.line(line);
            if line.starts_with("DATA_BLOCK") {
                in_ids = line == "DATA_BLOCK \"TextID\"";
                continue;
            }
            if in_ids {
                if line == "BEGIN" || line.starts_with("END_DATA_BLOCK") {
                    in_ids = false;
                } else {
                    self.id_line(line);
                }
                continue;
            }
            let code = line.split("//").next().unwrap_or("").trim();
            if let Some(args) = &mut call {
                if let Some((k, v)) = code.split_once(":=") {
                    args.push((k.trim().to_string(), v.trim().to_string()));
                }
                if code.ends_with(");") {
                    let args = call.take().unwrap_or_default();
                    self.call(&args);
                }
                continue;
            }
            if code.starts_with("CALL ") && code.ends_with('(') {
                call = Some(Vec::new());
            } else if let Some(x) = code.strip_prefix("L ") {
                loaded = text_id(x);
            } else if let Some(x) = code.strip_prefix("T ") {
                if let (Some(id), Some((db, path))) = (loaded.take(), operand(x)) {
                    if let Some((list, n)) = slot(&path) {
                        self.slots
                            .entry((db, list.to_string()))
                            .or_default()
                            .insert(n, id);
                    }
                }
            }
        }
    }

    /// `EStat : INT  := 2; //2 Incorrect equipment status`
    fn id_line(&mut self, line: &str) {
        let Some((decl, comment)) = line.split_once("//") else {
            return;
        };
        let Some((name, rest)) = decl.split_once(':') else {
            return;
        };
        let number = rest
            .split_once(":=")
            .and_then(|(_, v)| v.trim().trim_end_matches(';').trim().parse().ok())
            .unwrap_or(0);
        let text = comment
            .trim()
            .trim_start_matches(|c: char| c.is_ascii_digit() || c == '-')
            .trim();
        // 0 = no text, below 0 = not used.
        if number > 0 && !text.is_empty() {
            self.ids
                .insert(name.trim().to_string(), (number, text.to_string()));
        }
    }

    fn call(&mut self, args: &[(String, String)]) {
        self.circuits.call(args);
        let get = |k: &str| {
            args.iter()
                .find(|(a, _)| a == k)
                .and_then(|(_, v)| operand(v))
        };
        if let Some(list) = get("Phase_IL").or_else(|| get("Phase_RF")) {
            let slots = self.slots.entry(list).or_default();
            for (k, v) in args {
                let n = k
                    .strip_prefix('_')
                    .and_then(|k| k.strip_suffix("_TextID"))
                    .and_then(|n| n.parse().ok());
                if let (Some(n), Some(id)) = (n, text_id(v)) {
                    slots.insert(n, id);
                }
            }
        }
        if let Some(cmd) = get("CMD") {
            let lists = (get("Interlock"), get("RunningFault"));
            if lists.0.is_some() || lists.1.is_some() {
                self.phases.insert(cmd, lists);
            }
        }
    }

    /// Interlock list and running-fault list of the phase with this command member.
    pub fn of_phase(&self, db: &str, command: &str) -> (Option<&Path>, Option<&Path>) {
        self.phases
            .get(&(db.to_string(), command.to_string()))
            .map_or((None, None), |(i, r)| (i.as_ref(), r.as_ref()))
    }

    /// Position and text of every condition in use.
    pub fn texts(&self, list: &Path) -> Vec<(u32, &str)> {
        self.slots.get(list).map_or(Vec::new(), |s| {
            s.iter()
                .filter_map(|(n, id)| Some((*n, self.ids.get(id)?.1.as_str())))
                .collect()
        })
    }

    /// Every text with its number, in order of number.
    pub fn all_texts(&self) -> BTreeMap<i32, &str> {
        self.ids.values().map(|(n, t)| (*n, t.as_str())).collect()
    }
}
