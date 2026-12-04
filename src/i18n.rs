//! Translate application-owned copy at presentation time. User names and edit fields
//! are rendered verbatim. Worker messages remain canonical, so switching language
//! also updates existing statuses without restarting sessions.
use serde::{Deserialize, Serialize};
use std::{borrow::Cow, collections::HashMap, sync::OnceLock};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Language {
    #[default]
    #[serde(rename = "en")]
    English,
    #[serde(rename = "ru")]
    Russian,
}
struct Catalog {
    exact: HashMap<String, String>,
    templates: Vec<(String, String)>,
}
fn catalog() -> &'static Catalog {
    static CATALOG: OnceLock<Catalog> = OnceLock::new();
    CATALOG.get_or_init(|| {
        let entries: HashMap<String, String> = serde_json::from_str(include_str!("i18n/en.json"))
            .expect("valid bundled language catalog");
        let mut templates = Vec::new();
        let mut exact = HashMap::new();
        for (key, value) in entries {
            if key.contains("{}") {
                templates.push((key, value));
            } else {
                exact.insert(key, value);
            }
        }
        templates.sort_by_key(|(key, _)| {
            std::cmp::Reverse((key.split("{}").next().unwrap().len(), key.len()))
        });
        Catalog { exact, templates }
    })
}
fn captures<'a>(pattern: &str, text: &'a str) -> Option<Vec<&'a str>> {
    let parts: Vec<_> = pattern.split("{}").collect();
    let mut rest = text.strip_prefix(parts[0])?;
    let mut values = Vec::with_capacity(parts.len() - 1);
    for (i, separator) in parts.iter().enumerate().skip(1) {
        if i == parts.len() - 1 {
            values.push(rest.strip_suffix(separator)?);
            return Some(values);
        }
        let position = rest.find(separator)?;
        values.push(&rest[..position]);
        rest = &rest[position + separator.len()..];
    }
    None
}
fn nested(key: &str, index: usize) -> bool {
    match key {
        "Буфер доступен: {} из {} ПК · {}" => index == 2,
        "Подключение к {}: {}"
        | "Порт {}: {}"
        | "Автопоиск на {}: {}"
        | "Не удалось слушать {}: {}" => index == 1,
        "Перемещение: {}  ·  место {} → {}"
        | "Экран {} · {}"
        | "Отчёт сохранён: {}"
        | "Настройки экспортированы: {}"
        | "Порт {} занят: {} (PID {}). Закройте эту программу."
        | "Управление: {}" => false,
        _ => index == 0,
    }
}
impl Language {
    pub fn saved() -> Self {
        crate::config::Config::load(&crate::config::Config::path())
            .map_or(Self::default(), |config| config.language)
    }
    pub fn text<'a>(self, text: &'a str) -> Cow<'a, str> {
        self.translate(text, 0)
    }
    fn translate<'a>(self, text: &'a str, depth: u8) -> Cow<'a, str> {
        if self == Self::Russian
            || depth > 4
            || !text.chars().any(|c| ('\u{0400}'..='\u{04ff}').contains(&c))
        {
            return Cow::Borrowed(text);
        }
        let catalog = catalog();
        if let Some(translated) = catalog.exact.get(text) {
            return Cow::Borrowed(translated);
        }
        for (key, translation) in &catalog.templates {
            if let Some(values) = captures(key, text) {
                let mut result = String::new();
                for (i, part) in translation.split("{}").enumerate() {
                    if i != 0 {
                        let value = values[i - 1];
                        if nested(key, i - 1) {
                            result.push_str(&self.translate(value, depth + 1));
                        } else {
                            result.push_str(value);
                        }
                    }
                    result.push_str(part);
                }
                return Cow::Owned(result);
            }
        }
        Cow::Borrowed(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catalog_preserves_placeholders_and_translates_all_entries() {
        let entries: HashMap<String, String> =
            serde_json::from_str(include_str!("i18n/en.json")).unwrap();
        for (key, value) in entries {
            assert_eq!(
                key.matches("{}").count(),
                value.matches("{}").count(),
                "{key}"
            );
            assert!(
                !value
                    .chars()
                    .any(|c| ('\u{0400}'..='\u{04ff}').contains(&c)),
                "{key}"
            );
            let ru = key.replace("{}", "123");
            assert_eq!(
                Language::English.text(&ru),
                value.replace("{}", "123"),
                "{key}"
            );
            assert_eq!(Language::Russian.text(&ru), ru);
        }
    }
    #[test]
    fn nested_errors_translate_but_names_paths_addresses_and_codes_are_preserved() {
        assert_eq!(
            Language::English
                .text("Подключение к 192.168.50.17:48800: Соседний ПК закрыл соединение"),
            "Connecting to 192.168.50.17:48800: The other PC closed the connection"
        );
        assert_eq!(
            Language::English.text("Экран 7 · Настройки"),
            "Screen 7 · Настройки"
        );
        assert_eq!(
            Language::English.text("Управление: Мой ПК {test}"),
            "Control: Мой ПК {test}"
        );
        assert_eq!(
            Language::English.text("Отчёт сохранён: D:\\Отчёты\\Настройки.json"),
            "Report saved: D:\\Отчёты\\Настройки.json"
        );
        assert_eq!(Language::English.text("ABCD 0123 4567"), "ABCD 0123 4567");
        assert_eq!(
            Language::English.text("Unknown OS error: 10013"),
            "Unknown OS error: 10013"
        );
    }
}
