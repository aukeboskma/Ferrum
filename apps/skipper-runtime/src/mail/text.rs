//! The text of a mail, in the language of the rule.

use super::periods::Period;
use super::watch::{Line, News};
use super::Rule;
use crate::i18n::Texts;
use chrono::{DateTime, Utc};

/// More lines than this do not help anybody who reads them on a phone.
const MAX_LINES: usize = 100;

pub struct Mail {
    pub subject: String,
    pub text: String,
    pub html: String,
}

fn message(t: &Texts, l: &Line) -> String {
    let own = l.messages.get(&t.lang).filter(|m| !m.is_empty());
    let m = own.unwrap_or(&l.message);
    if m.is_empty() { &l.key.1 } else { m }.to_string()
}

fn duration(t: &Texts, d: chrono::Duration) -> String {
    let (h, m, s) = (d.num_hours(), d.num_minutes() % 60, d.num_seconds() % 60);
    match (h, m) {
        (0, 0) => t.get("mail.lasted_s", &[("s", &s.to_string())]),
        (0, _) => t.get("mail.lasted_m", &[("m", &m.to_string())]),
        _ => t.get(
            "mail.lasted_h",
            &[("h", &h.to_string()), ("m", &m.to_string())],
        ),
    }
}

/// What the condition is, how long it was true and why.
fn period(t: &Texts, p: &Period) -> String {
    let key = if p.ended.is_some() {
        "mail.lasted"
    } else {
        "mail.lasts"
    };
    let mut parts = vec![t.get(key, &[("time", &duration(t, p.lasted()))])];
    let own = p.descriptions.get(&t.lang).filter(|d| !d.is_empty());
    let what = own.unwrap_or(&p.description);
    if !what.is_empty() {
        parts.insert(0, what.clone());
    }
    parts.push(match &p.reason {
        Some(r) => t.get("mail.reason", &[("reason", r)]),
        None => t.get("mail.no_reason", &[]),
    });
    if !p.comment.is_empty() {
        parts.push(p.comment.clone());
    }
    parts.join(", ")
}

pub(super) fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// On one line, and not too long for a subject.
pub(super) fn short(s: &str) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    match s.char_indices().nth(120) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s,
    }
}

/// `place`: name of the environment, when it is not the main one. `url`: address of the
/// screens for a link, or empty.
pub fn compose(
    t: &Texts,
    rule: &Rule,
    news: &News,
    zone: chrono_tz::Tz,
    place: Option<&str>,
    url: &str,
) -> Mail {
    let time = |ts: DateTime<Utc>| {
        ts.with_timezone(&zone)
            .format("%d-%m-%Y %H:%M:%S")
            .to_string()
    };
    // Title, rows of (time, priority, object, text).
    let mut parts: Vec<(String, Vec<[String; 4]>)> = Vec::new();
    for (key, list) in [("mail.new", &news.raised), ("mail.over", &news.cleared)] {
        let rows = list.iter().map(|l| {
            [
                time(l.ts),
                l.priority.to_string(),
                l.key.0.to_string(),
                message(t, l),
            ]
        });
        parts.push((t.get(key, &[]), rows.collect()));
    }
    for (key, over) in [("mail.period", false), ("mail.period_over", true)] {
        let rows = news.periods.iter().filter(|p| p.ended.is_some() == over);
        let rows = rows.map(|p| {
            let object = p.tag.strip_suffix(".Active").unwrap_or(&p.tag);
            [time(p.began), String::new(), object.into(), period(t, p)]
        });
        parts.push((t.get(key, &[]), rows.collect()));
    }
    let events = news.events.iter().map(|e| {
        let what = t.get(&format!("mail.event.{}", e.code), &[]);
        let what = if e.detail.is_empty() {
            what
        } else {
            format!("{what}: {}", e.detail)
        };
        [time(e.ts), String::new(), e.object.clone(), what]
    });
    parts.push((t.get("mail.system", &[]), events.collect()));
    parts.retain(|(_, rows)| !rows.is_empty());

    let total: usize = parts.iter().map(|(_, r)| r.len()).sum();
    let first = parts
        .first()
        .and_then(|(title, r)| Some((title, r.first()?)));
    let first = first.map_or(String::new(), |(title, r)| {
        format!("{title}: {}, {}", r[2], r[3])
    });
    let more = match total {
        0 | 1 => String::new(),
        n => format!(" {}", t.get("mail.more", &[("n", &(n - 1).to_string())])),
    };
    let place = place
        .map(|p| format!("[{}] ", short(p)))
        .unwrap_or_default();
    let subject = format!("{place}{}{more}", short(&first));

    let (mut text, mut html) = (String::new(), String::new());
    for (title, rows) in &parts {
        text += &format!("{title} ({})\n\n", rows.len());
        html += &format!(
            "<h3 style=\"margin:16px 0 6px\">{} ({})</h3><table cellpadding=\"6\" style=\"border-collapse:collapse\">",
            escape(title),
            rows.len()
        );
        for r in rows.iter().take(MAX_LINES) {
            let prio = if r[1].is_empty() {
                String::new()
            } else {
                format!("  {}", t.get("mail.prio", &[("prio", &r[1])]))
            };
            text += &format!("{}{prio}  {}\n    {}\n", r[0], r[2], r[3]);
            let cells = r.each_ref().map(|c| {
                format!(
                    "<td style=\"border-bottom:1px solid #ddd;vertical-align:top\">{}</td>",
                    escape(c)
                )
            });
            html += &format!("<tr>{}</tr>", cells.concat());
        }
        html += "</table>";
        if rows.len() > MAX_LINES {
            let rest = (rows.len() - MAX_LINES).to_string();
            let rest = t.get("mail.not_shown", &[("n", &rest)]);
            text += &format!("{rest}\n");
            html += &format!("<p>{}</p>", escape(&rest));
        }
        text.push('\n');
    }
    if !url.is_empty() {
        // Only about events: there the reason can be chosen.
        let to_events = !news.periods.is_empty()
            && news.raised.is_empty()
            && news.cleared.is_empty()
            && news.events.is_empty();
        let (page, label) = if to_events {
            ("events", "mail.open_events")
        } else {
            ("alarms", "mail.open")
        };
        let link = format!("{}/{page}", url.trim_end_matches('/'));
        text += &format!("{link}\n\n");
        let label = t.get(label, &[]);
        html += &format!(
            "<p><a href=\"{}\">{}</a></p>",
            escape(&link),
            escape(&label)
        );
    }
    let foot = t.get("mail.foot", &[("rule", &rule.name)]);
    text += &foot;
    html += &format!(
        "<p style=\"color:#777;font-size:12px\">{}</p>",
        escape(&foot)
    );
    Mail {
        subject,
        text,
        html: format!(
            "<html><body style=\"font-family:sans-serif;font-size:14px\">{html}</body></html>"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mail::watch::{Event, Topic};
    use std::sync::Arc;

    #[tokio::test]
    async fn reads_well_and_is_safe() {
        let st = crate::test_support::state("unused".into());
        let line = |tag: &str| Line {
            ts: DateTime::from_timestamp(1_798_444_800, 0).unwrap_or_default(),
            key: (Arc::from(tag), "HI".into()),
            priority: 100,
            message: "Level <b>high</b>\r\nBcc: x".into(),
            messages: [("nl".to_string(), "Niveau hoog".to_string())].into(),
        };
        let news = News {
            raised: vec![line("TA100100.L"), line("TA100200.L")],
            cleared: vec![],
            events: vec![Event {
                ts: Utc::now(),
                topic: Topic::Plc,
                code: "plc_disconnected",
                object: "PLC1".into(),
                detail: "timeout".into(),
                good: false,
            }],
            periods: vec![],
        };
        let rule = Rule::default();
        let zone = chrono_tz::Europe::Amsterdam;
        let make = |lang| {
            let t = Texts::new(&st.i18n, lang);
            compose(
                &t,
                &rule,
                &news,
                zone,
                Some("Test"),
                "https://scada.example.lan/",
            )
        };
        let en = make("en");
        assert_eq!(
            en.subject,
            "[Test] New alarms: TA100100.L, Level <b>high</b> Bcc: x (and 2 more)"
        );
        assert!(en.html.contains("Level &lt;b&gt;high"));
        assert!(en.text.contains("28-12-2026 09:00:00"), "{}", en.text);
        assert!(en.text.contains("https://scada.example.lan/alarms"));
        let nl = make("nl");
        assert!(nl.subject.contains("Niveau hoog"));
        assert!(!nl.text.contains("mail.event"), "{}", nl.text);
    }
}
