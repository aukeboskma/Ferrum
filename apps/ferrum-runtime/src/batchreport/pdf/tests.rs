use super::*;
use crate::batchreport::gather::{Envelope, Point};
use crate::batchreport::{Action, Alarm, Chart, Note, Step};
use crate::trend::{Span, StepSpan};
use serde_json::json;

const START: i64 = 1_799_020_800_000; // 2027-01-04 00:00 UTC
const MINUTE: i64 = 60_000;

fn texts(lang: &str) -> Texts {
    let json = match lang {
        "nl" => include_str!("../../../web/locales/nl.json"),
        _ => include_str!("../../../web/locales/en.json"),
    };
    let v = serde_json::from_str(json).unwrap_or_else(|e| panic!("{e}"));
    Texts::new(lang, &v, chrono_tz::Europe::Amsterdam)
}

fn run(status: &'static str) -> Run {
    Run {
        unit: "WW100100".into(),
        batch_id: "20417".into(),
        work_id: Some("5120".into()),
        product: Some("Whey 日本".into()),
        recipe: Some("12".into()),
        recipe_version: None,
        start: START,
        end: (status != "running").then_some(START + 600 * MINUTE),
        status,
    }
}

fn report(rows: usize, warnings: Vec<&'static str>) -> Report {
    let n = rows as i64;
    Report {
        run: run(if warnings.is_empty() {
            "done"
        } else {
            "running"
        }),
        unit_description: "Evaporator".into(),
        to: START + 600 * MINUTE,
        steps: (0..n)
            .map(|i| Step {
                span: StepSpan {
                    step_no: Some(100 + i as i32),
                    element: (100 + i).to_string(),
                    start: START + 600 * MINUTE * i / n,
                    end: Some(START + 600 * MINUTE * (i + 1) / n),
                },
                text: Some("Heating up to the production temperature".into()),
                phase: (i % 2 == 0).then(|| "Production".into()),
            })
            .collect(),
        holds: vec![Span {
            start: START + 5 * MINUTE,
            end: None,
        }],
        same_work: vec![run("no_end"), run("aborted")],
        alarms: (0..n)
            .map(|i| Alarm {
                tag: "WW100100_TA100200_Xfer.Status".into(),
                alarm: "HI".into(),
                priority: 2,
                message: "Temperature above the limit for longer than allowed".into(),
                value: None,
                raised: START + i * MINUTE,
                cleared: None,
                acked: Some(START + (i + 1) * MINUTE),
                acked_by: Some("anna".into()),
            })
            .collect(),
        actions: ["write", "shelve", "something_new"]
            .into_iter()
            .map(|action| Action {
                t: START,
                user: "anna".into(),
                second: Some("bert".into()),
                station: None,
                tag: "WW100100.SP".into(),
                action: action.into(),
                old: Some(json!(20.5)),
                new: Some(json!(true)),
                unit: Some("°C".into()),
                comment: Some("less foam".into()),
                failed: Some("no right".into()),
            })
            .collect(),
        notes: vec![Note {
            t: START,
            end: Some(START + MINUTE),
            tag: None,
            text: "Sample taken\nby the lab".into(),
            user: "anna".into(),
        }],
        charts: vec![Chart {
            unit: Some("°C".into()),
            tags: vec!["WW100100.TT.PV".into(), "WW100100.Gone".into()],
        }],
        template: None,
        warnings,
    }
}

fn curves() -> Curves {
    let points = (0..400)
        .map(|i| Point {
            t: START + i * 90 * 1000,
            v: (i % 97 != 0).then(|| {
                let v = (i as f64 / 20.0).sin() * 10.0 + 60.0;
                Envelope {
                    first: v,
                    last: v,
                    lo: v - 1.0,
                    hi: v + 1.0,
                }
            }),
        })
        .collect();
    [("WW100100.TT.PV".to_string(), points)].into()
}

fn ok<T>(r: Result<T, String>) -> T {
    r.unwrap_or_else(|e| panic!("{e}"))
}

#[test]
fn every_text_is_in_the_catalogue_and_fits() {
    let warn = vec![
        "actions",
        "actions_cut",
        "alarms",
        "alarms_cut",
        "steptexts",
    ];
    let empty = Report {
        steps: vec![],
        holds: vec![],
        alarms: vec![],
        actions: vec![],
        charts: vec![],
        ..report(1, vec![])
    };
    for lang in ["en", "nl"] {
        for r in [report(60, vec![]), report(3, warn.clone()), empty.clone()] {
            let d = ok(lay_out(&r, &curves(), &texts(lang)));
            for text in d.all_text() {
                assert!(!text.starts_with("batch."), "{lang}: {text}");
                assert!(!text.contains('{'), "{lang}: {text}");
            }
            let (x, y) = d.extent();
            assert!(x <= LEFT + WIDTH + 0.5 && y < 800.0, "{lang}: {x} {y}");
        }
    }
}

#[test]
fn a_missing_source_is_not_an_empty_list() {
    let r = report(3, vec!["actions"]);
    let d = ok(lay_out(&r, &curves(), &texts("en")));
    let all = d.all_text().join(" ");
    assert!(all.contains("could not be read"));
    assert!(!all.contains("No operator actions"));
}

#[test]
fn makes_a_pdf_a_file() {
    let made = Made {
        by: "anna".into(),
        at: Utc::now(),
        zone: chrono_tz::Europe::Amsterdam,
        node: "node-1".into(),
    };
    let pdf = ok(render(&report(60, vec![]), &curves(), &texts("nl"), &made));
    assert!(pdf.starts_with(b"%PDF-1.7"));
    let xmp = String::from_utf8_lossy(&pdf);
    assert!(xmp.contains("pdfaid:part"), "not marked as PDF/A");
}

#[test]
fn numbers_times_and_durations() {
    let (en, nl) = (texts("en"), texts("nl"));
    assert_eq!(nl.number(12.5), "12,5");
    assert_eq!(en.number(1234.0), "1234");
    assert_eq!(en.number(100.0), "100");
    assert_eq!(en.number(0.0), "0");
    // Local time, across the change to summer time.
    assert_eq!(nl.time(START), "2027-01-04 01:00:00");
    assert_eq!(nl.time(1_806_195_600_000), "2027-03-28 03:00:00");
    assert_eq!(duration(26 * 3_600_000 + 61_000), "26:01:01");
    assert_eq!(nl.value(Some(&json!(true))), "aan");
    assert_eq!(nl.value(Some(&json!(7))), "7");
    assert_eq!(nl.value(None), "–");
}
