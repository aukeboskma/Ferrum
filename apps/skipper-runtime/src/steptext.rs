//! Step texts, phases and phase views in the configuration database.
//!
//! A PLC step number means nothing to an operator; the catalogue gives it a text
//! per language and, optionally, the phase it belongs to (heating, cooling,
//! circulating, emptying, ...). A text that is missing in the user's language falls
//! back to the base language, then to any language. Consecutive steps of the same phase form one phase on
//! the trend's phase timeline.
//!
//! `scope` is a unit (`FT01`), a template (`Fermenter`) or `*`; a lookup tries them
//! in that order, so a text for the template serves every unit of that kind and a
//! unit can still deviate.
//!
//! A *phase view* names the attributes of a unit worth seeing for one phase. When
//! the user clicks a phase the trend tool opens with these pens; without a view it
//! takes the unit's facts from the model.
//!
//! The tables have their own entry (`steptext`) in `skipper_schema`, independent of
//! the configuration store's migrations.

use serde::{Deserialize, Serialize};
use tokio_postgres::Client;
use tracing::info;

const MIGRATIONS: &[(i32, &str)] = &[(
    1,
    r#"
    CREATE TABLE step_text (
        scope      text NOT NULL,
        step_no    integer NOT NULL,
        lang       text NOT NULL DEFAULT 'nl',
        text       text NOT NULL,
        phase      text,
        changed_by text,
        changed_at timestamptz NOT NULL DEFAULT now(),
        PRIMARY KEY (scope, step_no, lang)
    );
    COMMENT ON TABLE step_text IS 'Text and phase per PLC step number; scope = unit, template or *';
    CREATE TABLE phase_view (
        scope      text NOT NULL,
        phase      text NOT NULL,
        attributes text[] NOT NULL,
        changed_by text,
        changed_at timestamptz NOT NULL DEFAULT now(),
        PRIMARY KEY (scope, phase)
    );
    COMMENT ON TABLE phase_view IS 'Attributes (relative to the unit) the trend tool shows for a phase';
    "#,
)];

pub async fn migrate(client: &mut Client) -> Result<(), tokio_postgres::Error> {
    let tx = client.transaction().await?;
    tx.execute("SELECT pg_advisory_xact_lock(7_202_613)", &[])
        .await?;
    tx.batch_execute(
        "CREATE TABLE IF NOT EXISTS skipper_schema (
            component  text NOT NULL,
            version    integer NOT NULL,
            applied_at timestamptz NOT NULL DEFAULT now(),
            PRIMARY KEY (component, version)
        )",
    )
    .await?;
    let current: i32 = tx
        .query_one(
            "SELECT coalesce(max(version), 0) FROM skipper_schema WHERE component = 'steptext'",
            &[],
        )
        .await?
        .get(0);
    for (version, sql) in MIGRATIONS.iter().filter(|(v, _)| *v > current) {
        info!(version, "applying steptext migration");
        tx.batch_execute(sql).await?;
        tx.execute(
            "INSERT INTO skipper_schema (component, version) VALUES ('steptext', $1)",
            &[version],
        )
        .await?;
    }
    tx.commit().await
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StepText {
    pub scope: String,
    pub step_no: i32,
    /// Language of `text` and `phase`. A request without it stores the text in the
    /// runtime's base language.
    #[serde(default)]
    pub lang: String,
    pub text: String,
    #[serde(default)]
    pub phase: Option<String>,
    /// Language-independent name of the phase: the phase in the base language (or,
    /// without a base-language text, in the first language that has one). Steps are
    /// grouped into phases, and phase views are looked up, by this key, so they
    /// work the same in every language.
    #[serde(default, skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub phase_key: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PhaseView {
    pub scope: String,
    /// Phase key (see [`StepText::phase_key`]).
    pub phase: String,
    pub attributes: Vec<String>,
}

/// One text per scope and step: in the first language of `langs` that has one
/// (`langs` = the user's language, its parent language, the base language). With
/// `any_language`, a step that has a text only in other languages still gets one,
/// so an untranslated catalogue shows something rather than nothing. The last entry
/// of `langs` is the base language, which fixes `phase_key`.
pub async fn list(
    client: &Client,
    langs: &[String],
    any_language: bool,
) -> Result<Vec<StepText>, tokio_postgres::Error> {
    let base = langs.last().cloned().unwrap_or_else(|| "en".into());
    let rows = client
        .query(
            "SELECT DISTINCT ON (s.scope, s.step_no) s.scope, s.step_no, s.lang, s.text, s.phase,
                    coalesce(
                      (SELECT b.phase FROM step_text b
                        WHERE b.scope = s.scope AND b.step_no = s.step_no AND b.lang = $2 AND b.phase IS NOT NULL),
                      (SELECT o.phase FROM step_text o
                        WHERE o.scope = s.scope AND o.step_no = s.step_no AND o.phase IS NOT NULL
                        ORDER BY o.lang LIMIT 1)) AS phase_key
               FROM step_text s
              WHERE $3 OR s.lang = ANY($1)
              ORDER BY s.scope, s.step_no, array_position($1, s.lang) NULLS LAST, (s.lang = $2) DESC, s.lang",
            &[&langs, &base, &any_language],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|r| StepText {
            scope: r.get(0),
            step_no: r.get(1),
            lang: r.get(2),
            text: r.get(3),
            phase: r.get(4),
            phase_key: r.get(5),
        })
        .collect())
}

/// Insert the texts that do not exist yet.
pub async fn add_missing(
    client: &Client,
    texts: &[StepText],
    user: &str,
) -> Result<(), tokio_postgres::Error> {
    for t in texts {
        client
            .execute(
                "INSERT INTO step_text (scope, step_no, lang, text, phase, changed_by)
                 VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT (scope, step_no, lang) DO NOTHING",
                &[&t.scope, &t.step_no, &t.lang, &t.text, &t.phase, &user],
            )
            .await?;
    }
    Ok(())
}

/// Insert or replace one text; an empty text deletes it. Returns the previous one.
pub async fn put(
    client: &Client,
    t: &StepText,
    user: &str,
) -> Result<Option<StepText>, tokio_postgres::Error> {
    let old = client
        .query_opt(
            "SELECT scope, step_no, lang, text, phase FROM step_text WHERE scope = $1 AND step_no = $2 AND lang = $3",
            &[&t.scope, &t.step_no, &t.lang],
        )
        .await?
        .map(|r| StepText {
            scope: r.get(0),
            step_no: r.get(1),
            lang: r.get(2),
            text: r.get(3),
            phase: r.get(4),
            phase_key: None,
        });
    let phase = t.phase.as_deref().map(str::trim).filter(|p| !p.is_empty());
    if t.text.trim().is_empty() {
        client
            .execute(
                "DELETE FROM step_text WHERE scope = $1 AND step_no = $2 AND lang = $3",
                &[&t.scope, &t.step_no, &t.lang],
            )
            .await?;
    } else {
        client
            .execute(
                "INSERT INTO step_text (scope, step_no, lang, text, phase, changed_by)
                 VALUES ($1, $2, $3, $4, $5, $6)
                 ON CONFLICT (scope, step_no, lang)
                 DO UPDATE SET text = EXCLUDED.text, phase = EXCLUDED.phase,
                               changed_by = EXCLUDED.changed_by, changed_at = now()",
                &[&t.scope, &t.step_no, &t.lang, &t.text.trim(), &phase, &user],
            )
            .await?;
    }
    Ok(old)
}

pub async fn views(client: &Client) -> Result<Vec<PhaseView>, tokio_postgres::Error> {
    let rows = client
        .query(
            "SELECT scope, phase, attributes FROM phase_view ORDER BY scope, phase",
            &[],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|r| PhaseView {
            scope: r.get(0),
            phase: r.get(1),
            attributes: r.get(2),
        })
        .collect())
}

/// Insert or replace a phase view; no attributes deletes it.
pub async fn put_view(
    client: &Client,
    v: &PhaseView,
    user: &str,
) -> Result<(), tokio_postgres::Error> {
    if v.attributes.is_empty() {
        client
            .execute(
                "DELETE FROM phase_view WHERE scope = $1 AND phase = $2",
                &[&v.scope, &v.phase],
            )
            .await?;
    } else {
        client
            .execute(
                "INSERT INTO phase_view (scope, phase, attributes, changed_by) VALUES ($1, $2, $3, $4)
                 ON CONFLICT (scope, phase)
                 DO UPDATE SET attributes = EXCLUDED.attributes, changed_by = EXCLUDED.changed_by, changed_at = now()",
                &[&v.scope, &v.phase, &v.attributes, &user],
            )
            .await?;
    }
    Ok(())
}
