//! `skipper-runtime --load-displays <file>`: put the documents of a file in the configuration
//! database, for an installation script that has no login. The file has the format of
//! `deploy/load-displays.sh`:
//!
//! ```json
//! { "documents": [ { "kind": "display", "name": "Overview", "doc": { } } ] }
//! ```
//!
//! Next to `documents` the file can have `step_texts`, as in an import file of `skipper step7`.
//!
//! A document whose name exists stays as it is, also when it has other content. A new one is
//! released at once. The standard layout and the start screen change what every operator sees, so
//! with displays or layouts of the plant itself the new documents are loaded without those marks.

use crate::config::{expand_env, Config};
use crate::hmi::{check_name, migrate, put_release, validate, DocKind};
use crate::steptext::{self, StepText};
use anyhow::{bail, Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use skipper_audit::{AuditEvent, AuditLog, Category};
use std::path::Path;
use tokio_postgres::Client;

const USER: &str = "skipper-fleet";
const COMMENT: &str = "--load-displays";

#[derive(Deserialize)]
struct File {
    documents: Vec<Doc>,
    #[serde(default)]
    step_texts: Vec<StepText>,
}

#[derive(Deserialize)]
struct Doc {
    kind: DocKind,
    name: String,
    doc: Value,
}

pub async fn run(cfg: &Config, file: &Path) -> Result<()> {
    let text = std::fs::read_to_string(file).with_context(|| file.display().to_string())?;
    let (docs, texts) = parse(&text)?;
    let conn = &cfg
        .config_db
        .as_ref()
        .context("there is no [config_db] in the configuration")?
        .conn;
    let mut c = skipper_historian::connect(&expand_env(conn)?).await?;
    migrate(&mut c).await?;
    let total = docs.len();
    let new = load(&mut c, docs).await?;
    steptext::migrate(&mut c).await?;
    steptext::add_missing(&c, &texts, USER).await?;
    if let (Some(a), false) = (&cfg.audit, new.is_empty()) {
        let log = AuditLog::connect(&expand_env(&a.conn)?).await?;
        for (kind, name) in &new {
            let e = AuditEvent::new(Category::Engineering, "hmi_save", USER)
                .object(format!("{kind}/{name}"))
                .change(None, Some(json!("1.0.0")))
                .details(json!({ "released": true }))
                .comment(COMMENT);
            log.record(&e).await?;
        }
    }
    println!("{} of {total} documents added", new.len());
    Ok(())
}

/// Reads and checks everything before the first one is saved.
fn parse(text: &str) -> Result<(Vec<Doc>, Vec<StepText>)> {
    let File {
        documents: docs,
        step_texts,
    } = serde_json::from_str(text)?;
    for d in &docs {
        let errs = match check_name(&d.name) {
            Ok(()) => validate(d.kind, &d.doc).err().unwrap_or_default(),
            Err(e) => vec![e],
        };
        if !errs.is_empty() {
            bail!("{} '{}': {}", d.kind.as_str(), d.name, errs.join("; "));
        }
    }
    Ok((docs, step_texts))
}

/// Adds the documents that do not exist yet; returns kind and name of those.
async fn load(c: &mut Client, docs: Vec<Doc>) -> Result<Vec<(&'static str, String)>> {
    let tx = c.transaction().await?;
    // Two servers can do this at the same time.
    tx.batch_execute("LOCK TABLE hmi_doc IN SHARE ROW EXCLUSIVE MODE")
        .await?;
    let own =
        "SELECT 1 FROM hmi_doc WHERE kind IN ('display', 'layout') AND saved_by <> $1 LIMIT 1";
    let own = tx.query_opt(own, &[&USER]).await?.is_some();
    let mut new = Vec::new();
    for mut d in docs {
        let kind = d.kind.as_str();
        let exists = "SELECT 1 FROM hmi_doc WHERE kind = $1 AND name = $2 LIMIT 1";
        if tx.query_opt(exists, &[&kind, &d.name]).await?.is_some() {
            continue;
        }
        for mark in ["default", "home"] {
            if own && d.doc.get(mark).is_some() {
                d.doc[mark] = json!(false);
            }
        }
        tx.execute(
            "INSERT INTO hmi_doc (kind, name, major, minor, patch, doc, comment, saved_by)
             VALUES ($1, $2, 1, 0, 0, $3, $4, $5)",
            &[&kind, &d.name, &d.doc, &COMMENT, &USER],
        )
        .await?;
        put_release(&tx, d.kind, &d.name, "1.0.0", USER).await?;
        new.push((kind, d.name));
    }
    tx.commit().await?;
    Ok(new)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use skipper_model::{Instance, Resolver, Template};
    use std::collections::BTreeSet;

    const PLANT: &str = include_str!("../../../deploy/examples/demo-plant/demo-plant.json");
    const DISPLAYS: &str = include_str!("../../../deploy/examples/demo-plant/demo-displays.json");

    /// Every string under one of `keys`, at any depth.
    fn strings<'a>(v: &'a Value, keys: &[&str], out: &mut BTreeSet<&'a str>) {
        match v {
            Value::Object(o) => {
                for (k, v) in o {
                    match v {
                        Value::String(s) if keys.contains(&k.as_str()) => {
                            out.insert(s);
                        }
                        Value::Array(l) if keys.contains(&k.as_str()) => {
                            out.extend(l.iter().filter_map(Value::as_str));
                            l.iter().for_each(|x| strings(x, keys, out));
                        }
                        _ => strings(v, keys, out),
                    }
                }
            }
            Value::Array(l) => l.iter().for_each(|x| strings(x, keys, out)),
            _ => {}
        }
    }

    #[test]
    fn the_demo_displays_match_the_demo_plant() {
        let v: Value = serde_json::from_str(PLANT).unwrap();
        let templates: Vec<Template> = serde_json::from_value(v["templates"].clone()).unwrap();
        let instances: Vec<Instance> = serde_json::from_value(v["instances"].clone()).unwrap();
        let resolver = Resolver::new(&templates, &instances).unwrap();
        resolver.validate().unwrap();
        let tags: BTreeSet<String> = resolver
            .all_tags()
            .unwrap()
            .into_iter()
            .map(|t| format!("{}.{}", t.instance, t.attribute))
            .collect();
        let (docs, texts) = parse(DISPLAYS).unwrap();
        let names: BTreeSet<&str> = docs.iter().map(|d| d.name.as_str()).collect();
        for t in &texts {
            let template = templates.iter().find(|x| x.name == t.scope).unwrap();
            assert!(template.batch.is_some(), "{}", t.scope);
        }
        for d in docs.iter().filter(|d| d.kind != DocKind::Faceplate) {
            let (mut objects, mut used) = (BTreeSet::new(), BTreeSet::new());
            strings(&d.doc, &["object", "objects"], &mut objects);
            strings(&d.doc, &["tag", "tags", "flowTag"], &mut used);
            for o in objects.iter().filter(|o| !o.is_empty()) {
                assert!(instances.iter().any(|i| i.name == *o), "{}: {o}", d.name);
            }
            for t in used {
                assert!(tags.contains(t), "{}: {t}", d.name);
            }
            let (mut targets, mut plates) = (BTreeSet::new(), BTreeSet::new());
            strings(&d.doc, &["target", "display"], &mut targets);
            strings(&d.doc, &["faceplate"], &mut plates);
            // Other targets are a page of Skipper or what an animation changes.
            let other = |t: &str| t.starts_with('/') || t == "fill";
            for t in targets.iter().filter(|t| !other(t)) {
                assert!(names.contains(t), "{}: {t}", d.name);
            }
            for f in plates.iter().filter(|f| f.starts_with("Demo")) {
                assert!(names.contains(f), "{}: {f}", d.name);
            }
        }
    }

    /// Needs SKIPPER_TEST_PG; skipped otherwise. Runs in a schema of its own.
    #[tokio::test]
    async fn existing_documents_stay() {
        let Ok(conn) = std::env::var("SKIPPER_TEST_PG") else {
            return;
        };
        let mut c = skipper_historian::connect(&conn).await.unwrap();
        let schema = format!("hmi_load_test_{}", std::process::id());
        c.batch_execute(&format!(
            "CREATE SCHEMA {schema}; SET search_path = {schema}"
        ))
        .await
        .unwrap();
        migrate(&mut c).await.unwrap();
        c.batch_execute(
            r#"INSERT INTO hmi_doc (kind, name, major, minor, patch, doc, saved_by) VALUES
               ('layout', 'Own', 1, 0, 0, '{"default": true}', 'x'),
               ('display', 'Demo overview', 1, 0, 0, '{"own": true}', 'x')"#,
        )
        .await
        .unwrap();
        let (docs, texts) = parse(DISPLAYS).unwrap();
        let n = docs.len();
        assert_eq!(load(&mut c, docs).await.unwrap().len(), n - 1);
        let again = load(&mut c, parse(DISPLAYS).unwrap().0).await.unwrap();
        assert!(again.is_empty(), "{again:?}");
        let row = c
            .query_one(
                "SELECT (SELECT count(*) FROM hmi_doc WHERE doc -> 'default' = 'true'),
                        (SELECT count(*) FROM hmi_doc WHERE doc -> 'own' = 'true'),
                        (SELECT count(*) FROM hmi_release)",
                &[],
            )
            .await
            .unwrap();
        let count = |i: usize| row.get::<_, i64>(i);
        assert_eq!((count(0), count(1)), (1, 1));
        assert_eq!(count(2), i64::try_from(n).unwrap() - 1);
        // A step text that somebody changed stays too.
        steptext::migrate(&mut c).await.unwrap();
        let own = StepText {
            text: "Own".into(),
            ..texts[0].clone()
        };
        steptext::put(&c, &own, "x").await.unwrap();
        steptext::add_missing(&c, &texts, USER).await.unwrap();
        let sql = "SELECT count(*), count(*) FILTER (WHERE text = 'Own') FROM step_text";
        let row = c.query_one(sql, &[]).await.unwrap();
        let count = |i: usize| row.get::<_, i64>(i);
        assert_eq!(count(0), i64::try_from(texts.len()).unwrap());
        assert_eq!(count(1), 1);
        c.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
            .await
            .unwrap();
    }
}
