//! Named colour themes. Port of `theme.ts`.

pub const THEME_KEY: &str = "orch.theme";

pub const THEMES: &[(&str, &str)] = &[
    ("system", "System"),
    ("ember", "Ember"),
    ("paper", "Paper"),
    ("ultramarine", "Ultramarine"),
    ("phosphor", "Phosphor"),
    ("orbit", "Orbit"),
    ("graphite", "Graphite"),
    ("dusk", "Dusk"),
    ("orchid", "Orchid"),
    ("xp", "Windows XP (experimental)"),
    ("aero", "Frutiger Aero (experimental)"),
    ("aero-dark", "Dark Aero (experimental)"),
    ("crabd", "Crabd (experimental)"),
];

/// The Look entry that stands for every theme drawing a Windows desktop behind the panels.
pub const DESKTOP_LOOK: (&str, &str) = ("windows", "Windows backgrounds (experimental)");

/// The themes under "Windows backgrounds", for the Theme row. A new desktop theme goes here
/// and in [`has_desktop`].
pub const DESKTOP_THEMES: &[(&str, &str)] = &[
    ("xp", "Windows XP"),
    ("aero", "Frutiger Aero"),
    ("aero-dark", "Dark Aero"),
];

/// Where the desktop theme last picked is kept, so choosing "Windows backgrounds" again brings
/// it back.
pub const DESKTOP_THEME_KEY: &str = "orch.desktopTheme";

/// The Look row's choices: every theme, with the desktop themes folded into one entry where
/// the first of them would be.
pub fn looks() -> Vec<(&'static str, &'static str)> {
    let mut out = Vec::new();
    for &(id, name) in THEMES {
        if ThemeId::parse(id).is_some_and(has_desktop) {
            if !out.contains(&DESKTOP_LOOK) {
                out.push(DESKTOP_LOOK);
            }
        } else {
            out.push((id, name));
        }
    }
    out
}

/// What the Look row shows for a theme.
pub fn look_of(theme: ThemeId) -> &'static str {
    if has_desktop(theme) {
        DESKTOP_LOOK.0
    } else {
        theme.as_str()
    }
}

/// The theme a Look choice turns on. "Windows backgrounds" brings back `last_desktop`.
pub fn theme_for_look(value: &str, last_desktop: ThemeId) -> Option<ThemeId> {
    if value == DESKTOP_LOOK.0 {
        return Some(if has_desktop(last_desktop) {
            last_desktop
        } else {
            ThemeId::Xp
        });
    }
    ThemeId::parse(value).filter(|theme| !has_desktop(*theme))
}

/// The desktop theme last picked, or Windows XP.
pub fn load_desktop_theme(storage: &dyn ThemeStorage) -> ThemeId {
    match storage.get_item(DESKTOP_THEME_KEY) {
        Ok(Some(raw)) => ThemeId::parse(&raw)
            .filter(|theme| has_desktop(*theme))
            .unwrap_or(ThemeId::Xp),
        _ => ThemeId::Xp,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeId {
    System,
    Ember,
    Paper,
    Ultramarine,
    Phosphor,
    Orbit,
    Graphite,
    Dusk,
    Orchid,
    Xp,
    Aero,
    AeroDark,
    Crabd,
}

impl ThemeId {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Ember => "ember",
            Self::Paper => "paper",
            Self::Ultramarine => "ultramarine",
            Self::Phosphor => "phosphor",
            Self::Orbit => "orbit",
            Self::Graphite => "graphite",
            Self::Dusk => "dusk",
            Self::Orchid => "orchid",
            Self::Xp => "xp",
            Self::Aero => "aero",
            Self::AeroDark => "aero-dark",
            Self::Crabd => "crabd",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "system" => Self::System,
            "ember" => Self::Ember,
            "paper" => Self::Paper,
            "ultramarine" => Self::Ultramarine,
            "phosphor" => Self::Phosphor,
            "orbit" => Self::Orbit,
            "graphite" => Self::Graphite,
            "dusk" => Self::Dusk,
            "orchid" => Self::Orchid,
            "xp" => Self::Xp,
            "aero" => Self::Aero,
            "aero-dark" => Self::AeroDark,
            "crabd" => Self::Crabd,
            _ => return None,
        })
    }
}

#[allow(clippy::result_unit_err)]
pub trait ThemeStorage {
    fn get_item(&self, key: &str) -> Result<Option<String>, ()>;
    fn set_item(&mut self, key: &str, value: &str) -> Result<(), ()>;
}

pub trait ThemeRoot {
    fn set_attribute(&mut self, name: &str, value: &str);
    fn remove_attribute(&mut self, name: &str);
}

pub trait ThemeTarget {
    fn dispatch(&mut self, name: &str);
}

pub fn is_theme_id(value: &str) -> bool {
    ThemeId::parse(value).is_some()
}

pub fn load_theme(storage: &dyn ThemeStorage) -> ThemeId {
    match storage.get_item(THEME_KEY) {
        Ok(Some(raw)) => ThemeId::parse(&raw).unwrap_or(ThemeId::System),
        _ => ThemeId::System,
    }
}

pub fn apply_theme(
    id: ThemeId,
    storage: &mut dyn ThemeStorage,
    root: &mut dyn ThemeRoot,
    target: &mut dyn ThemeTarget,
) {
    if id == ThemeId::System {
        root.remove_attribute("data-theme");
    } else {
        root.set_attribute("data-theme", id.as_str());
    }
    let _ = storage.set_item(THEME_KEY, id.as_str());
    if has_desktop(id) {
        let _ = storage.set_item(DESKTOP_THEME_KEY, id.as_str());
    }
    target.dispatch("themechange");
}

pub const WINDOWS_KEY: &str = "orch.windows";

/// How the panels sit in the themes that draw a desktop behind them (XP and both Aeros):
/// spaced apart as separate windows over the desktop, or close together as in every other theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowSpacing {
    Spaced,
    Compact,
}

impl WindowSpacing {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Spaced => "spaced",
            Self::Compact => "compact",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "spaced" => Some(Self::Spaced),
            "compact" => Some(Self::Compact),
            _ => None,
        }
    }
}

/// Themes whose panels float over a drawn desktop, and so offer the spacing choice.
pub const fn has_desktop(id: ThemeId) -> bool {
    matches!(id, ThemeId::Xp | ThemeId::Aero | ThemeId::AeroDark)
}

pub fn load_window_spacing(storage: &dyn ThemeStorage) -> WindowSpacing {
    match storage.get_item(WINDOWS_KEY) {
        Ok(Some(raw)) => WindowSpacing::parse(&raw).unwrap_or(WindowSpacing::Spaced),
        _ => WindowSpacing::Spaced,
    }
}

pub fn apply_window_spacing(
    spacing: WindowSpacing,
    storage: &mut dyn ThemeStorage,
    root: &mut dyn ThemeRoot,
) {
    root.set_attribute("data-windows", spacing.as_str());
    let _ = storage.set_item(WINDOWS_KEY, spacing.as_str());
}

#[cfg(test)]
mod tests {
    use super::{
        ThemeId, ThemeRoot, ThemeStorage, ThemeTarget, WindowSpacing, apply_theme,
        apply_window_spacing, has_desktop, load_theme, load_window_spacing,
    };
    use std::collections::BTreeMap;

    struct Memory {
        data: BTreeMap<String, String>,
        fail: bool,
    }

    impl ThemeStorage for Memory {
        fn get_item(&self, key: &str) -> Result<Option<String>, ()> {
            if self.fail {
                return Err(());
            }
            Ok(self.data.get(key).cloned())
        }
        fn set_item(&mut self, key: &str, value: &str) -> Result<(), ()> {
            if self.fail {
                return Err(());
            }
            self.data.insert(key.to_string(), value.to_string());
            Ok(())
        }
    }

    struct Attrs {
        data: BTreeMap<String, String>,
    }

    impl ThemeRoot for Attrs {
        fn set_attribute(&mut self, name: &str, value: &str) {
            self.data.insert(name.to_string(), value.to_string());
        }
        fn remove_attribute(&mut self, name: &str) {
            self.data.remove(name);
        }
    }

    struct Counter(u32);

    impl ThemeTarget for Counter {
        fn dispatch(&mut self, name: &str) {
            if name == "themechange" {
                self.0 += 1;
            }
        }
    }

    #[test]
    fn load_theme_defaults_and_rejects_unknown() {
        let empty = Memory {
            data: BTreeMap::new(),
            fail: false,
        };
        assert_eq!(load_theme(&empty), ThemeId::System);
        let saved = Memory {
            data: BTreeMap::from([("orch.theme".into(), "phosphor".into())]),
            fail: false,
        };
        assert_eq!(load_theme(&saved), ThemeId::Phosphor);
        let unknown = Memory {
            data: BTreeMap::from([("orch.theme".into(), "sunset".into())]),
            fail: false,
        };
        assert_eq!(load_theme(&unknown), ThemeId::System);
        let blocked = Memory {
            data: BTreeMap::new(),
            fail: true,
        };
        assert_eq!(load_theme(&blocked), ThemeId::System);
    }

    #[test]
    fn apply_theme_sets_the_attribute_and_saves() {
        let mut storage = Memory {
            data: BTreeMap::new(),
            fail: false,
        };
        let mut root = Attrs {
            data: BTreeMap::new(),
        };
        let mut target = Counter(0);
        apply_theme(ThemeId::Ember, &mut storage, &mut root, &mut target);
        assert_eq!(
            root.data.get("data-theme").map(String::as_str),
            Some("ember")
        );
        assert_eq!(
            storage.data.get("orch.theme").map(String::as_str),
            Some("ember")
        );
        assert_eq!(target.0, 1);
    }

    #[test]
    fn orchid_orbit_xp_both_aeros_and_crabd_load_and_apply() {
        for (stored, theme) in [
            ("orchid", ThemeId::Orchid),
            ("orbit", ThemeId::Orbit),
            ("xp", ThemeId::Xp),
            ("aero", ThemeId::Aero),
            ("aero-dark", ThemeId::AeroDark),
            ("crabd", ThemeId::Crabd),
        ] {
            let mut storage = Memory {
                data: BTreeMap::from([("orch.theme".into(), stored.into())]),
                fail: false,
            };
            assert_eq!(load_theme(&storage), theme);
            let mut root = Attrs {
                data: BTreeMap::new(),
            };
            let mut target = Counter(0);
            apply_theme(theme, &mut storage, &mut root, &mut target);
            assert_eq!(
                root.data.get("data-theme").map(String::as_str),
                Some(stored)
            );
            assert_eq!(
                storage.data.get("orch.theme").map(String::as_str),
                Some(stored)
            );
            assert_eq!(target.0, 1);
        }
        assert!(super::THEMES.contains(&("xp", "Windows XP (experimental)")));
        assert!(super::THEMES.contains(&("aero", "Frutiger Aero (experimental)")));
        assert!(super::THEMES.contains(&("aero-dark", "Dark Aero (experimental)")));
        assert!(super::THEMES.contains(&("crabd", "Crabd (experimental)")));
        assert!(super::THEMES.contains(&("orbit", "Orbit")));
    }

    #[test]
    fn window_spacing_defaults_to_spaced_and_round_trips() {
        let empty = Memory {
            data: BTreeMap::new(),
            fail: false,
        };
        assert_eq!(load_window_spacing(&empty), WindowSpacing::Spaced);
        let odd = Memory {
            data: BTreeMap::from([("orch.windows".into(), "wide".into())]),
            fail: false,
        };
        assert_eq!(load_window_spacing(&odd), WindowSpacing::Spaced);
        let blocked = Memory {
            data: BTreeMap::new(),
            fail: true,
        };
        assert_eq!(load_window_spacing(&blocked), WindowSpacing::Spaced);

        let mut storage = Memory {
            data: BTreeMap::new(),
            fail: false,
        };
        let mut root = Attrs {
            data: BTreeMap::new(),
        };
        apply_window_spacing(WindowSpacing::Compact, &mut storage, &mut root);
        assert_eq!(
            root.data.get("data-windows").map(String::as_str),
            Some("compact")
        );
        assert_eq!(load_window_spacing(&storage), WindowSpacing::Compact);
        apply_window_spacing(WindowSpacing::Spaced, &mut storage, &mut root);
        assert_eq!(
            root.data.get("data-windows").map(String::as_str),
            Some("spaced")
        );
        assert_eq!(load_window_spacing(&storage), WindowSpacing::Spaced);
    }

    #[test]
    fn the_desktop_themes_sit_under_one_look() {
        let looks = super::looks();
        assert!(looks.contains(&super::DESKTOP_LOOK));
        for (id, _) in super::DESKTOP_THEMES {
            assert!(
                !looks.iter().any(|(look, _)| look == id),
                "{id} is folded in"
            );
            assert!(has_desktop(ThemeId::parse(id).unwrap()));
        }
        assert_eq!(
            looks.len(),
            super::THEMES.len() - super::DESKTOP_THEMES.len() + 1
        );
        assert!(
            looks.iter().position(|look| *look == super::DESKTOP_LOOK)
                < looks.iter().position(|(id, _)| *id == "crabd")
        );

        assert_eq!(super::look_of(ThemeId::AeroDark), "windows");
        assert_eq!(super::look_of(ThemeId::Dusk), "dusk");
        assert_eq!(
            super::theme_for_look("windows", ThemeId::Aero),
            Some(ThemeId::Aero)
        );
        assert_eq!(
            super::theme_for_look("windows", ThemeId::Dusk),
            Some(ThemeId::Xp)
        );
        assert_eq!(
            super::theme_for_look("paper", ThemeId::Aero),
            Some(ThemeId::Paper)
        );
        assert_eq!(super::theme_for_look("aero", ThemeId::Xp), None);

        let mut storage = Memory {
            data: BTreeMap::new(),
            fail: false,
        };
        assert_eq!(super::load_desktop_theme(&storage), ThemeId::Xp);
        let mut root = Attrs {
            data: BTreeMap::new(),
        };
        let mut target = Counter(0);
        apply_theme(ThemeId::AeroDark, &mut storage, &mut root, &mut target);
        apply_theme(ThemeId::Paper, &mut storage, &mut root, &mut target);
        assert_eq!(
            super::load_desktop_theme(&storage),
            ThemeId::AeroDark,
            "kept through a plain theme"
        );
    }

    #[test]
    fn only_the_desktop_themes_offer_window_spacing() {
        for (id, _) in super::THEMES {
            let theme = ThemeId::parse(id).unwrap();
            assert_eq!(
                has_desktop(theme),
                matches!(*id, "xp" | "aero" | "aero-dark"),
                "{id}"
            );
        }
    }

    #[test]
    fn apply_theme_removes_the_attribute_for_system() {
        let mut storage = Memory {
            data: BTreeMap::from([("orch.theme".into(), "dusk".into())]),
            fail: false,
        };
        let mut root = Attrs {
            data: BTreeMap::from([("data-theme".into(), "dusk".into())]),
        };
        let mut target = Counter(0);
        apply_theme(ThemeId::System, &mut storage, &mut root, &mut target);
        assert!(!root.data.contains_key("data-theme"));
        assert_eq!(
            storage.data.get("orch.theme").map(String::as_str),
            Some("system")
        );
        assert_eq!(target.0, 1);
    }
}
