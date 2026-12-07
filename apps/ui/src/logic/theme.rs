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
    ("abyss", "Abyss"),
    ("lagoon", "Lagoon"),
    ("bottlenose", "Bottlenose"),
    ("shallows", "Shallows"),
    ("coral", "Coral"),
    ("sheet", "Spreadsheet"),
    ("xp", "Windows XP (experimental)"),
    ("aero", "Frutiger Aero (experimental)"),
    ("aero-dark", "Dark Aero (experimental)"),
    ("win7", "Windows 7 (experimental)"),
    ("crabd", "Crabd (experimental)"),
];

/// Themes the Look row shows as one entry, with a Theme row to pick between them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemeGroup {
    /// The Look row's value for the group.
    pub look: &'static str,
    pub label: &'static str,
    /// The Theme row's help line.
    pub help: &'static str,
    /// Its themes, as the Theme row lists them. A new theme of the kind goes here.
    pub themes: &'static [(&'static str, &'static str)],
    /// Where the group's last theme is kept, so choosing the group again brings it back.
    pub key: &'static str,
    /// The theme the group starts on.
    pub first: ThemeId,
}

/// The same layout as System in other colours.
pub const SYSTEM_THEMES: ThemeGroup = ThemeGroup {
    look: "system-themes",
    label: "System themes",
    help: "System follows the computer.",
    themes: &[
        ("system", "System"),
        ("ember", "Ember"),
        ("paper", "Paper"),
        ("ultramarine", "Ultramarine"),
        ("phosphor", "Phosphor"),
        ("graphite", "Graphite"),
        ("dusk", "Dusk"),
    ],
    key: "orch.systemTheme",
    first: ThemeId::System,
};

/// Dolphin's layout: a lighter sidebar, thin borders and quiet buttons, in five palettes.
pub const DOLPHIN_THEMES: ThemeGroup = ThemeGroup {
    look: "dolphin",
    label: "Dolphin",
    help: "The same Dolphin layout in other colours.",
    themes: &[
        ("abyss", "Abyss"),
        ("lagoon", "Lagoon"),
        ("bottlenose", "Bottlenose"),
        ("shallows", "Shallows"),
        ("coral", "Coral"),
    ],
    key: "orch.dolphinTheme",
    first: ThemeId::Abyss,
};

/// A Windows desktop drawn behind the panels.
pub const DESKTOP_THEMES: ThemeGroup = ThemeGroup {
    look: "windows",
    label: "Windows backgrounds (experimental)",
    help: "Which Windows desktop sits behind the panels.",
    themes: &[
        ("xp", "Windows XP"),
        ("aero", "Frutiger Aero"),
        ("aero-dark", "Dark Aero"),
        ("win7", "Windows 7"),
    ],
    key: "orch.desktopTheme",
    first: ThemeId::Xp,
};

pub const THEME_GROUPS: &[ThemeGroup] = &[SYSTEM_THEMES, DOLPHIN_THEMES, DESKTOP_THEMES];

/// The group a theme belongs to, if any.
pub fn group_of(theme: ThemeId) -> Option<&'static ThemeGroup> {
    THEME_GROUPS
        .iter()
        .find(|group| group.themes.iter().any(|(id, _)| *id == theme.as_str()))
}

/// The Look row's choices: every theme, with each group folded into one entry where its first
/// theme would be.
pub fn looks() -> Vec<(&'static str, &'static str)> {
    let mut out = Vec::new();
    for &(id, name) in THEMES {
        let entry = match ThemeId::parse(id).and_then(group_of) {
            Some(group) => (group.look, group.label),
            None => (id, name),
        };
        if !out.contains(&entry) {
            out.push(entry);
        }
    }
    out
}

/// What the Look row shows for a theme.
pub fn look_of(theme: ThemeId) -> &'static str {
    group_of(theme).map_or(theme.as_str(), |group| group.look)
}

/// The theme a Look choice turns on. A group brings back its last theme from `remembered`.
pub fn theme_for_look(value: &str, remembered: &[(&str, ThemeId)]) -> Option<ThemeId> {
    if let Some(group) = THEME_GROUPS.iter().find(|group| group.look == value) {
        let last = remembered
            .iter()
            .find(|(look, _)| *look == group.look)
            .map(|(_, theme)| *theme)
            .filter(|theme| group_of(*theme) == Some(group));
        return Some(last.unwrap_or(group.first));
    }
    ThemeId::parse(value).filter(|theme| group_of(*theme).is_none())
}

/// Each group's last theme, as `(look, theme)`.
pub fn remembered_themes(storage: &dyn ThemeStorage) -> Vec<(&'static str, ThemeId)> {
    THEME_GROUPS
        .iter()
        .map(|group| {
            let last = match storage.get_item(group.key) {
                Ok(Some(raw)) => {
                    ThemeId::parse(&raw).filter(|theme| group_of(*theme) == Some(group))
                }
                _ => None,
            };
            (group.look, last.unwrap_or(group.first))
        })
        .collect()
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
    Abyss,
    Lagoon,
    Bottlenose,
    Shallows,
    Coral,
    Sheet,
    Xp,
    Aero,
    AeroDark,
    Win7,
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
            Self::Abyss => "abyss",
            Self::Lagoon => "lagoon",
            Self::Bottlenose => "bottlenose",
            Self::Shallows => "shallows",
            Self::Coral => "coral",
            Self::Sheet => "sheet",
            Self::Xp => "xp",
            Self::Aero => "aero",
            Self::AeroDark => "aero-dark",
            Self::Win7 => "win7",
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
            "abyss" => Self::Abyss,
            "lagoon" => Self::Lagoon,
            "bottlenose" => Self::Bottlenose,
            "shallows" => Self::Shallows,
            "coral" => Self::Coral,
            "sheet" => Self::Sheet,
            "xp" => Self::Xp,
            "aero" => Self::Aero,
            "aero-dark" => Self::AeroDark,
            "win7" => Self::Win7,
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
    // A group's shared styles hang off `data-look`, so they need no list of its themes.
    match group_of(id) {
        Some(group) => {
            root.set_attribute("data-look", group.look);
            let _ = storage.set_item(group.key, id.as_str());
        }
        None => root.remove_attribute("data-look"),
    }
    target.dispatch("themechange");
}

pub const WINDOWS_KEY: &str = "orch.windows";

/// How the panels sit in the themes that draw a desktop behind them (XP, both Aeros and 7):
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
    matches!(
        id,
        ThemeId::Xp | ThemeId::Aero | ThemeId::AeroDark | ThemeId::Win7
    )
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
    fn standalone_and_desktop_themes_load_and_apply() {
        for (stored, theme) in [
            ("orchid", ThemeId::Orchid),
            ("orbit", ThemeId::Orbit),
            ("xp", ThemeId::Xp),
            ("aero", ThemeId::Aero),
            ("aero-dark", ThemeId::AeroDark),
            ("win7", ThemeId::Win7),
            ("sheet", ThemeId::Sheet),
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
    fn grouped_themes_sit_under_one_look_each() {
        use super::{DESKTOP_THEMES, SYSTEM_THEMES, THEME_GROUPS, look_of, looks, theme_for_look};
        let looks = looks();
        let ids: Vec<&str> = looks.iter().map(|(id, _)| *id).collect();
        assert_eq!(
            ids,
            [
                "system-themes",
                "orbit",
                "orchid",
                "dolphin",
                "sheet",
                "windows",
                "crabd"
            ]
        );
        for group in THEME_GROUPS {
            for (id, _) in group.themes {
                let theme = ThemeId::parse(id).unwrap();
                assert_eq!(look_of(theme), group.look, "{id}");
                assert_eq!(super::group_of(theme), Some(group));
            }
        }
        // Every theme is reachable: on its own in Look, or in a group.
        for (id, _) in super::THEMES {
            let theme = ThemeId::parse(id).unwrap();
            assert!(ids.contains(&look_of(theme)), "{id}");
        }
        assert!(
            DESKTOP_THEMES
                .themes
                .iter()
                .all(|(id, _)| has_desktop(ThemeId::parse(id).unwrap()))
        );
        assert_eq!(look_of(ThemeId::Orbit), "orbit");

        let remembered = [("system-themes", ThemeId::Dusk), ("windows", ThemeId::Aero)];
        assert_eq!(theme_for_look("windows", &remembered), Some(ThemeId::Aero));
        assert_eq!(
            theme_for_look("system-themes", &remembered),
            Some(ThemeId::Dusk)
        );
        assert_eq!(
            theme_for_look("system-themes", &[]),
            Some(SYSTEM_THEMES.first)
        );
        assert_eq!(
            theme_for_look("windows", &[("windows", ThemeId::Dusk)]),
            Some(ThemeId::Xp)
        );
        assert_eq!(theme_for_look("orchid", &remembered), Some(ThemeId::Orchid));
        assert_eq!(
            theme_for_look("paper", &remembered),
            None,
            "grouped themes come from Theme"
        );

        let mut storage = Memory {
            data: BTreeMap::new(),
            fail: false,
        };
        assert_eq!(
            super::remembered_themes(&storage),
            vec![
                ("system-themes", ThemeId::System),
                ("dolphin", ThemeId::Abyss),
                ("windows", ThemeId::Xp)
            ]
        );
        let mut root = Attrs {
            data: BTreeMap::new(),
        };
        let mut target = Counter(0);
        apply_theme(ThemeId::AeroDark, &mut storage, &mut root, &mut target);
        apply_theme(ThemeId::Paper, &mut storage, &mut root, &mut target);
        apply_theme(ThemeId::Coral, &mut storage, &mut root, &mut target);
        assert_eq!(
            root.data.get("data-look").map(String::as_str),
            Some("dolphin")
        );
        apply_theme(ThemeId::Orbit, &mut storage, &mut root, &mut target);
        assert!(
            !root.data.contains_key("data-look"),
            "a theme on its own has no look"
        );
        assert_eq!(
            super::remembered_themes(&storage),
            vec![
                ("system-themes", ThemeId::Paper),
                ("dolphin", ThemeId::Coral),
                ("windows", ThemeId::AeroDark)
            ],
            "each group keeps its own"
        );
        assert_eq!(
            theme_for_look("dolphin", &[]),
            Some(super::DOLPHIN_THEMES.first)
        );
    }

    #[test]
    fn only_the_desktop_themes_offer_window_spacing() {
        for (id, _) in super::THEMES {
            let theme = ThemeId::parse(id).unwrap();
            assert_eq!(
                has_desktop(theme),
                matches!(*id, "xp" | "aero" | "aero-dark" | "win7"),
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
