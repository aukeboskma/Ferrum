//! Languages of the browser screens.
//!
//! Every text of the screens lives in a message catalogue per language (JSON, nested
//! by screen). English (`web/locales/en.json`) is the base and is complete; another
//! language only needs the keys it translates, the rest falls back to English.
//! English and Dutch are built in. More languages, or local changes to the built-in
//! texts, go in `[i18n] dir`: one `<lang>.json` per language, read at start-up and
//! merged over the built-in catalogue of the same language.
//!
//! ```json
//! { "_meta": { "name": "Deutsch", "format_locale": "de-DE" },
//!   "common": { "cancel": "Abbrechen" } }
//! ```
//!
//! `_meta.format_locale` sets date and number notation (`en` uses `en-GB`: 24-hour
//! clock, day before month).

use crate::api::ApiState;
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use skipper_core::i18n::{lang_chain, normalize_lang};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use tracing::{info, warn};

const BUILTIN: &[(&str, &str)] = &[
    ("en", include_str!("../web/locales/en.json")),
    ("nl", include_str!("../web/locales/nl.json")),
];
const JS: &str = include_str!("../web/i18n.js");

/// `[i18n]` in the runtime configuration.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct I18nConfig {
    /// Language for users without their own choice. Unset: the browser's language.
    pub default_language: Option<String>,
    /// Folder with extra or adapted catalogues (`<lang>.json`).
    pub dir: Option<PathBuf>,
}

/// All catalogues, merged.
pub struct Catalogs {
    langs: BTreeMap<String, Value>,
    default_language: Option<String>,
}

impl Catalogs {
    /// Built-in catalogues plus those in `cfg.dir`.
    pub fn load(cfg: &I18nConfig) -> anyhow::Result<Self> {
        let mut langs = BTreeMap::new();
        for (code, text) in BUILTIN {
            let v: Value = serde_json::from_str(text)
                .map_err(|e| anyhow::anyhow!("built-in catalogue {code}: {e}"))?;
            langs.insert((*code).to_string(), v);
        }
        if let Some(dir) = &cfg.dir {
            let entries = std::fs::read_dir(dir)
                .map_err(|e| anyhow::anyhow!("[i18n] dir {}: {e}", dir.display()))?;
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) != Some("json") {
                    continue;
                }
                let Some(code) = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .and_then(normalize_lang)
                else {
                    warn!(file = %path.display(), "i18n: file name is not a language tag, skipped");
                    continue;
                };
                let text = std::fs::read_to_string(&path)
                    .map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
                let v: Value = serde_json::from_str(&text)
                    .map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
                info!(lang = %code, file = %path.display(), "i18n: catalogue loaded");
                match langs.get_mut(&code) {
                    Some(base) => merge(base, v),
                    None => {
                        langs.insert(code, v);
                    }
                }
            }
        }
        let default_language = match &cfg.default_language {
            Some(l) => {
                let n = normalize_lang(l).ok_or_else(|| {
                    anyhow::anyhow!("[i18n] default_language {l:?} is not a language tag")
                })?;
                if !lang_chain(&n).iter().any(|c| langs.contains_key(c)) {
                    anyhow::bail!("[i18n] default_language {n}: no catalogue for it");
                }
                Some(n)
            }
            None => None,
        };
        Ok(Self {
            langs,
            default_language,
        })
    }

    /// Code and display name of every language, English first.
    pub fn languages(&self) -> Vec<Value> {
        let mut out: Vec<Value> = self
            .langs
            .iter()
            .map(|(code, v)| {
                let name = v
                    .pointer("/_meta/name")
                    .and_then(Value::as_str)
                    .unwrap_or(code);
                json!({ "code": code, "name": name })
            })
            .collect();
        out.sort_by_key(|l| l["code"] != "en");
        out
    }

    /// The catalogue for `lang`: English, overlaid by the parent language and then
    /// the language itself (`pt-BR` = en + pt + pt-BR). `None` if nothing matches.
    pub fn resolve(&self, lang: &str) -> Option<(String, Value)> {
        let chain = lang_chain(lang);
        let found = chain.iter().find(|c| self.langs.contains_key(*c))?.clone();
        let mut out = self
            .langs
            .get("en")
            .cloned()
            .unwrap_or(Value::Object(Map::new()));
        for c in lang_chain(&found).iter().rev() {
            if c != "en" {
                if let Some(v) = self.langs.get(c) {
                    merge(&mut out, v.clone());
                }
            }
        }
        Some((found, out))
    }

    pub fn default_language(&self) -> Option<&str> {
        self.default_language.as_deref()
    }

    /// The language a step text is stored in when the user does not say.
    pub fn base_language(&self) -> &str {
        self.default_language.as_deref().unwrap_or("en")
    }
}

/// The texts of one language, for what the runtime writes itself (mails, Excel files).
pub struct Texts {
    catalogue: Value,
    pub lang: String,
}

impl Texts {
    pub fn new(all: &Catalogs, lang: &str) -> Texts {
        let found = all.resolve(lang).or_else(|| all.resolve("en"));
        let (lang, catalogue) = found.unwrap_or_default();
        Texts { catalogue, lang }
    }

    /// Text `key`, with `{name}` replaced for every pair in `fill`.
    pub fn get(&self, key: &str, fill: &[(&str, &str)]) -> String {
        let path = format!("/{}", key.replace('.', "/"));
        let t = self.catalogue.pointer(&path).and_then(Value::as_str);
        let mut t = t.unwrap_or(key).to_string();
        for (k, v) in fill {
            t = t.replace(&format!("{{{k}}}"), v);
        }
        t
    }
}

/// Deep merge: objects merge key by key, anything else replaces.
fn merge(base: &mut Value, over: Value) {
    match (base, over) {
        (Value::Object(b), Value::Object(o)) => {
            for (k, v) in o {
                match b.get_mut(&k) {
                    Some(slot) if slot.is_object() && v.is_object() && !is_plural(&v) => {
                        merge(slot, v)
                    }
                    _ => {
                        b.insert(k, v);
                    }
                }
            }
        }
        (b, o) => *b = o,
    }
}

fn is_plural(v: &Value) -> bool {
    v.as_object().is_some_and(|m| {
        !m.is_empty()
            && m.keys().all(|k| {
                matches!(
                    k.as_str(),
                    "zero" | "one" | "two" | "few" | "many" | "other"
                )
            })
    })
}

type St = Arc<ApiState>;

pub fn routes() -> Router<St> {
    Router::new()
        .route("/i18n.js", get(script))
        .route("/api/i18n", get(languages))
        .route("/api/i18n/{lang}", get(catalogue))
}

async fn script() -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        JS,
    )
        .into_response()
}

/// Languages on offer, the runtime default and (when logged in) the user's language.
/// Needs no login: the screens call it before anything else.
async fn languages(State(st): State<St>, headers: HeaderMap) -> Response {
    let who = crate::api::identify(&st, &headers);
    let (user, user_language) = match who {
        Some((name, _)) => {
            let l = st.auth.language(&name);
            (Some(name), l)
        }
        None => (None, None),
    };
    Json(json!({
        "languages": st.i18n.languages(),
        "default_language": st.i18n.default_language(),
        "user": user,
        "user_language": user_language,
    }))
    .into_response()
}

async fn catalogue(State(st): State<St>, Path(lang): Path<String>) -> Response {
    let Some(lang) = normalize_lang(&lang) else {
        return (StatusCode::BAD_REQUEST, "not a language tag").into_response();
    };
    match st.i18n.resolve(&lang) {
        Some((found, messages)) => {
            let format = messages
                .pointer("/_meta/format_locale")
                .and_then(Value::as_str)
                .unwrap_or(&found)
                .to_string();
            (
                [(header::CACHE_CONTROL, "no-cache")],
                Json(json!({ "lang": found, "format_locale": format, "messages": messages })),
            )
                .into_response()
        }
        None => (StatusCode::NOT_FOUND, "no catalogue for this language").into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn keys(v: &Value, prefix: &str, out: &mut BTreeSet<String>) {
        if let Some(m) = v.as_object() {
            if is_plural(v) {
                out.insert(prefix.to_string());
                return;
            }
            for (k, x) in m {
                if k.starts_with('_') {
                    continue;
                }
                let p = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                if x.is_object() {
                    keys(x, &p, out);
                } else {
                    out.insert(p);
                }
            }
        }
    }

    fn builtin(code: &str) -> Value {
        let text = BUILTIN
            .iter()
            .find(|(c, _)| *c == code)
            .map(|(_, t)| *t)
            .unwrap_or("{}");
        serde_json::from_str(text).unwrap_or(Value::Null)
    }

    #[test]
    fn catalogues_parse_and_dutch_is_complete() {
        let en = builtin("en");
        let nl = builtin("nl");
        assert!(
            en.is_object() && nl.is_object(),
            "catalogues must be valid JSON"
        );
        let (mut ke, mut kn) = (BTreeSet::new(), BTreeSet::new());
        keys(&en, "", &mut ke);
        keys(&nl, "", &mut kn);
        let missing: Vec<_> = ke.difference(&kn).collect();
        let extra: Vec<_> = kn.difference(&ke).collect();
        assert!(missing.is_empty(), "missing in nl.json: {missing:?}");
        assert!(extra.is_empty(), "in nl.json but not in en.json: {extra:?}");
    }

    /// Every key a screen asks for exists in the English catalogue.
    #[test]
    fn screens_use_known_keys() {
        let en = builtin("en");
        let mut known = BTreeSet::new();
        keys(&en, "", &mut known);
        let pages = [
            ("alarm-line.js", include_str!("../web/alarm-line.js")),
            ("alarm-classes.js", include_str!("../web/alarm-classes.js")),
            (
                "alarm-shelving.js",
                include_str!("../web/alarm-shelving.js"),
            ),
            ("alarm-visuals.js", include_str!("../web/alarm-visuals.js")),
            ("alarms.html", include_str!("../web/alarms.html")),
            ("alarms.js", include_str!("../web/alarms.js")),
            ("batches.html", include_str!("../web/batches.html")),
            ("events.html", include_str!("../web/events.html")),
            ("index.html", include_str!("../web/index.html")),
            ("eng.html", include_str!("../web/eng.html")),
            (
                "environments.html",
                include_str!("../web/environments.html"),
            ),
            ("eng-dali.js", include_str!("../web/eng-dali.js")),
            ("dashboard.html", include_str!("../web/dashboard.html")),
            ("diagnostics.html", include_str!("../web/diagnostics.html")),
            ("environment.js", include_str!("../web/environment.js")),
            ("query.html", include_str!("../web/query.html")),
            ("tour.js", include_str!("../web/tour.js")),
            ("trend.html", include_str!("../web/trend.html")),
            ("trend-embed.js", include_str!("../web/trend-embed.js")),
            ("trend-events.js", include_str!("../web/trend-events.js")),
            ("trend-keys.js", include_str!("../web/trend-keys.js")),
            ("trend-xy.js", include_str!("../web/trend-xy.js")),
            ("trend-objects.js", include_str!("../web/trend-objects.js")),
            ("trend-runs.js", include_str!("../web/trend-runs.js")),
            ("hmi.html", include_str!("../web/hmi.html")),
            ("hmi-nav.js", include_str!("../web/hmi-nav.js")),
            ("directory.html", include_str!("../web/directory.html")),
            ("export.js", include_str!("../web/export.js")),
            ("help.html", include_str!("../web/help.html")),
            ("hmi-cip.js", include_str!("../web/hmi-cip.js")),
            ("hmi-edit.html", include_str!("../web/hmi-edit.html")),
            (
                "hmi-edit-shell.js",
                include_str!("../web/hmi-edit-shell.js"),
            ),
            (
                "hmi-edit-theme.js",
                include_str!("../web/hmi-edit-theme.js"),
            ),
            (
                "hmi-edit-assist.js",
                include_str!("../web/hmi-edit-assist.js"),
            ),
            (
                "hmi-edit-package.js",
                include_str!("../web/hmi-edit-package.js"),
            ),
            (
                "hmi-edit-script.js",
                include_str!("../web/hmi-edit-script.js"),
            ),
            ("hmi-edit-test.js", include_str!("../web/hmi-edit-test.js")),
            ("hmi-edit-menu.js", include_str!("../web/hmi-edit-menu.js")),
            (
                "hmi-edit-period.js",
                include_str!("../web/hmi-edit-period.js"),
            ),
            (
                "hmi-faceplates-cm.js",
                include_str!("../web/hmi-faceplates-cm.js"),
            ),
            ("hmi-layout.html", include_str!("../web/hmi-layout.html")),
            ("hmi-layout.js", include_str!("../web/hmi-layout.js")),
            ("hmi-menu.js", include_str!("../web/hmi-menu.js")),
            ("hmi-package.js", include_str!("../web/hmi-package.js")),
            ("hmi-pipes.js", include_str!("../web/hmi-pipes.js")),
            ("hmi-unit.js", include_str!("../web/hmi-unit.js")),
            ("hmi-expr.js", include_str!("../web/hmi-expr.js")),
            ("hmi-period.js", include_str!("../web/hmi-period.js")),
            ("hmi-render.js", include_str!("../web/hmi-render.js")),
            ("hmi-script.js", include_str!("../web/hmi-script.js")),
            ("hmi-symbols.js", include_str!("../web/hmi-symbols.js")),
            ("hmi-tagnames.js", include_str!("../web/hmi-tagnames.js")),
            ("hmi-web.js", include_str!("../web/hmi-web.js")),
            (
                "hmi-symbols-pm.js",
                include_str!("../web/hmi-symbols-pm.js"),
            ),
            ("hmi-valve.js", include_str!("../web/hmi-valve.js")),
            ("hmi-template.js", include_str!("../web/hmi-template.js")),
            ("mqtt.html", include_str!("../web/mqtt.html")),
            ("eng-mqtt.js", include_str!("../web/eng-mqtt.js")),
            ("ide.html", include_str!("../web/ide.html")),
            ("ide.js", include_str!("../web/ide.js")),
            ("ide-deploy.js", include_str!("../web/ide-deploy.js")),
            ("ide-frame.js", include_str!("../web/ide-frame.js")),
            ("ide-visuals.js", include_str!("../web/ide-visuals.js")),
            ("eng-snmp.js", include_str!("../web/eng-snmp.js")),
            ("login.html", include_str!("../web/login.html")),
            ("login-flow.js", include_str!("../web/login-flow.js")),
            ("mail.html", include_str!("../web/mail.html")),
            ("notices.html", include_str!("../web/notices.html")),
            ("notices.js", include_str!("../web/notices.js")),
            ("operate.js", include_str!("../web/operate.js")),
            ("eng-opcua.js", include_str!("../web/eng-opcua.js")),
            ("eng-fetch.js", include_str!("../web/eng-fetch.js")),
            ("eng-operate.js", include_str!("../web/eng-operate.js")),
            ("packages.html", include_str!("../web/packages.html")),
            (
                "parameter-sets.html",
                include_str!("../web/parameter-sets.html"),
            ),
            ("parameters.html", include_str!("../web/parameters.html")),
            ("recipes.html", include_str!("../web/recipes.html")),
            ("rights.html", include_str!("../web/rights.html")),
            ("roles.html", include_str!("../web/roles.html")),
            ("screenshot.js", include_str!("../web/screenshot.js")),
            (
                "screenshot-mail.js",
                include_str!("../web/screenshot-mail.js"),
            ),
            ("screenshots.html", include_str!("../web/screenshots.html")),
            ("script-memory.js", include_str!("../web/script-memory.js")),
            ("procedures.js", include_str!("../web/procedures.js")),
            (
                "eng-procedures.js",
                include_str!("../web/eng-procedures.js"),
            ),
            (
                "hmi-edit-procedure.js",
                include_str!("../web/hmi-edit-procedure.js"),
            ),
            ("session.js", include_str!("../web/session.js")),
            ("simulation.html", include_str!("../web/simulation.html")),
            ("station.html", include_str!("../web/station.html")),
            ("station-pane.js", include_str!("../web/station-pane.js")),
            ("stations.html", include_str!("../web/stations.html")),
            ("system.html", include_str!("../web/system.html")),
            ("system-broker.js", include_str!("../web/system-broker.js")),
            (
                "system-network.js",
                include_str!("../web/system-network.js"),
            ),
            (
                "system-visuals.js",
                include_str!("../web/system-visuals.js"),
            ),
            ("users.html", include_str!("../web/users.html")),
            ("workspaces.js", include_str!("../web/workspaces.js")),
            ("i18n.js", JS),
        ];
        let mut unknown = Vec::new();
        for (name, src) in pages.iter().chain(crate::devices::SCRIPTS).copied() {
            for pat in [
                "T('",
                "I18n.t('",
                "data-i18n=\"",
                "data-i18n-ph=\"",
                "data-i18n-title=\"",
                "data-i18n-label=\"",
            ] {
                let mut rest = src;
                while let Some(i) = rest.find(pat) {
                    let before = &rest[..i];
                    rest = &rest[i + pat.len()..];
                    if pat == "T('" {
                        // The global T itself, not e.g. getT('.
                        let prev = before.chars().next_back().unwrap_or(' ');
                        if prev.is_ascii_alphanumeric() || prev == '_' || prev == '$' || prev == '.'
                        {
                            continue;
                        }
                    }
                    let end = rest.find(['\'', '"']).unwrap_or(0);
                    let key = &rest[..end];
                    // Skip dynamic keys such as t('level.' + x).
                    let next = rest[end + 1..].trim_start();
                    let dynamic = next.starts_with('+');
                    if !dynamic && !key.is_empty() && !known.contains(key) {
                        unknown.push(format!("{name}: {key}"));
                    }
                }
            }
        }
        assert!(unknown.is_empty(), "keys missing in en.json: {unknown:?}");
    }

    #[test]
    fn resolves_with_fallback_and_merges_local_files() {
        let dir = std::env::temp_dir().join(format!("skipper-i18n-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(
            dir.join("de.json"),
            r#"{"_meta":{"name":"Deutsch"},"common":{"cancel":"Abbrechen"}}"#,
        );
        let _ = std::fs::write(dir.join("nl.json"), r#"{"common":{"cancel":"Stoppen"}}"#);
        let c = Catalogs::load(&I18nConfig {
            default_language: Some("NL".into()),
            dir: Some(dir.clone()),
        });
        let _ = std::fs::remove_dir_all(&dir);
        let Ok(c) = c else {
            panic!("load failed");
        };
        assert_eq!(c.default_language(), Some("nl"));
        let (l, de) = c.resolve("de-AT").unwrap_or_default();
        assert_eq!(l, "de");
        assert_eq!(de.pointer("/common/cancel"), Some(&json!("Abbrechen")));
        assert_eq!(
            de.pointer("/common/save"),
            builtin("en").pointer("/common/save"),
            "untranslated keys fall back to English"
        );
        let (_, nl) = c.resolve("nl").unwrap_or_default();
        assert_eq!(nl.pointer("/common/cancel"), Some(&json!("Stoppen")));
        assert_eq!(
            nl.pointer("/common/save"),
            builtin("nl").pointer("/common/save")
        );
        assert!(c.resolve("fr").is_none());
        assert_eq!(c.languages()[0]["code"], "en");
    }
}
