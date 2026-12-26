//! Help: the manual of `docs/`, in the browser. The same files are on GitHub.
//!
//! | Route                     | Role   | What                                              |
//! |---------------------------|--------|---------------------------------------------------|
//! | `GET /help`, `/help/{..}` | viewer | Screen; `/help/alarms` is `docs/help/<lang>/alarms.md`, `/help/docs/mail` is `docs/mail.md` |
//! | `GET /help?screen=/trend` | viewer | The page about that screen                         |
//! | `GET /help-button.js`     | -      | The button *?* and F1 on every screen              |
//! | `GET /help/images/{name}` | viewer | Pictures of `docs/images`                          |
//! | `GET /api/help`           | viewer | Contents, in the language `lang`                   |
//! | `GET /api/help/page`      | viewer | One page as HTML: `name` or `screen`, and `lang`   |
//! | `GET /api/help/search`    | viewer | Sections with every word of `q`                    |
//!
//! `build.rs` puts the files in the program, so the help works without internet and always
//! belongs to the version that runs. The contents are the lists of links in
//! `docs/help/<lang>/README.md`. A page names its screens in a comment, which GitHub hides:
//! `<!-- screens: /alarms -->`. How to write a page: `docs/help/README.md`.

use crate::api::{require, ApiState};
use crate::auth::Role;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use pulldown_cmark::{html, CowStr, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use serde::Deserialize;
use serde_json::{json, Value};
use skipper_core::i18n::lang_chain;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

include!(concat!(env!("OUT_DIR"), "/help_files.rs"));

type St = Arc<ApiState>;

const LANGS: &[&str] = &["en", "nl"];
const GITHUB: &str = "https://github.com/aukeboskma/Skipper/blob/main/";
const MAX_FOUND: usize = 40;

pub fn routes() -> Router<St> {
    Router::new()
        .route("/help", get(screen))
        .route("/help/{*page}", get(screen))
        .route("/help/images/{name}", get(image))
        .route("/help-button.js", get(button))
        .route("/api/help", get(contents))
        .route("/api/help/page", get(page))
        .route("/api/help/search", get(search))
}

async fn screen(State(st): State<St>, headers: HeaderMap) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    Html(include_str!("../web/help.html")).into_response()
}

async fn button() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        include_str!("../web/help-button.js"),
    )
}

async fn image(State(st): State<St>, headers: HeaderMap, Path(name): Path<String>) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    match IMAGES.iter().find(|(n, _)| *n == name) {
        Some((_, bytes)) => (
            [
                (header::CONTENT_TYPE, picture_type(&name)),
                (header::CACHE_CONTROL, "private, max-age=3600"),
            ],
            *bytes,
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

fn picture_type(name: &str) -> &'static str {
    if name.ends_with(".svg") {
        "image/svg+xml"
    } else {
        "image/png"
    }
}

#[derive(Deserialize)]
struct Ask {
    #[serde(default)]
    lang: String,
    #[serde(default)]
    name: String,
    screen: Option<String>,
    #[serde(default)]
    q: String,
}

async fn contents(State(st): State<St>, headers: HeaderMap, Query(ask): Query<Ask>) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    let lang = language(&ask.lang);
    let more: Vec<Value> = PAGES
        .iter()
        .filter(|(path, _)| !path.contains('/'))
        .map(|(path, text)| json!({ "href": address(path), "title": title(text) }))
        .collect();
    Json(json!({ "lang": lang, "groups": groups(lang), "more": more })).into_response()
}

async fn page(State(st): State<St>, headers: HeaderMap, Query(ask): Query<Ask>) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    let lang = language(&ask.lang);
    let found = match &ask.screen {
        Some(s) => for_screen(lang, s).or_else(|| find(lang, "")),
        None => find(lang, &ask.name),
    };
    match found {
        Some((path, text)) => Json(json!({
            "href": address(path),
            "title": title(text),
            "html": to_html(path, text),
            "github": format!("{GITHUB}docs/{path}"),
        }))
        .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn search(State(st): State<St>, headers: HeaderMap, Query(ask): Query<Ask>) -> Response {
    if let Err(r) = require(&st, &headers, Role::Viewer) {
        return r;
    }
    Json(look_for(language(&ask.lang), &ask.q)).into_response()
}

/// The language of the help for a user with this language: English when there is none.
fn language(lang: &str) -> &'static str {
    let chain = lang_chain(lang);
    LANGS
        .iter()
        .find(|l| chain.iter().any(|c| c == *l))
        .unwrap_or(&"en")
}

type Page = (&'static str, &'static str);

fn file(path: &str) -> Option<Page> {
    PAGES.iter().find(|(p, _)| *p == path).copied()
}

/// `alarms` is a page of the help, `docs/mail` one of the documentation, empty the start.
fn find(lang: &str, name: &str) -> Option<Page> {
    match name.trim_matches('/') {
        "" => file(&format!("help/{lang}/README.md")),
        name => match name.strip_prefix("docs/") {
            Some(doc) => file(&format!("{doc}.md")).filter(|(p, _)| !p.contains('/')),
            None => file(&format!("help/{lang}/{name}.md")),
        },
    }
}

/// The screens in `<!-- screens: /alarms /#audit -->`.
fn screens(text: &str) -> impl Iterator<Item = &str> {
    text.split_once("<!-- screens:")
        .and_then(|(_, rest)| rest.split_once("-->"))
        .map_or("", |(list, _)| list)
        .split_whitespace()
}

fn for_screen(lang: &str, screen: &str) -> Option<Page> {
    let folder = format!("help/{lang}/");
    PAGES
        .iter()
        .find(|(p, text)| p.starts_with(&folder) && screens(text).any(|s| s == screen))
        .copied()
}

fn is_screen(address: &str) -> bool {
    for_screen("en", address).is_some()
}

/// Address in the browser of a file below `docs/`.
fn address(path: &str) -> String {
    let name = path.trim_end_matches(".md");
    match name.strip_prefix("help/").and_then(|r| r.split_once('/')) {
        Some((_, "README")) => "/help".into(),
        Some((_, page)) => format!("/help/{page}"),
        None => format!("/help/docs/{name}"),
    }
}

fn parser(text: &str) -> Parser<'_> {
    Parser::new_ext(text, Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH)
}

fn title(text: &str) -> &str {
    text.lines()
        .find_map(|l| l.strip_prefix("# "))
        .unwrap_or_default()
}

/// The start page's headings with the links below them.
fn groups(lang: &str) -> Vec<Value> {
    let Some((path, text)) = find(lang, "") else {
        return Vec::new();
    };
    let mut out: Vec<(String, Vec<Value>)> = Vec::new();
    let (mut heading, mut link) = (false, None);
    let mut label = String::new();
    for e in parser(text) {
        match e {
            Event::Start(Tag::Heading {
                level: HeadingLevel::H2,
                ..
            }) => {
                heading = true;
                label.clear();
            }
            Event::End(TagEnd::Heading(HeadingLevel::H2)) => {
                heading = false;
                out.push((label.clone(), Vec::new()));
            }
            Event::Start(Tag::Link { dest_url, .. }) => {
                link = Some(target(path, &dest_url));
                label.clear();
            }
            Event::End(TagEnd::Link) => {
                if let (Some(href), Some((_, pages))) = (link.take(), out.last_mut()) {
                    pages.push(json!({ "href": href, "title": label }));
                }
            }
            Event::Text(t) | Event::Code(t) if heading || link.is_some() => label.push_str(&t),
            _ => {}
        }
    }
    out.retain(|(_, pages)| !pages.is_empty());
    out.into_iter()
        .map(|(title, pages)| json!({ "title": title, "pages": pages }))
        .collect()
}

/// `../../mail.md#rules` in the file `from` becomes a path below the repository, with `#rules`.
fn resolve(from: &str, link: &str) -> (String, String) {
    let (link, anchor) = link.split_at(link.find('#').unwrap_or(link.len()));
    let from = format!("docs/{from}");
    if link.is_empty() {
        return (from, anchor.into());
    }
    let mut parts: Vec<&str> = from.split('/').collect();
    parts.pop();
    for p in link.split('/') {
        match p {
            "." | "" => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    (parts.join("/"), anchor.into())
}

fn elsewhere(link: &str) -> bool {
    link.contains("://") || link.starts_with("mailto:")
}

/// The address in the browser of a link or picture in the file `from`.
fn target(from: &str, link: &str) -> String {
    if elsewhere(link) || link.starts_with('#') {
        return link.into();
    }
    let (path, anchor) = resolve(from, link);
    let below = path.strip_prefix("docs/").unwrap_or("");
    if let Some(name) = below.strip_prefix("images/") {
        return format!("/help/images/{name}");
    }
    if file(below).is_none() {
        return format!("{GITHUB}{path}{anchor}"); // source code and the like
    }
    // From one language to the other: the page remembers it.
    let lang = |p: &str| {
        p.strip_prefix("help/")
            .and_then(|r| r.split_once('/'))
            .map(|x| x.0.to_string())
    };
    let change = lang(from).is_some() && lang(below).is_some() && lang(from) != lang(below);
    let query = match lang(below) {
        Some(l) if change => format!("?lang={l}"),
        _ => String::new(),
    };
    format!("{}{query}{anchor}", address(below))
}

/// The names GitHub gives to headings, so that `page.md#a-heading` works in both places.
#[derive(Default)]
struct Slugs(HashMap<String, usize>);

impl Slugs {
    fn next(&mut self, heading: &str) -> String {
        let slug: String = heading
            .to_lowercase()
            .chars()
            .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
            .map(|c| if c == ' ' { '-' } else { c })
            .collect();
        let n = self.0.entry(slug.clone()).or_default();
        *n += 1;
        match *n {
            1 => slug,
            n => format!("{slug}-{}", n - 1),
        }
    }
}

/// Text of the events up to the end of a heading.
fn plain(events: &[Event<'_>]) -> String {
    let mut out = String::new();
    for e in events {
        match e {
            Event::End(TagEnd::Heading(_)) => break,
            Event::Text(t) | Event::Code(t) => out.push_str(t),
            _ => {}
        }
    }
    out
}

fn to_html(path: &str, text: &str) -> String {
    let events: Vec<Event<'_>> = parser(text).collect();
    let mut slugs = Slugs::default();
    let mut in_link = false;
    let mut out = Vec::with_capacity(events.len());
    for (i, e) in events.iter().enumerate() {
        out.push(match e.clone() {
            Event::Start(Tag::Heading {
                level,
                classes,
                attrs,
                ..
            }) => Event::Start(Tag::Heading {
                level,
                id: Some(slugs.next(&plain(&events[i..])).into()),
                classes,
                attrs,
            }),
            Event::Start(Tag::Link {
                link_type,
                dest_url,
                title,
                id,
            }) => {
                in_link = true;
                Event::Start(Tag::Link {
                    link_type,
                    dest_url: target(path, &dest_url).into(),
                    title,
                    id,
                })
            }
            Event::End(TagEnd::Link) => {
                in_link = false;
                Event::End(TagEnd::Link)
            }
            Event::Start(Tag::Image {
                link_type,
                dest_url,
                title,
                id,
            }) => Event::Start(Tag::Image {
                link_type,
                dest_url: target(path, &dest_url).into(),
                title,
                id,
            }),
            // The address of a screen opens it. On GitHub it stays plain text.
            Event::Code(t) if !in_link && is_screen(&t) => Event::InlineHtml(CowStr::from(
                format!("<a class=\"screen\" href=\"{t}\"><code>{t}</code></a>"),
            )),
            // Comments, and HTML that is only meant for GitHub.
            Event::Html(_) | Event::InlineHtml(_) => continue,
            e => e,
        });
    }
    let mut to = String::new();
    html::push_html(&mut to, out.into_iter());
    to
}

/// A heading with the text below it.
struct Section {
    path: &'static str,
    page: &'static str,
    heading: String,
    anchor: String,
    text: String,
}

fn sections() -> &'static [Section] {
    static ALL: OnceLock<Vec<Section>> = OnceLock::new();
    ALL.get_or_init(|| PAGES.iter().flat_map(|p| split(*p)).collect())
}

fn split((path, text): Page) -> Vec<Section> {
    let events: Vec<Event<'_>> = parser(text).collect();
    let mut slugs = Slugs::default();
    let mut out: Vec<Section> = Vec::new();
    let mut in_heading = false;
    for (i, e) in events.iter().enumerate() {
        match e {
            Event::Start(Tag::Heading { .. }) => {
                let heading = plain(&events[i..]);
                in_heading = true;
                out.push(Section {
                    path,
                    page: title(text),
                    anchor: slugs.next(&heading),
                    heading,
                    text: String::new(),
                });
            }
            Event::End(TagEnd::Heading(_)) => in_heading = false,
            Event::Text(t) | Event::Code(t) if !in_heading => {
                if let Some(s) = out.last_mut() {
                    s.text.push_str(t);
                }
            }
            Event::SoftBreak
            | Event::HardBreak
            | Event::End(TagEnd::Paragraph | TagEnd::Item | TagEnd::TableCell) => {
                if let Some(s) = out.last_mut().filter(|s| !s.text.ends_with(' ')) {
                    s.text.push(' ');
                }
            }
            _ => {}
        }
    }
    out
}

/// Sections with every word of `q`, the ones with a word in a title first, and the help
/// before the documentation.
fn look_for(lang: &str, q: &str) -> Vec<Value> {
    let words: Vec<String> = q.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return Vec::new();
    }
    let own = format!("help/{lang}/");
    let mut found: Vec<(usize, &Section)> = sections()
        .iter()
        .filter(|s| s.path.starts_with(&own) || !s.path.contains('/'))
        .filter(|s| !s.path.ends_with("README.md")) // only links to the others
        .filter_map(|s| {
            let (heading, page) = (s.heading.to_lowercase(), s.page.to_lowercase());
            let text = s.text.to_lowercase();
            let mut score = if s.path.contains('/') { 0 } else { 5 };
            for w in &words {
                score += if heading.contains(w) {
                    0
                } else if text.contains(w) {
                    2
                } else if page.contains(w) {
                    3
                } else {
                    return None;
                };
            }
            Some((score, s))
        })
        .collect();
    found.sort_by_key(|(score, _)| *score);
    found
        .into_iter()
        .take(MAX_FOUND)
        .map(|(_, s)| {
            json!({
                "href": format!("{}#{}", address(s.path), s.anchor),
                "page": s.page,
                "heading": s.heading,
                "text": excerpt(&s.text, &words),
            })
        })
        .collect()
}

/// About 180 characters around the first word that is in the text.
fn excerpt(text: &str, words: &[String]) -> String {
    let chars: Vec<char> = text.trim().chars().collect();
    let lower: String = chars
        .iter()
        .map(|c| c.to_lowercase().next().unwrap_or(*c))
        .collect();
    let at = words
        .iter()
        .filter_map(|w| lower.find(w.as_str()))
        .min()
        .map_or(0, |byte| lower[..byte].chars().count());
    let mut from = at.saturating_sub(60);
    while from > 0 && !chars[from - 1].is_whitespace() {
        from -= 1;
    }
    let to = (from + 180).min(chars.len());
    let middle: String = chars[from..to].iter().collect();
    format!(
        "{}{}{}",
        if from > 0 { "… " } else { "" },
        middle.trim(),
        if to < chars.len() { " …" } else { "" }
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn names(lang: &str) -> BTreeSet<&'static str> {
        let folder = format!("help/{lang}/");
        PAGES
            .iter()
            .filter_map(|(p, _)| p.strip_prefix(folder.as_str()))
            .collect()
    }

    #[test]
    fn every_language_has_the_same_pages_screens_and_contents() {
        for lang in LANGS {
            assert_eq!(names(lang), names("en"), "{lang}");
            let mut listed = BTreeSet::from(["/help".to_string()]);
            for g in groups(lang) {
                for p in g["pages"].as_array().into_iter().flatten() {
                    listed.insert(p["href"].as_str().unwrap_or_default().to_string());
                }
            }
            for name in names(lang) {
                let path = format!("help/{lang}/{name}");
                let own: Vec<_> = file(&path)
                    .map(|p| screens(p.1).collect())
                    .unwrap_or_default();
                let english: Vec<_> = file(&format!("help/en/{name}"))
                    .map(|p| screens(p.1).collect())
                    .unwrap_or_default();
                assert_eq!(own, english, "screens of {path}");
                assert!(
                    listed.contains(&address(&path)),
                    "{path} is not in the contents (README.md)"
                );
            }
        }
    }

    /// Of the whole manual: every link to a page, heading or picture goes somewhere.
    #[test]
    fn links_go_somewhere() {
        let anchors: BTreeSet<(&str, &str)> = sections()
            .iter()
            .map(|s| (s.path, s.anchor.as_str()))
            .collect();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut wrong = Vec::new();
        for (path, text) in PAGES {
            for e in parser(text) {
                let (Event::Start(Tag::Link { dest_url, .. })
                | Event::Start(Tag::Image { dest_url, .. })) = e
                else {
                    continue;
                };
                if elsewhere(&dest_url) {
                    continue;
                }
                let (to, anchor) = resolve(path, &dest_url);
                let doc = to.strip_prefix("docs/").and_then(file);
                let known = match (doc, anchor.strip_prefix('#')) {
                    (Some((doc, _)), Some(a)) => anchors.contains(&(doc, a)),
                    _ => root.join(&to).exists(),
                };
                if !known {
                    wrong.push(format!("{path}: {dest_url}"));
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    #[test]
    fn links_become_addresses() {
        let t = |link| target("help/en/alarms.md", link);
        assert_eq!(t("trends.md"), "/help/trends");
        assert_eq!(t("README.md"), "/help");
        assert_eq!(t("../nl/alarms.md"), "/help/alarms?lang=nl");
        assert_eq!(t("../../mail.md#rules"), "/help/docs/mail#rules");
        assert_eq!(t("../../images/mail.png"), "/help/images/mail.png");
        assert_eq!(t("#shelving"), "#shelving");
        assert_eq!(t("https://example.com/a"), "https://example.com/a");
        assert_eq!(t("../../../README.md"), format!("{GITHUB}README.md"));
    }

    #[test]
    fn pages_become_html() {
        let html = to_html(
            "help/en/x.md",
            "# A & B\n<!-- screens: /x -->\n\n## C d?\n\n## C d\n\n`/alarms` `<b>` <script>\n",
        );
        assert!(html.contains("<h1 id=\"a--b\">A &amp; B</h1>"), "{html}");
        assert!(html.contains("<h2 id=\"c-d-1\">"), "{html}");
        assert!(
            html.contains("href=\"/alarms\"><code>/alarms</code>"),
            "{html}"
        );
        assert!(html.contains("<code>&lt;b&gt;</code>"), "{html}");
        assert!(!html.contains("script") && !html.contains("<!--"), "{html}");
    }

    #[test]
    fn a_screen_has_its_page_in_the_language_of_the_user() {
        assert_eq!(
            for_screen(language("nl-BE"), "/alarms").map(|p| p.0),
            Some("help/nl/alarms.md")
        );
        assert_eq!(language("fr"), "en");
        assert!(find("en", "../../README").is_none());
        assert!(find("en", "docs/help/en/alarms").is_none());
    }

    #[test]
    fn searching_finds_the_heading_first() {
        let found = look_for("nl", "alarm onderdrukken");
        assert!(found[0]["href"]
            .as_str()
            .is_some_and(|h| h.starts_with("/help/alarms#")));
        assert!(look_for("en", " ").is_empty());
        assert!(look_for("en", "alarm zzzz").is_empty());
        // Characters of more than one byte around the place must not break it.
        let words = ["é".to_string()];
        assert!(excerpt(&"ÀİΣ x é ".repeat(60), &words).contains('é'));
    }
}
