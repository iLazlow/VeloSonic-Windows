//! The iOS `Localizable.strings` files, embedded unchanged and looked up by the same keys.
use std::collections::HashMap;
use std::sync::OnceLock;

macro_rules! tables {
    ($($name:literal),*) => {
        &[$(($name, include_str!(concat!("../assets/l10n/", $name, ".strings")))),*]
    };
}

const TABLES: &[(&str, &str)] = tables!(
    "ar", "cs", "de", "el", "en", "es", "fr", "hr", "hu", "it", "ja", "ko", "nl", "pl", "pt-BR",
    "pt-PT", "ro", "ru", "sr", "tr", "vi", "yi", "zh-Hans"
);

static CURRENT: OnceLock<HashMap<String, String>> = OnceLock::new();

/// Picks the best table for a Windows locale tag such as `de-DE` or `zh-CN`.
fn table_for(locale: &str) -> &'static str {
    let lower = locale.to_ascii_lowercase();
    let language = lower.split(['-', '_']).next().unwrap_or("en");
    let wanted = match language {
        "zh" => "zh-Hans",
        "pt" if lower.ends_with("br") => "pt-BR",
        "pt" => "pt-PT",
        other => other,
    };
    TABLES
        .iter()
        .find(|(name, _)| *name == wanted)
        .map_or("en", |(name, _)| name)
}

fn unescape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('u' | 'U') => {
                let hex: String = chars
                    .by_ref()
                    .filter(|c| *c != '{')
                    .take_while(|c| *c != '}')
                    .collect();
                if let Some(c) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                    out.push(c);
                }
            }
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

fn parse(text: &str) -> HashMap<String, String> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim().strip_prefix('"')?.strip_suffix("\";")?;
            let (key, value) = line.split_once("\" = \"")?;
            Some((key.to_string(), unescape(value)))
        })
        .collect()
}

fn load(locale: &str) -> HashMap<String, String> {
    let get = |name: &str| parse(TABLES.iter().find(|(n, _)| *n == name).unwrap().1);
    let mut map = get("en");
    let name = table_for(locale);
    if name != "en" {
        map.extend(get(name));
    }
    map
}

fn current() -> &'static HashMap<String, String> {
    CURRENT.get_or_init(|| {
        let locale = std::env::var("VELOSONIC_LANG")
            .ok()
            .or_else(sys_locale::get_locale)
            .unwrap_or_else(|| "en".into());
        load(&locale)
    })
}

/// The translation for `key`, or the key itself if it does not exist.
pub fn t(key: &'static str) -> &'static str {
    current().get(key).map_or(key, String::as_str)
}

/// `t` with `%@`, `%d` and `%lld` replaced in order.
pub fn tf(key: &'static str, args: &[&str]) -> String {
    let mut text = t(key).to_string();
    for arg in args {
        let found = ["%@", "%lld", "%d"]
            .iter()
            .filter_map(|spec| text.find(spec).map(|at| (at, spec.len())))
            .min();
        if let Some((at, len)) = found {
            text.replace_range(at..at + len, arg);
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_table_parses_and_covers_english() {
        let english = load("en-US");
        assert!(english.len() > 500);
        for (name, text) in TABLES {
            let table = parse(text);
            let missing = english.keys().filter(|k| !table.contains_key(*k)).count();
            assert_eq!(missing, 0, "{name} misses {missing} keys");
        }
    }

    #[test]
    fn locales_map_to_tables() {
        assert_eq!(table_for("de-AT"), "de");
        assert_eq!(table_for("zh-CN"), "zh-Hans");
        assert_eq!(table_for("pt-BR"), "pt-BR");
        assert_eq!(table_for("sv-SE"), "en");
    }
}
