//! What differs between two versions of a visual, and what a visual needs.

use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// Most names in one list of the summary.
const MOST: usize = 200;

#[derive(Debug, Default, PartialEq, Serialize)]
pub struct Changes {
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub changed: Vec<String>,
    /// Something of the visual itself, such as its size or title.
    pub settings: bool,
}

/// Lists in a document whose entries somebody recognises on the screen.
const PARTS: &[&str] = &[
    "layers", "elements", "shapes", "areas", "header", "sections",
];

fn list<'a>(doc: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    doc.get(key).and_then(Value::as_array).into_iter().flatten()
}

fn parts(doc: &Value) -> BTreeMap<&str, &Value> {
    PARTS
        .iter()
        .flat_map(|key| list(doc, key))
        .flat_map(|p| std::iter::once(p).chain(list(p, "controls")))
        .filter_map(|p| Some((p.get("id")?.as_str()?, p)))
        .collect()
}

/// What to call a part: its object, else what it shows.
fn label(id: &str, part: &Value) -> String {
    let keys = [
        "object", "tag", "text", "label", "name", "title", "attr", "type",
    ];
    keys.iter()
        .filter_map(|k| part.get(k)?.as_str())
        .map(str::trim)
        .find(|s| !s.is_empty() && !s.starts_with('{'))
        .unwrap_or(id)
        .chars()
        .take(80)
        .collect()
}

fn names<'a>(found: impl Iterator<Item = (&'a str, &'a Value)>) -> Vec<String> {
    let all: BTreeSet<String> = found.map(|(id, p)| label(id, p)).collect();
    all.into_iter().take(MOST).collect()
}

/// `old` is `None` for a visual that operators do not have yet.
pub fn between(old: Option<&Value>, new: &Value) -> Changes {
    let Some(old) = old else {
        return Changes {
            added: names(parts(new).into_iter()),
            ..Changes::default()
        };
    };
    let (a, b) = (parts(old), parts(new));
    let rest = |doc: &Value| {
        let mut doc = doc.clone();
        if let Some(m) = doc.as_object_mut() {
            m.retain(|k, _| !PARTS.contains(&k.as_str()));
        }
        doc
    };
    Changes {
        added: names(
            b.iter()
                .filter(|(id, _)| !a.contains_key(*id))
                .map(|(i, p)| (*i, *p)),
        ),
        removed: names(
            a.iter()
                .filter(|(id, _)| !b.contains_key(*id))
                .map(|(i, p)| (*i, *p)),
        ),
        changed: names(
            b.iter()
                .filter(|(id, p)| a.get(*id).is_some_and(|o| o != *p))
                .map(|(i, p)| (*i, *p)),
        ),
        settings: rest(old) != rest(new),
    }
}

/// What a visual refers to.
#[derive(Debug, Default, PartialEq)]
pub struct Needs {
    /// Kind and name of other visuals.
    pub visuals: BTreeSet<(&'static str, String)>,
    pub objects: BTreeSet<String>,
    pub tags: BTreeSet<String>,
}

pub fn needs(doc: &Value) -> Needs {
    let mut out = Needs::default();
    walk(doc, &mut out);
    out
}

fn walk(v: &Value, out: &mut Needs) {
    match v {
        Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
        Value::Object(m) => {
            for (key, x) in m {
                // Names with a parameter are only known when the visual is shown.
                let Some(s) = x.as_str().map(str::trim) else {
                    walk(x, out);
                    continue;
                };
                if s.is_empty() || s.contains('{') {
                    continue;
                }
                match key.as_str() {
                    "symbol" => drop(out.visuals.insert(("symbol", s.into()))),
                    "faceplate" => drop(out.visuals.insert(("faceplate", s.into()))),
                    "target" | "display" => drop(out.visuals.insert(("display", s.into()))),
                    "object" => drop(out.objects.insert(s.into())),
                    "tag" | "flowTag" if s.contains('.') => drop(out.tags.insert(s.into())),
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_change_is_told_by_object() {
        let old = json!({ "title": "A", "elements": [
            { "id": "1", "type": "symbol", "object": "YV100101", "x": 1 },
            { "id": "2", "type": "text", "text": "Hal 1" },
            { "id": "3", "type": "rect" }
        ]});
        let new = json!({ "title": "A", "elements": [
            { "id": "1", "type": "symbol", "object": "YV100101", "x": 2 },
            { "id": "3", "type": "rect" },
            { "id": "4", "type": "value", "tag": "TT100101.PV" }
        ]});
        let c = between(Some(&old), &new);
        assert_eq!(c.added, ["TT100101.PV"]);
        assert_eq!(c.removed, ["Hal 1"]);
        assert_eq!(c.changed, ["YV100101"]);
        assert!(!c.settings);
        assert!(between(Some(&old), &json!({ "title": "B", "elements": [] })).settings);
        assert_eq!(between(None, &old).added.len(), 3);
    }

    #[test]
    fn controls_of_a_faceplate_are_parts() {
        let doc = |unit: &str| json!({ "sections": [{ "title": "T", "controls": [{ "id": "c", "type": "value", "attr": "PV", "unit": unit }] }] });
        assert_eq!(between(Some(&doc("C")), &doc("K")).changed, ["PV"]);
    }

    #[test]
    fn finds_what_a_visual_needs() {
        let n = needs(&json!({ "elements": [
            { "symbol": "Klep", "object": "YV100101", "action": { "type": "popup", "target": "Detail" } },
            { "tag": "TT100101.PV", "faceplate": "{object}" }
        ]}));
        assert!(n.visuals.contains(&("symbol", "Klep".into())));
        assert!(n.visuals.contains(&("display", "Detail".into())));
        assert_eq!(n.visuals.len(), 2);
        assert!(n.objects.contains("YV100101") && n.tags.contains("TT100101.PV"));
    }
}
