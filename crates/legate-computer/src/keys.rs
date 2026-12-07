//! Key combinations in xdotool style (`ctrl+l`, `Return`, `shift+Tab`, `a`), mapped to what the
//! browser (DOM key and code), Windows (virtual-key codes) and xdotool each want.

use crate::error::{ScreenError, ScreenResult};

/// Modifier keys held during a combination.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    /// The Windows key, Command on a Mac.
    pub meta: bool,
}

impl Mods {
    /// The Chrome DevTools Protocol bit mask: Alt 1, Ctrl 2, Meta 4, Shift 8.
    pub fn cdp(self) -> i64 {
        i64::from(self.alt)
            | (i64::from(self.ctrl) << 1)
            | (i64::from(self.meta) << 2)
            | (i64::from(self.shift) << 3)
    }

    pub fn any_command(self) -> bool {
        self.ctrl || self.alt || self.meta
    }

    pub fn parse_list(names: &[String]) -> ScreenResult<Self> {
        let mut mods = Self::default();
        for name in names {
            if !mods.set(name) {
                return Err(ScreenError::Invalid(format!(
                    "unknown modifier key: {name}"
                )));
            }
        }
        Ok(mods)
    }

    fn set(&mut self, name: &str) -> bool {
        match name.to_ascii_lowercase().as_str() {
            "ctrl" | "control" | "ctl" => self.ctrl = true,
            "shift" => self.shift = true,
            "alt" | "option" | "opt" => self.alt = true,
            "super" | "meta" | "cmd" | "command" | "win" | "windows" => self.meta = true,
            _ => return false,
        }
        true
    }

    /// Windows virtual-key codes of the held modifiers, in pressing order.
    pub fn vks(self) -> Vec<u16> {
        let mut keys = Vec::new();
        if self.ctrl {
            keys.push(0x11);
        }
        if self.shift {
            keys.push(0x10);
        }
        if self.alt {
            keys.push(0x12);
        }
        if self.meta {
            keys.push(0x5B);
        }
        keys
    }

    /// xdotool names of the held modifiers.
    pub fn xdotool(self) -> Vec<&'static str> {
        let mut keys = Vec::new();
        if self.ctrl {
            keys.push("ctrl");
        }
        if self.shift {
            keys.push("shift");
        }
        if self.alt {
            keys.push("alt");
        }
        if self.meta {
            keys.push("super");
        }
        keys
    }
}

/// One key, as each target names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyDef {
    /// DOM `KeyboardEvent.key`: `Enter`, `a`, `A`, `ArrowLeft`.
    pub key: String,
    /// DOM `KeyboardEvent.code`: `Enter`, `KeyA`, `ArrowLeft`.
    pub code: String,
    /// Windows virtual-key code.
    pub vk: u16,
    /// Text the key types with these modifiers, if any.
    pub text: Option<String>,
    /// xdotool key name: `Return`, `a`, `Left`.
    pub xdotool: String,
}

/// A parsed combination.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Combo {
    pub mods: Mods,
    pub key: KeyDef,
}

/// Parse `ctrl+shift+t`, `Return`, `ctrl+a`, `F5`, `space`, `+`.
pub fn parse_combo(combo: &str) -> ScreenResult<Combo> {
    let combo = combo.trim();
    if combo.is_empty() {
        return Err(ScreenError::Invalid("key needs a key name".to_string()));
    }
    // A lone "+" or a trailing "ctrl++" names the plus key.
    let (head, last) = if combo == "+" {
        ("", "+")
    } else if let Some(head) = combo.strip_suffix("++") {
        (head, "+")
    } else {
        match combo.rsplit_once('+') {
            Some((head, last)) => (head, last),
            None => ("", combo),
        }
    };
    let mut mods = Mods::default();
    for part in head.split('+').filter(|part| !part.is_empty()) {
        if !mods.set(part.trim()) {
            return Err(ScreenError::Invalid(format!(
                "unknown modifier key in {combo}: {part}"
            )));
        }
    }
    let key = key_def(last.trim(), mods)
        .ok_or_else(|| ScreenError::Invalid(format!("unknown key: {last}")))?;
    Ok(Combo { mods, key })
}

/// A key name alone (a modifier pressed by itself counts as a key too).
fn key_def(name: &str, mods: Mods) -> Option<KeyDef> {
    if let Some(named) = named_key(name) {
        return Some(named);
    }
    let mut chars = name.chars();
    let ch = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    Some(char_key(ch, mods))
}

fn named(key: &str, code: &str, vk: u16, xdotool: &str, text: Option<&str>) -> KeyDef {
    KeyDef {
        key: key.to_string(),
        code: code.to_string(),
        vk,
        text: text.map(str::to_string),
        xdotool: xdotool.to_string(),
    }
}

fn named_key(name: &str) -> Option<KeyDef> {
    let lower = name.to_ascii_lowercase();
    let def = match lower.as_str() {
        "return" | "enter" | "kp_enter" => named("Enter", "Enter", 0x0D, "Return", Some("\r")),
        "tab" => named("Tab", "Tab", 0x09, "Tab", None),
        "escape" | "esc" => named("Escape", "Escape", 0x1B, "Escape", None),
        "backspace" => named("Backspace", "Backspace", 0x08, "BackSpace", None),
        "delete" | "del" => named("Delete", "Delete", 0x2E, "Delete", None),
        "insert" | "ins" => named("Insert", "Insert", 0x2D, "Insert", None),
        "home" => named("Home", "Home", 0x24, "Home", None),
        "end" => named("End", "End", 0x23, "End", None),
        "page_up" | "pageup" | "prior" => named("PageUp", "PageUp", 0x21, "Prior", None),
        "page_down" | "pagedown" | "next" => named("PageDown", "PageDown", 0x22, "Next", None),
        "left" | "arrowleft" => named("ArrowLeft", "ArrowLeft", 0x25, "Left", None),
        "up" | "arrowup" => named("ArrowUp", "ArrowUp", 0x26, "Up", None),
        "right" | "arrowright" => named("ArrowRight", "ArrowRight", 0x27, "Right", None),
        "down" | "arrowdown" => named("ArrowDown", "ArrowDown", 0x28, "Down", None),
        "space" => named(" ", "Space", 0x20, "space", Some(" ")),
        "ctrl" | "control" | "control_l" => named("Control", "ControlLeft", 0x11, "ctrl", None),
        "shift" | "shift_l" => named("Shift", "ShiftLeft", 0x10, "shift", None),
        "alt" | "alt_l" => named("Alt", "AltLeft", 0x12, "alt", None),
        "super" | "super_l" | "meta" | "win" | "cmd" => {
            named("Meta", "MetaLeft", 0x5B, "super", None)
        }
        "capslock" | "caps_lock" => named("CapsLock", "CapsLock", 0x14, "Caps_Lock", None),
        "menu" => named("ContextMenu", "ContextMenu", 0x5D, "Menu", None),
        "print" | "printscreen" => named("PrintScreen", "PrintScreen", 0x2C, "Print", None),
        "minus" => return Some(char_key('-', Mods::default())),
        "plus" => return Some(char_key('+', Mods::default())),
        "slash" => return Some(char_key('/', Mods::default())),
        "period" => return Some(char_key('.', Mods::default())),
        "comma" => return Some(char_key(',', Mods::default())),
        _ => {
            let number = lower.strip_prefix('f')?.parse::<u16>().ok()?;
            if !(1..=24).contains(&number) {
                return None;
            }
            let name = format!("F{number}");
            return Some(KeyDef {
                key: name.clone(),
                code: name.clone(),
                vk: 0x70 + number - 1,
                text: None,
                xdotool: name,
            });
        }
    };
    Some(def)
}

/// A printable character.
fn char_key(ch: char, mods: Mods) -> KeyDef {
    let lower = ch.to_ascii_lowercase();
    let (code, vk, xdotool) = if lower.is_ascii_lowercase() {
        (
            format!("Key{}", lower.to_ascii_uppercase()),
            lower.to_ascii_uppercase() as u16,
            lower.to_string(),
        )
    } else if ch.is_ascii_digit() {
        (format!("Digit{ch}"), ch as u16, ch.to_string())
    } else {
        punctuation(ch)
    };
    let shown = if mods.shift && lower.is_ascii_lowercase() {
        ch.to_ascii_uppercase()
    } else {
        ch
    };
    KeyDef {
        key: shown.to_string(),
        code,
        vk,
        // Ctrl+A selects; it does not type an "a".
        text: (!mods.any_command()).then(|| shown.to_string()),
        xdotool,
    }
}

fn punctuation(ch: char) -> (String, u16, String) {
    let (code, vk, x) = match ch {
        '-' | '_' => ("Minus", 0xBD, "minus"),
        '=' | '+' => ("Equal", 0xBB, "plus"),
        '[' | '{' => ("BracketLeft", 0xDB, "bracketleft"),
        ']' | '}' => ("BracketRight", 0xDD, "bracketright"),
        '\\' | '|' => ("Backslash", 0xDC, "backslash"),
        ';' | ':' => ("Semicolon", 0xBA, "semicolon"),
        '\'' | '"' => ("Quote", 0xDE, "apostrophe"),
        ',' | '<' => ("Comma", 0xBC, "comma"),
        '.' | '>' => ("Period", 0xBE, "period"),
        '/' | '?' => ("Slash", 0xBF, "slash"),
        '`' | '~' => ("Backquote", 0xC0, "grave"),
        _ => ("", 0, ""),
    };
    if x.is_empty() {
        return (String::new(), 0, ch.to_string());
    }
    let x = match ch {
        '+' => "plus",
        '_' => "underscore",
        '{' => "braceleft",
        '}' => "braceright",
        '|' => "bar",
        ':' => "colon",
        '"' => "quotedbl",
        '<' => "less",
        '>' => "greater",
        '?' => "question",
        '~' => "asciitilde",
        _ => x,
    };
    (code.to_string(), vk, x.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combos_split_into_modifiers_and_a_key() {
        let combo = parse_combo("ctrl+shift+t").unwrap();
        assert!(combo.mods.ctrl && combo.mods.shift && !combo.mods.alt);
        assert_eq!(combo.key.code, "KeyT");
        assert_eq!(combo.key.key, "T");
        assert_eq!(combo.key.text, None, "ctrl+shift+t types nothing");
        assert_eq!(combo.mods.cdp(), 2 | 8);

        let enter = parse_combo("Return").unwrap();
        assert_eq!(enter.key.key, "Enter");
        assert_eq!(enter.key.vk, 0x0D);
        assert_eq!(enter.key.xdotool, "Return");

        let plus = parse_combo("ctrl++").unwrap();
        assert!(plus.mods.ctrl);
        assert_eq!(plus.key.key, "+");

        assert_eq!(parse_combo("F5").unwrap().key.vk, 0x74);
        assert_eq!(parse_combo("a").unwrap().key.text.as_deref(), Some("a"));
        assert_eq!(parse_combo("page_down").unwrap().key.key, "PageDown");
        assert!(parse_combo("hyper+x").is_err());
        assert!(parse_combo("nonsense").is_err());
        assert!(parse_combo("").is_err());
    }

    #[test]
    fn modifier_lists_and_names() {
        let mods = Mods::parse_list(&["cmd".to_string(), "shift".to_string()]).unwrap();
        assert!(mods.meta && mods.shift);
        assert_eq!(mods.xdotool(), vec!["shift", "super"]);
        assert_eq!(mods.vks(), vec![0x10, 0x5B]);
        assert!(Mods::parse_list(&["hyper".to_string()]).is_err());
    }
}
