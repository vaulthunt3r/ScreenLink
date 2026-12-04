use crate::display::Layout;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Config {
    pub schema: u32,
    pub layout: Layout,
    pub addresses: Vec<String>,
    pub clipboard_enabled: bool,
    #[serde(default)]
    pub close_to_tray: bool,
    #[serde(default = "enabled_by_default")]
    pub startup_in_tray: bool,
    #[serde(default = "enabled_by_default")]
    pub transition_indicators: bool,
    #[serde(default)]
    pub system_notice: bool,
    #[serde(default)]
    pub transition_sound: bool,
    #[serde(default)]
    pub pause_banner: bool,
    #[serde(default)]
    pub hotkeys: Hotkeys,
    #[serde(default)]
    pub navigation: crate::navigation::Navigation,
    #[serde(default)]
    pub theme: Theme,
    #[serde(default)]
    pub language: crate::i18n::Language,
    #[serde(default)]
    pub screen_numbers: std::collections::BTreeMap<String, u32>,
    #[serde(default)]
    pub source_enabled: bool,
    #[serde(default)]
    pub block_local_input: bool,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default)]
    pub screen_names: std::collections::BTreeMap<String, String>,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
    Phosphor,
    Amber,
    Cyan,
    Midnight,
    Ocean,
    Cobalt,
    Arctic,
    Violet,
    Orchid,
    Rose,
    Ember,
    Copper,
    Sand,
    Olive,
    Forest,
    Mint,
    Slate,
    Paper,
    Lavender,
    Hacker,
    Orange,
    Redline,
    Ice,
    Ultraviolet,
    Ghost,
    Cga,
    Commodore,
    GameBoy,
    Norton,
    Dos,
    Synthwave,
    Blueprint,
    Industrial,
}
fn enabled_by_default() -> bool {
    true
}
fn default_port() -> u16 {
    crate::lan::DEFAULT_PORT
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Hotkeys {
    pub crossing: u8,
    pub return_modifiers: u8,
    pub return_key: u8,
}
impl Default for Hotkeys {
    fn default() -> Self {
        Self {
            crossing: 1,
            return_modifiers: 6,
            return_key: 123,
        }
    }
}
impl Hotkeys {
    pub fn validate(self) -> Result<(), String> {
        if self.crossing > 7
            || !(1..=7).contains(&self.return_modifiers)
            || !(8..=254).contains(&self.return_key)
            || [16, 17, 18, 160, 161, 162, 163, 164, 165].contains(&self.return_key)
        {
            Err("Для возврата выберите клавишу вместе с Ctrl, Alt или Shift".into())
        } else {
            Ok(())
        }
    }
}
impl Default for Config {
    fn default() -> Self {
        Self {
            schema: 1,
            layout: Layout::default(),
            addresses: Vec::new(),
            clipboard_enabled: false,
            close_to_tray: false,
            startup_in_tray: true,
            transition_indicators: true,
            system_notice: false,
            transition_sound: false,
            pause_banner: false,
            hotkeys: Hotkeys::default(),
            navigation: crate::navigation::Navigation::default()
                .with_default_pause(Hotkeys::default()),
            theme: Theme::System,
            language: crate::i18n::Language::default(),
            screen_numbers: Default::default(),
            source_enabled: false,
            block_local_input: false,
            port: default_port(),
            screen_names: Default::default(),
        }
    }
}
impl Config {
    pub fn ensure_screen_numbers(&mut self) {
        let mut used = std::collections::HashSet::new();
        self.screen_numbers.retain(|_, n| *n > 0 && used.insert(*n));
        for screen in &self.layout.screens {
            if let std::collections::btree_map::Entry::Vacant(entry) =
                self.screen_numbers.entry(screen.key())
            {
                let n = (1..=u32::MAX).find(|n| !used.contains(n)).unwrap_or(1);
                entry.insert(n);
                used.insert(n);
            }
        }
    }
    pub fn screen_number(&self, key: &str) -> u32 {
        self.screen_numbers.get(key).copied().unwrap_or(1)
    }
    pub fn set_screen_number(&mut self, key: &str, number: u32) -> Result<(), String> {
        if number == 0 {
            return Err("Номер должен быть больше нуля".into());
        }
        self.ensure_screen_numbers();
        let old = *self.screen_numbers.get(key).ok_or("Экран не найден")?;
        if let Some(other) = self
            .screen_numbers
            .iter()
            .find(|(k, n)| k.as_str() != key && **n == number)
            .map(|(k, _)| k.clone())
        {
            self.screen_numbers.insert(other, old);
        }
        self.screen_numbers.insert(key.into(), number);
        Ok(())
    }

    pub fn directory() -> PathBuf {
        crate::machine_startup::profile()
            .cloned()
            .unwrap_or_else(Self::user_directory)
    }
    pub fn user_directory() -> PathBuf {
        std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join("NativeKVM")
    }
    pub fn path() -> PathBuf {
        Self::directory().join("settings.json")
    }
    pub fn load(path: &Path) -> Result<Self, String> {
        match std::fs::read(path) {
            Ok(bytes) => {
                let mut value: Self =
                    serde_json::from_slice(&bytes).map_err(|e| format!("Настройки: {e}"))?;
                if value.schema != 1 {
                    return Err("Неизвестная версия настроек".into());
                }
                value.layout.validate()?;
                value.hotkeys.validate()?;
                value.navigation = value.navigation.with_default_pause(value.hotkeys);
                value.navigation.validate(value.hotkeys)?;
                value.layout.migrate_row();
                value.ensure_screen_numbers();
                Ok(value)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("Чтение настроек: {e}")),
        }
    }
    pub fn save(&self, path: &Path) -> Result<(), String> {
        self.layout.validate()?;
        self.hotkeys.validate()?;
        self.navigation.validate(self.hotkeys)?;
        let bytes = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let temp = path.with_extension("json.tmp");
        std::fs::write(&temp, bytes).map_err(|e| e.to_string())?;
        // rename replaces the destination atomically on Windows without deleting it first.
        std::fs::rename(temp, path).map_err(|e| format!("Сохранение настроек: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn english_is_default_and_language_roundtrips_without_changing_names() {
        use crate::i18n::Language;
        let mut config = Config::default();
        assert_eq!(config.language, Language::English);
        config
            .screen_names
            .insert("local|DISPLAY1".into(), "Настройки".into());
        config.language = Language::Russian;
        let mut saved = serde_json::to_value(&config).unwrap();
        assert_eq!(saved["language"], "ru");
        let restored: Config = serde_json::from_value(saved.clone()).unwrap();
        assert_eq!(restored.language, Language::Russian);
        assert_eq!(restored.screen_names, config.screen_names);
        saved.as_object_mut().unwrap().remove("language");
        assert_eq!(
            serde_json::from_value::<Config>(saved).unwrap().language,
            Language::English
        );
    }
    #[test]
    fn rejects_ambiguous_return_keys_and_persists_custom_hotkeys() {
        assert!(Hotkeys {
            return_key: 16,
            ..Hotkeys::default()
        }
        .validate()
        .is_err());
        assert!(Hotkeys {
            return_modifiers: 0,
            ..Hotkeys::default()
        }
        .validate()
        .is_err());
        let path =
            std::env::temp_dir().join(format!("kvm-settings-test-{}.json", std::process::id()));
        let config = Config {
            source_enabled: true,
            block_local_input: true,
            transition_indicators: false,
            pause_banner: true,
            screen_names: [("local|DISPLAY1".into(), "Основной монитор".into())]
                .into_iter()
                .collect(),
            hotkeys: Hotkeys {
                crossing: 2,
                return_modifiers: 3,
                return_key: 122,
            },
            ..Config::default()
        };
        config.save(&path).unwrap();
        let read = Config::load(&path).unwrap();
        assert!(read.source_enabled);
        assert!(read.block_local_input);
        assert!(read.pause_banner);
        assert!(!read.transition_indicators);
        let mut legacy = serde_json::to_value(&config).unwrap();
        legacy
            .as_object_mut()
            .unwrap()
            .remove("transition_indicators");
        legacy.as_object_mut().unwrap().remove("block_local_input");
        legacy.as_object_mut().unwrap().remove("pause_banner");
        assert!(
            !serde_json::from_value::<Config>(legacy.clone())
                .unwrap()
                .pause_banner
        );
        assert!(
            !serde_json::from_value::<Config>(legacy.clone())
                .unwrap()
                .block_local_input
        );
        assert!(
            serde_json::from_value::<Config>(legacy)
                .unwrap()
                .transition_indicators
        );
        assert_eq!(read.screen_names["local|DISPLAY1"], "Основной монитор");
        assert_eq!(read.hotkeys.crossing, 2);
        assert_eq!(read.hotkeys.return_modifiers, 3);
        assert_eq!(read.hotkeys.return_key, 122);
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn screen_numbers_are_stable_labels_independent_of_order() {
        let screen = |id: &str, x: f64| crate::display::Screen {
            owner: "local".into(),
            id: id.into(),
            primary: x == 0.,
            physical: crate::display::Rect {
                x,
                y: 0.,
                width: 100.,
                height: 100.,
            },
            area: crate::display::Rect {
                x,
                y: 0.,
                width: 100.,
                height: 100.,
            },
        };
        let mut config = Config::default();
        config.layout.screens = vec![
            screen("one", 0.),
            screen("two", 100.),
            screen("three", 200.),
        ];
        config.ensure_screen_numbers();
        let key = config.layout.screens[0].key();
        let other = config.layout.screens[1].key();
        let order: Vec<_> = config.layout.screens.iter().map(|s| s.key()).collect();
        config.set_screen_number(&key, 2).unwrap();
        assert_eq!(config.screen_number(&other), 1);
        assert_eq!(
            config
                .layout
                .screens
                .iter()
                .map(|s| s.key())
                .collect::<Vec<_>>(),
            order
        );
        config.layout.reorder(&key, 2);
        config.ensure_screen_numbers();
        assert_eq!(config.screen_number(&key), 2);
        assert!(config.set_screen_number(&key, 0).is_err());
        config.theme = Theme::Light;
        let restored: Config =
            serde_json::from_slice(&serde_json::to_vec(&config).unwrap()).unwrap();
        assert_eq!(restored.screen_number(&key), 2);
        assert_eq!(restored.theme, Theme::Light);
    }

    #[test]
    fn legacy_icon_setting_is_ignored_without_losing_preferences() {
        let config = Config {
            theme: Theme::Dark,
            transition_indicators: false,
            ..Config::default()
        };
        let mut json = serde_json::to_value(&config).unwrap();
        json["icon_buttons"] = true.into();
        let restored: Config = serde_json::from_value(json).unwrap();
        assert_eq!(restored.theme, Theme::Dark);
        assert!(!restored.transition_indicators);
        assert!(serde_json::to_value(restored)
            .unwrap()
            .get("icon_buttons")
            .is_none());
    }
}
