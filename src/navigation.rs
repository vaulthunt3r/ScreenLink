//! Shortcut preferences and routing use stable screen keys, never display numbers.
use crate::{config::Hotkeys, display::Layout};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Shortcut {
    pub modifiers: u8,
    pub key: u8,
}
impl Shortcut {
    pub fn from_word(word: u16) -> Self {
        Self {
            modifiers: ((word >> 8) as u8) & 7,
            key: word as u8,
        }
    }
    pub fn word(self) -> usize {
        self.key as usize
            | ((self.modifiers as usize
                | if matches!(self.key, 33..=40 | 45 | 46) {
                    8
                } else {
                    0
                })
                << 8)
    }
    pub fn validate(self) -> Result<(), String> {
        if !(1..=7).contains(&self.modifiers)
            || !(8..=254).contains(&self.key)
            || matches!(self.key, 16..=18 | 91..=93 | 160..=165)
        {
            Err("Выберите клавишу вместе с Ctrl, Alt или Shift".into())
        } else {
            Ok(())
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CardDoubleClick {
    #[default]
    Always,
    PerScreenOnly,
    Never,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Navigation {
    pub enabled: bool,
    pub per_screen: bool,
    pub edit_on_card: bool,
    pub card_double_click: CardDoubleClick,
    pub previous: Shortcut,
    pub next: Shortcut,
    // An absent override selects a free default, including for older profiles.
    pub pause: Option<Shortcut>,
    pub screens: BTreeMap<String, Shortcut>,
}
impl Default for Navigation {
    fn default() -> Self {
        Self {
            enabled: false,
            per_screen: false,
            edit_on_card: false,
            card_double_click: CardDoubleClick::Always,
            previous: Shortcut {
                modifiers: 6,
                key: 37,
            },
            next: Shortcut {
                modifiers: 6,
                key: 39,
            },
            pause: None,
            screens: BTreeMap::new(),
        }
    }
}
impl Navigation {
    fn conflicts_with_pause(&self, key: Shortcut, hotkeys: Hotkeys) -> bool {
        (key.key == hotkeys.return_key
            && key.modifiers & hotkeys.return_modifiers == hotkeys.return_modifiers)
            || key == self.previous
            || key == self.next
            || self.screens.values().any(|&assigned| assigned == key)
    }
    pub fn with_default_pause(mut self, hotkeys: Hotkeys) -> Self {
        if self.pause.is_none() {
            // Prefer Ctrl+Alt+F10; preserve existing assignments when upgrading.
            self.pause = (112..=121)
                .rev()
                .map(|key| Shortcut { modifiers: 6, key })
                .find(|&candidate| !self.conflicts_with_pause(candidate, hotkeys));
        }
        self
    }
    pub fn opens_card_on_double_click(&self) -> bool {
        match self.card_double_click {
            CardDoubleClick::Always => true,
            CardDoubleClick::PerScreenOnly => self.enabled && self.per_screen,
            CardDoubleClick::Never => false,
        }
    }
    pub fn card_editor_enabled(&self) -> bool {
        self.enabled && self.per_screen && self.edit_on_card
    }
    pub fn validate(&self, hotkeys: Hotkeys) -> Result<(), String> {
        if let Some(key) = self.pause {
            key.validate()?;
            if self.conflicts_with_pause(key, hotkeys) {
                return Err(
                    "Сочетание паузы совпадает с другим сочетанием перехода или возврата".into(),
                );
            }
        }
        for (per_screen, group) in [
            (false, vec![self.previous, self.next]),
            (true, self.screens.values().copied().collect()),
        ] {
            let mut used = HashSet::new();
            for shortcut in group {
                shortcut.validate()?;
                if !used.insert(shortcut) {
                    return Err("Это сочетание уже назначено другому переходу".into());
                }
                if self.enabled
                    && self.per_screen == per_screen
                    && shortcut.key == hotkeys.return_key
                    && shortcut.modifiers & hotkeys.return_modifiers == hotkeys.return_modifiers
                {
                    return Err("Сочетание конфликтует с аварийным возвратом".into());
                }
            }
        }
        if self
            .screens
            .keys()
            .any(|key| key.is_empty() || key.len() > 512)
        {
            return Err("Некорректный идентификатор экрана".into());
        }
        Ok(())
    }
    /// Some(None) means a configured shortcut whose target is currently unavailable.
    pub fn target(
        &self,
        shortcut: Shortcut,
        layout: &Layout,
        current: Option<usize>,
        ready: &HashSet<String>,
    ) -> Option<Option<usize>> {
        if !self.enabled {
            return None;
        }
        let available = |i: usize| {
            layout
                .screens
                .get(i)
                .is_some_and(|s| s.owner == crate::seamless::LOCAL || ready.contains(&s.owner))
        };
        if !self.per_screen {
            if shortcut != self.previous && shortcut != self.next {
                return None;
            }
            let edge = if shortcut == self.previous {
                crate::display::Edge::Left
            } else {
                crate::display::Edge::Right
            };
            return Some(current.and_then(|i| layout.neighbor(i, edge, available)));
        }
        self.screens
            .iter()
            .find(|(_, binding)| **binding == shortcut)
            .map(|(key, _)| {
                layout
                    .screens
                    .iter()
                    .position(|s| s.key() == *key)
                    .filter(|i| available(*i))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn double_click_defaults_to_always_for_existing_configs_and_tracks_active_mode() {
        let mut nav: Navigation =
            serde_json::from_str(r#"{"enabled":false,"per_screen":true}"#).unwrap();
        assert!(nav.opens_card_on_double_click());
        for policy in [
            CardDoubleClick::Always,
            CardDoubleClick::PerScreenOnly,
            CardDoubleClick::Never,
        ] {
            nav.card_double_click = policy;
            for (enabled, per_screen) in
                [(false, false), (false, true), (true, false), (true, true)]
            {
                nav.enabled = enabled;
                nav.per_screen = per_screen;
                assert_eq!(
                    nav.opens_card_on_double_click(),
                    policy == CardDoubleClick::Always
                        || (policy == CardDoubleClick::PerScreenOnly && enabled && per_screen)
                );
            }
        }
    }
    #[test]
    fn mode_switching_preserves_bindings_and_keeps_card_editing_optional() {
        let key = Shortcut {
            key: 112,
            modifiers: 6,
        };
        let mut nav: Navigation = serde_json::from_str(
            r#"{"enabled":true,"screens":{"local|DISPLAY1":{"key":112,"modifiers":6}}}"#,
        )
        .unwrap();
        let layout = Layout::default();
        let ready = HashSet::new();
        assert!(!nav.card_editor_enabled());
        assert_eq!(nav.target(key, &layout, None, &ready), None);
        nav.per_screen = true;
        assert_eq!(nav.target(nav.next, &layout, None, &ready), None);
        assert_eq!(nav.target(key, &layout, None, &ready), Some(None));
        nav.edit_on_card = true;
        assert!(nav.card_editor_enabled());
        nav.enabled = false;
        assert!(!nav.card_editor_enabled());
        assert_eq!(nav.target(key, &layout, None, &ready), None);
        assert_eq!(nav.screens["local|DISPLAY1"], key);
    }
    #[test]
    fn pause_migrates_without_taking_existing_shortcuts() {
        let old = r#"{"per_screen":true,"screens":{"pc|screen":{"modifiers":6,"key":121}}}"#;
        let mut keys = Hotkeys::default();
        keys.return_key = 120;
        let mut nav = serde_json::from_str::<Navigation>(old)
            .unwrap()
            .with_default_pause(keys);
        assert_eq!(
            nav.pause,
            Some(Shortcut {
                modifiers: 6,
                key: 119
            })
        );
        nav.validate(keys).unwrap();
        for key in [
            nav.previous,
            nav.screens["pc|screen"],
            Shortcut {
                modifiers: 7,
                key: 120,
            },
        ] {
            nav.pause = Some(key);
            assert!(nav.validate(keys).is_err());
        }
    }
    #[test]
    fn disabled_by_default_and_rejects_duplicate_or_emergency_chords() {
        let mut nav = Navigation::default();
        assert!(!nav.enabled);
        nav.validate(Hotkeys::default()).unwrap();
        nav.screens.insert("local|DISPLAY1".into(), nav.next);
        assert!(nav.validate(Hotkeys::default()).is_ok());
        nav.screens.insert("local|DISPLAY2".into(), nav.next);
        assert!(nav.validate(Hotkeys::default()).is_err());
        nav.screens.clear();
        nav.enabled = true;
        nav.next = Shortcut {
            modifiers: 7,
            key: 123,
        };
        assert!(nav.validate(Hotkeys::default()).is_err());
        assert!(Shortcut {
            modifiers: 0,
            key: 37
        }
        .validate()
        .is_err());
        assert_eq!(
            Shortcut::from_word(nav.previous.word() as u16),
            nav.previous
        );
    }
}
