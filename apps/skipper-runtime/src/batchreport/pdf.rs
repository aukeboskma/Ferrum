//! The batch report as PDF, in the language and time zone of the reader.

mod chart;
mod doc;

use super::gather::Curves;
use super::{Report, Run};
use chrono::{DateTime, TimeZone, Utc};
use doc::{Column, Doc, Info, BLACK, LEFT, MUTED, WIDTH};
use serde_json::Value;

/// Who made the report, when and on which node.
pub struct Made {
    pub by: String,
    pub at: DateTime<Utc>,
    pub zone: chrono_tz::Tz,
    pub node: String,
}

/// Texts below `batch` in the catalogue, and how to write times and numbers.
pub struct Texts {
    lang: String,
    texts: Value,
    pub zone: chrono_tz::Tz,
    decimal: &'static str,
}

impl Texts {
    pub fn new(lang: &str, catalogue: &Value, zone: chrono_tz::Tz) -> Texts {
        // The languages of Europe with a decimal comma; the others have a point.
        const COMMA: &str = "bg ca cs da de el es et fi fr hr hu is it lt lv mk nb nl nn no pl pt ro ru sk sl sq sr sv tr uk";
        let base = lang.split('-').next().unwrap_or_default();
        Texts {
            lang: lang.to_string(),
            texts: catalogue["batch"].clone(),
            zone,
            decimal: if COMMA.split(' ').any(|l| l == base) {
                ","
            } else {
                "."
            },
        }
    }

    fn find(&self, key: &str) -> Option<&str> {
        key.split('.')
            .try_fold(&self.texts, |v, k| v.get(k))?
            .as_str()
    }

    pub fn get(&self, key: &str) -> String {
        self.find(key)
            .map_or_else(|| format!("batch.{key}"), Into::into)
    }

    pub fn with(&self, key: &str, params: &[(&str, &str)]) -> String {
        params
            .iter()
            .fold(self.get(key), |s, (k, v)| s.replace(&format!("{{{k}}}"), v))
    }

    /// `2027-01-04 06:15:00`: the same in every language, and it sorts.
    pub fn time(&self, ms: i64) -> String {
        match self.zone.timestamp_millis_opt(ms).single() {
            Some(t) => t.format("%Y-%m-%d %H:%M:%S").to_string(),
            None => String::new(),
        }
    }

    fn maybe_time(&self, ms: Option<i64>) -> String {
        ms.map(|t| self.time(t)).unwrap_or_default()
    }

    pub fn number(&self, v: f64) -> String {
        let digits = match v.abs() {
            a if a >= 100.0 => 1,
            a if a >= 10.0 => 2,
            _ => 3,
        };
        let s = format!("{v:.digits$}");
        s.trim_end_matches('0')
            .trim_end_matches('.')
            .replace('.', self.decimal)
    }

    /// A value from the audit trail.
    fn value(&self, v: Option<&Value>) -> String {
        match v {
            None | Some(Value::Null) => "–".into(),
            Some(Value::Bool(b)) => self.get(if *b { "on" } else { "off" }),
            Some(Value::Number(n)) => match n.as_f64() {
                Some(f) if n.is_f64() => self.number(f),
                _ => n.to_string(),
            },
            Some(Value::String(s)) => s.clone(),
            Some(other) => other.to_string(),
        }
    }
}

/// `1:02:03`; more than a day stays in hours.
fn duration(ms: i64) -> String {
    let s = ms.max(0) / 1000;
    format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

/// Time that the batch was held; holds do not overlap.
fn held(r: &Report) -> i64 {
    r.holds
        .iter()
        .map(|h| h.end.unwrap_or(r.to) - h.start)
        .sum()
}

pub fn render(r: &Report, curves: &Curves, t: &Texts, made: &Made) -> Result<Vec<u8>, String> {
    let doc = lay_out(r, curves, t)?;
    let title = t.with(
        "pdf_title",
        &[("batch", &r.run.batch_id), ("unit", &r.run.unit)],
    );
    let info = Info {
        title: title.clone(),
        language: t.lang.clone(),
        made: made.at,
    };
    let zone = made.zone.to_string();
    let who = t.with(
        "made",
        &[
            ("time", &t.time(made.at.timestamp_millis())),
            ("zone", &zone),
            ("user", &made.by),
            ("node", &made.node),
        ],
    );
    doc.finish(info, |page, pages| {
        let page = t.with(
            "page",
            &[("page", &page.to_string()), ("pages", &pages.to_string())],
        );
        (format!("{title}  ·  {who}"), page)
    })
}

fn lay_out(r: &Report, curves: &Curves, t: &Texts) -> Result<Doc, String> {
    let mut d = Doc::new()?;
    d.paragraph(&t.get("title"), 9.0, false, MUTED);
    d.paragraph(
        &t.with("heading", &[("batch", &r.run.batch_id)]),
        18.0,
        true,
        BLACK,
    );
    let unit = [r.run.unit.as_str(), r.unit_description.as_str()];
    let unit: Vec<&str> = unit.into_iter().filter(|s| !s.is_empty()).collect();
    d.paragraph(&unit.join(" · "), 11.0, false, BLACK);
    d.y += 8.0;
    summary(&mut d, r, t);
    let mut remarks: Vec<String> = Vec::new();
    match r.run.status {
        "running" => remarks.push(t.with("still_running", &[("time", &t.time(r.to))])),
        "no_end" => remarks.push(t.get("no_end")),
        _ => {}
    }
    remarks.extend(r.warnings.iter().map(|w| t.get(&format!("warn.{w}"))));
    for text in remarks {
        d.y += 4.0;
        d.paragraph(&text, 9.0, true, [150, 60, 20]);
    }

    steps(&mut d, r, t);
    d.heading(&t.get("trends"), chart::HEIGHT.min(160.0));
    if r.charts.is_empty() {
        none(&mut d, t, "no_trends");
    }
    for c in &r.charts {
        chart::draw(&mut d, t, r, c, curves);
    }
    alarms(&mut d, r, t);
    actions(&mut d, r, t);
    notes(&mut d, r, t);
    if !r.same_work.is_empty() {
        same_work(&mut d, r, t);
    }
    Ok(d)
}

fn none(d: &mut Doc, t: &Texts, key: &str) {
    d.paragraph(&t.get(key), 9.0, false, MUTED);
}

/// Name and value in two columns.
fn summary(d: &mut Doc, r: &Report, t: &Texts) {
    let run = &r.run;
    let recipe = match (&run.recipe, &run.recipe_version) {
        (Some(a), Some(b)) => Some(format!("{a} ({b})")),
        (a, _) => a.clone(),
    };
    let or_dash = |v: Option<String>| v.filter(|v| !v.is_empty()).unwrap_or_else(|| "–".into());
    let items = [
        ("work_id", or_dash(run.work_id.clone())),
        ("start", t.time(run.start)),
        ("product", or_dash(run.product.clone())),
        ("end", or_dash(run.end.map(|e| t.time(e)))),
        ("recipe", or_dash(recipe)),
        ("duration", duration(r.to - run.start)),
        ("status", t.get(&format!("state.{}", run.status))),
        ("held", duration(held(r))),
    ];
    let rows: Vec<Vec<String>> = items
        .chunks(2)
        .map(|pair| {
            pair.iter()
                .flat_map(|(k, v)| [t.get(k), v.clone()])
                .collect()
        })
        .collect();
    let half = WIDTH / 2.0;
    for row in rows {
        let y = d.y + 10.0;
        for (i, text) in row.iter().enumerate() {
            let x = LEFT + (i / 2) as f32 * half + if i % 2 == 1 { 80.0 } else { 0.0 };
            // A name longer than its column would run into the next one.
            let mut text = text.clone();
            while i % 2 == 1 && d.width(&text, 9.0, true) > half - 84.0 {
                text.pop();
            }
            let color = if i % 2 == 1 { BLACK } else { MUTED };
            d.text(x, y, 9.0, i % 2 == 1, color, &text);
        }
        d.y += 14.0;
    }
}

fn steps(d: &mut Doc, r: &Report, t: &Texts) {
    d.heading(&t.get("steps"), 40.0);
    if r.steps.is_empty() {
        return none(d, t, "no_steps");
    }
    let phases = r.steps.iter().any(|s| s.phase.is_some());
    let text = WIDTH - 40.0 - 95.0 - 95.0 - 55.0;
    let mut columns = vec![Column::new(t.get("step"), 40.0).right()];
    columns.push(Column::new(
        t.get("text"),
        if phases { text - 90.0 } else { text },
    ));
    if phases {
        columns.push(Column::new(t.get("phase"), 90.0));
    }
    columns.push(Column::new(t.get("start"), 95.0));
    columns.push(Column::new(t.get("end"), 95.0));
    columns.push(Column::new(t.get("duration"), 55.0).right());
    let rows: Vec<Vec<String>> = r
        .steps
        .iter()
        .map(|s| {
            let no = s.span.step_no.map(|n| n.to_string());
            let mut row = vec![
                no.unwrap_or_else(|| s.span.element.clone()),
                s.text.clone().unwrap_or_default(),
            ];
            if phases {
                row.push(s.phase.clone().unwrap_or_default());
            }
            row.push(t.time(s.span.start));
            row.push(t.maybe_time(s.span.end));
            row.push(duration(s.span.end.unwrap_or(r.to) - s.span.start));
            row
        })
        .collect();
    d.table(&columns, &rows);
    if !r.holds.is_empty() {
        d.heading(&t.get("holds"), 40.0);
        let columns = [
            Column::new(t.get("start"), 95.0),
            Column::new(t.get("end"), 95.0),
            Column::new(t.get("duration"), 55.0).right(),
        ];
        let rows: Vec<Vec<String>> = r
            .holds
            .iter()
            .map(|h| {
                vec![
                    t.time(h.start),
                    t.maybe_time(h.end),
                    duration(h.end.unwrap_or(r.to) - h.start),
                ]
            })
            .collect();
        d.table(&columns, &rows);
    }
}

/// Section title with the number of rows; the number is left out when the list is missing.
fn counted(t: &Texts, key: &str, count: usize) -> String {
    format!("{} ({count})", t.get(key))
}

fn alarms(d: &mut Doc, r: &Report, t: &Texts) {
    if r.warnings.contains(&"alarms") {
        d.heading(&t.get("alarms"), 20.0);
        return none(d, t, "warn.alarms");
    }
    d.heading(&counted(t, "alarms", r.alarms.len()), 40.0);
    if r.alarms.is_empty() {
        return none(d, t, "no_alarms");
    }
    let columns = [
        Column::new(t.get("prio"), 28.0).right(),
        Column::new(t.get("tag"), 100.0),
        Column::new(t.get("message"), WIDTH - 28.0 - 100.0 - 4.0 * 62.0),
        Column::new(t.get("raised"), 62.0),
        Column::new(t.get("cleared"), 62.0),
        Column::new(t.get("acked"), 62.0),
        Column::new(t.get("acked_by"), 62.0),
    ];
    let rows: Vec<Vec<String>> = r
        .alarms
        .iter()
        .map(|a| {
            vec![
                a.priority.to_string(),
                a.tag.clone(),
                if a.message.is_empty() {
                    a.alarm.clone()
                } else {
                    a.message.clone()
                },
                t.time(a.raised),
                t.maybe_time(a.cleared),
                t.maybe_time(a.acked),
                a.acked_by.clone().unwrap_or_default(),
            ]
        })
        .collect();
    d.table(&columns, &rows);
}

fn actions(d: &mut Doc, r: &Report, t: &Texts) {
    if r.warnings.contains(&"actions") {
        d.heading(&t.get("actions"), 20.0);
        return none(d, t, "warn.actions");
    }
    d.heading(&counted(t, "actions", r.actions.len()), 40.0);
    if r.actions.is_empty() {
        return none(d, t, "no_actions");
    }
    let columns = [
        Column::new(t.get("time"), 62.0),
        Column::new(t.get("user"), 65.0),
        Column::new(t.get("tag"), 110.0),
        Column::new(t.get("action_what"), 128.0),
        Column::new(t.get("comment"), WIDTH - 62.0 - 65.0 - 110.0 - 128.0),
    ];
    let rows: Vec<Vec<String>> = r
        .actions
        .iter()
        .map(|a| {
            let what = if a.action == "write" {
                let unit = a.unit.as_deref().unwrap_or_default();
                let (old, new) = (t.value(a.old.as_ref()), t.value(a.new.as_ref()));
                format!("{old} → {new} {unit}").trim_end().to_string()
            } else {
                t.find(&format!("action.{}", a.action))
                    .unwrap_or(&a.action)
                    .to_string()
            };
            let failed = a.failed.as_ref().map(|f| t.with("failed", &[("why", f)]));
            let second = a.second.as_ref();
            let who = second.map_or_else(|| a.user.clone(), |s| format!("{} + {s}", a.user));
            let remark: Vec<String> = [a.comment.clone(), failed].into_iter().flatten().collect();
            vec![t.time(a.t), who, a.tag.clone(), what, remark.join("\n")]
        })
        .collect();
    d.table(&columns, &rows);
}

fn notes(d: &mut Doc, r: &Report, t: &Texts) {
    if r.notes.is_empty() {
        return;
    }
    d.heading(&counted(t, "notes", r.notes.len()), 40.0);
    let columns = [
        Column::new(t.get("time"), 95.0),
        Column::new(t.get("user"), 65.0),
        Column::new(t.get("tag"), 110.0),
        Column::new(t.get("note"), WIDTH - 95.0 - 65.0 - 110.0),
    ];
    let rows: Vec<Vec<String>> = r
        .notes
        .iter()
        .map(|n| {
            let time = [Some(n.t), n.end].into_iter().flatten().map(|x| t.time(x));
            vec![
                time.collect::<Vec<_>>().join(" – "),
                n.user.clone(),
                n.tag.clone().unwrap_or_default(),
                n.text.clone(),
            ]
        })
        .collect();
    d.table(&columns, &rows);
}

fn same_work(d: &mut Doc, r: &Report, t: &Texts) {
    let work = r.run.work_id.as_deref().unwrap_or_default();
    d.heading(&t.with("same_work", &[("work", work)]), 40.0);
    let columns = [
        Column::new(t.get("unit"), 95.0),
        Column::new(t.get("batch"), 85.0),
        Column::new(t.get("product"), WIDTH - 95.0 - 85.0 - 2.0 * 95.0 - 60.0),
        Column::new(t.get("start"), 95.0),
        Column::new(t.get("end"), 95.0),
        Column::new(t.get("status"), 60.0),
    ];
    let row = |b: &Run| {
        vec![
            b.unit.clone(),
            b.batch_id.clone(),
            b.product.clone().unwrap_or_default(),
            t.time(b.start),
            t.maybe_time(b.end),
            t.get(&format!("state.{}", b.status)),
        ]
    };
    d.table(&columns, &r.same_work.iter().map(row).collect::<Vec<_>>());
}

#[cfg(test)]
mod tests;
