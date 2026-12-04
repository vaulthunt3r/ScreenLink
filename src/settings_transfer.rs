//! Explicit settings files contain preferences only. Identity and trust are separate.
use crate::config::Config;
use serde::{Deserialize, Serialize};
use std::{
    io::{Read, Write},
    path::Path,
};
const LIMIT: u64 = 4 * 1024 * 1024;
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Export {
    format: String,
    version: u32,
    config: Config,
}
fn validate(config: &Config) -> Result<(), String> {
    if config.schema != 1 {
        return Err("Неизвестная версия настроек".into());
    }
    config.layout.validate()?;
    config.hotkeys.validate()?;
    config.navigation.validate(config.hotkeys)?;
    if config.port == 0
        || config
            .addresses
            .iter()
            .any(|s| s.parse().map_or(true, |ip| !crate::lan::is_lan_ip(ip)))
    {
        return Err("Некорректный порт или локальный IP в настройках".into());
    }
    if config.screen_names.iter().any(|(key, name)| {
        key.len() > 512 || name.chars().count() > 48 || name.chars().any(char::is_control)
    }) || config
        .screen_numbers
        .iter()
        .any(|(key, n)| key.len() > 512 || *n == 0)
    {
        return Err("Некорректное имя или номер экрана в настройках".into());
    }
    Ok(())
}
pub fn export(config: &Config, path: &Path) -> Result<(), String> {
    validate(config)?;
    let bytes = serde_json::to_vec_pretty(&Export {
        format: "native-kvm-settings".into(),
        version: 1,
        config: config.clone(),
    })
    .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > LIMIT {
        return Err("Файл настроек больше 4 МиБ".into());
    }
    // The file picker obtains overwrite consent for this exact destination.
    let temporary = path.with_extension(format!("json.{}.tmp", std::process::id()));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)
        .map_err(|e| format!("Экспорт настроек: {e}"))?;
    let written = file.write_all(&bytes).and_then(|()| file.sync_all());
    drop(file);
    let result = written.and_then(|()| std::fs::rename(&temporary, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result.map_err(|e| format!("Экспорт настроек: {e}"))
}
pub fn import(path: &Path) -> Result<Config, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("Импорт настроек: {e}"))?;
    let mut bytes = Vec::new();
    file.take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Импорт настроек: {e}"))?;
    if bytes.len() as u64 > LIMIT {
        return Err("Файл настроек больше 4 МиБ".into());
    }
    let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
    let mut value: Export =
        serde_json::from_slice(bytes).map_err(|e| format!("Файл настроек: {e}"))?;
    if value.format != "native-kvm-settings" || value.version != 1 {
        return Err("Это не поддерживаемый экспорт настроек ScreenLink".into());
    }
    value.config.navigation = value
        .config
        .navigation
        .with_default_pause(value.config.hotkeys);
    validate(&value.config)?;
    value.config.layout.migrate_row();
    value.config.ensure_screen_numbers();
    Ok(value.config)
}
/// Complete disk validation and backup before touching running sessions.
pub fn commit(current: &Config, next: &Config, path: &Path) -> Result<(), String> {
    validate(next)?;
    export(current, &path.with_extension("before-import.json"))?;
    next.save(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn export_roundtrips_preferences_and_invalid_import_preserves_saved_settings() {
        let dir = std::env::temp_dir().join(format!("kvm-transfer-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let config = Config {
            language: crate::i18n::Language::Russian,
            source_enabled: true,
            ..Config::default()
        };
        let path = dir.join("export.json");
        export(&config, &path).unwrap();
        let next = import(&path).unwrap();
        assert!(next.source_enabled);
        assert_eq!(next.language, config.language);
        let json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(json.as_object().unwrap().len(), 3);
        assert!(json["config"].get("identity").is_none());
        let live = dir.join("settings.json");
        let old = Config::default();
        old.save(&live).unwrap();
        commit(&old, &next, &live).unwrap();
        assert_eq!(Config::load(&live).unwrap().language, config.language);
        assert_eq!(
            import(&live.with_extension("before-import.json"))
                .unwrap()
                .language,
            old.language
        );
        let before = std::fs::read(&live).unwrap();
        let mut invalid = config.clone();
        invalid.port = 0;
        assert!(commit(&config, &invalid, &live).is_err());
        assert_eq!(std::fs::read(&live).unwrap(), before);
        let mut corrupted = json;
        corrupted["config"]["navigation"]["next"] =
            corrupted["config"]["navigation"]["previous"].clone();
        std::fs::write(&path, serde_json::to_vec(&corrupted).unwrap()).unwrap();
        assert!(import(&path).is_err());
        std::fs::write(&path, br#"{"format":"other","version":5}"#).unwrap();
        assert!(import(&path).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
