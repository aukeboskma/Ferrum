//! Translatable texts in the configuration.
//!
//! A text an engineer types (an object description, an alarm message, a step text)
//! has one *base* text, written in the project's base language, plus optional
//! translations keyed by language tag (`nl`, `de`, `pt-BR`, ...). The base text is
//! what every existing tool shows; a user interface in another language picks the
//! translation and falls back to the base text.
//!
//! ```json
//! { "description": "Feed pump", "description_i18n": { "nl": "Voedingspomp" } }
//! ```

use std::collections::BTreeMap;

/// Translations of one text, keyed by language tag.
pub type Translations = BTreeMap<String, String>;

/// Normalise a language tag: trimmed, `_` becomes `-`, the language lower case and
/// a region upper case (`pt_br` -> `pt-BR`). `None` for anything that is not a
/// plausible BCP 47 tag (letters, digits and `-`, at most 35 characters).
pub fn normalize_lang(tag: &str) -> Option<String> {
    let tag = tag.trim().replace('_', "-");
    if tag.is_empty()
        || tag.len() > 35
        || !tag.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        return None;
    }
    let mut parts = tag.split('-').filter(|p| !p.is_empty());
    let first = parts.next()?.to_ascii_lowercase();
    if !(2..=8).contains(&first.len()) || !first.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let mut out = first;
    for p in parts {
        out.push('-');
        if p.len() == 2 && p.chars().all(|c| c.is_ascii_alphabetic()) {
            out.push_str(&p.to_ascii_uppercase());
        } else {
            out.push_str(&p.to_ascii_lowercase());
        }
    }
    Some(out)
}

/// The languages to try for `lang`, most specific first: `nl-BE` -> `nl-BE`, `nl`.
pub fn lang_chain(lang: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = lang.to_string();
    loop {
        if !cur.is_empty() && !out.contains(&cur) {
            out.push(cur.clone());
        }
        match cur.rfind('-') {
            Some(i) => cur.truncate(i),
            None => break,
        }
    }
    out
}

/// The text for `lang`: the translation for the language or its parent language,
/// otherwise the base text.
pub fn pick<'a>(base: &'a str, translations: &'a Translations, lang: &str) -> &'a str {
    lang_chain(lang)
        .iter()
        .find_map(|l| translations.get(l).filter(|t| !t.is_empty()))
        .map_or(base, String::as_str)
}

/// Drop empty translations and normalise the keys. Errors name the bad keys.
pub fn clean(translations: &Translations) -> Result<Translations, Vec<String>> {
    let mut out = Translations::new();
    let mut bad = Vec::new();
    for (k, v) in translations {
        match normalize_lang(k) {
            Some(l) if !v.trim().is_empty() => {
                out.insert(l, v.clone());
            }
            Some(_) => {}
            None => bad.push(k.clone()),
        }
    }
    if bad.is_empty() {
        Ok(out)
    } else {
        Err(bad)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_tags() {
        assert_eq!(normalize_lang("NL").as_deref(), Some("nl"));
        assert_eq!(normalize_lang("pt_br").as_deref(), Some("pt-BR"));
        assert_eq!(normalize_lang("zh-Hant-TW").as_deref(), Some("zh-hant-TW"));
        assert_eq!(normalize_lang("").as_deref(), None);
        assert_eq!(normalize_lang("../etc").as_deref(), None);
        assert_eq!(normalize_lang("x").as_deref(), None);
    }

    #[test]
    fn picks_with_fallback() {
        let mut t = Translations::new();
        t.insert("nl".into(), "Voedingspomp".into());
        t.insert("de".into(), String::new());
        assert_eq!(pick("Feed pump", &t, "nl"), "Voedingspomp");
        assert_eq!(pick("Feed pump", &t, "nl-BE"), "Voedingspomp");
        assert_eq!(
            pick("Feed pump", &t, "de"),
            "Feed pump",
            "empty = untranslated"
        );
        assert_eq!(pick("Feed pump", &t, "en"), "Feed pump");
        assert_eq!(
            lang_chain("zh-hant-TW"),
            vec!["zh-hant-TW", "zh-hant", "zh"]
        );
    }

    #[test]
    fn cleans() {
        let mut t = Translations::new();
        t.insert("NL".into(), "x".into());
        t.insert("de".into(), " ".into());
        assert_eq!(clean(&t).map(|c| c.len()), Ok(1));
        t.insert("../".into(), "y".into());
        assert!(clean(&t).is_err());
    }
}
