//! Turning a key pressed in the shortcut field into a global shortcut,
//! and a saved shortcut into words for the settings.
//!
//! Shortcuts are stored in the `global-hotkey` format: modifiers then
//! one key, joined by `+` (`"ctrl+alt+Space"`, `"F8"`). A key alone is
//! allowed: F-keys make good hold-to-record keys, since nothing types
//! them.

use slint::platform::Key;

/// What a key press in the shortcut field means.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Capture {
    /// Only modifiers so far: keep listening.
    Pending,
    /// Escape: leave the shortcut as it was.
    Cancel,
    /// Backspace or Delete: no shortcut.
    Clear,
    /// The new shortcut.
    Set(String),
}

/// Modifier keys held with the key.
#[derive(Debug, Clone, Copy, Default)]
pub struct Mods {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub meta: bool,
}

/// Reads one key press: `text` is Slint's `KeyEvent.text`.
pub fn capture(text: &str, mods: Mods) -> Capture {
    let mut chars = text.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else {
        return Capture::Pending;
    };
    let is = |k: Key| c == char::from(k);
    if is(Key::Escape) {
        return Capture::Cancel;
    }
    if !mods.ctrl
        && !mods.alt
        && !mods.shift
        && !mods.meta
        && (is(Key::Backspace) || is(Key::Delete))
    {
        return Capture::Clear;
    }
    let Some(key) = key_name(c) else {
        return Capture::Pending;
    };
    let mut parts = Vec::new();
    if mods.ctrl {
        parts.push("ctrl");
    }
    if mods.alt {
        parts.push("alt");
    }
    if mods.shift {
        parts.push("shift");
    }
    if mods.meta {
        parts.push("super");
    }
    parts.push(&key);
    Capture::Set(parts.join("+"))
}

/// The `global-hotkey` name of a key, or `None` for a modifier or a key
/// it cannot register.
fn key_name(c: char) -> Option<String> {
    const F_KEYS: [Key; 24] = [
        Key::F1,
        Key::F2,
        Key::F3,
        Key::F4,
        Key::F5,
        Key::F6,
        Key::F7,
        Key::F8,
        Key::F9,
        Key::F10,
        Key::F11,
        Key::F12,
        Key::F13,
        Key::F14,
        Key::F15,
        Key::F16,
        Key::F17,
        Key::F18,
        Key::F19,
        Key::F20,
        Key::F21,
        Key::F22,
        Key::F23,
        Key::F24,
    ];
    if let Some(n) = F_KEYS.iter().position(|&k| c == char::from(k)) {
        return Some(format!("F{}", n + 1));
    }
    let named = [
        (Key::Space, "Space"),
        (Key::Return, "Enter"),
        (Key::Tab, "Tab"),
        (Key::Home, "Home"),
        (Key::End, "End"),
        (Key::PageUp, "PageUp"),
        (Key::PageDown, "PageDown"),
        (Key::Insert, "Insert"),
        (Key::LeftArrow, "ArrowLeft"),
        (Key::RightArrow, "ArrowRight"),
        (Key::UpArrow, "ArrowUp"),
        (Key::DownArrow, "ArrowDown"),
        (Key::Pause, "Pause"),
        (Key::ScrollLock, "ScrollLock"),
    ];
    if let Some((_, name)) = named.iter().find(|(k, _)| c == char::from(*k)) {
        return Some((*name).to_owned());
    }
    if c.is_ascii_alphanumeric() {
        return Some(c.to_ascii_uppercase().to_string());
    }
    // Shifted digits on a US layout, so shift+1 is shift+1, not "!".
    if let Some(i) = ")!@#$%^&*(".find(c) {
        return Some(i.to_string());
    }
    if "`\\[],-=.;'/".contains(c) {
        return Some(c.to_string());
    }
    None
}

/// A stored shortcut in words: `"ctrl+alt+Space"` → `"Ctrl + Alt + Space"`
/// (on macOS: `"Control + Option + Space"`, and Cmd for super).
pub fn display(shortcut: &str) -> String {
    shortcut
        .split('+')
        .map(|part| match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" if cfg!(target_os = "macos") => "Control".to_owned(),
            "ctrl" | "control" => "Ctrl".to_owned(),
            "alt" | "option" if cfg!(target_os = "macos") => "Option".to_owned(),
            "alt" | "option" => "Alt".to_owned(),
            "shift" => "Shift".to_owned(),
            "super" | "cmd" | "command" | "meta" if cfg!(target_os = "macos") => "Cmd".to_owned(),
            "super" | "cmd" | "command" | "meta" if cfg!(windows) => "Win".to_owned(),
            "super" | "cmd" | "command" | "meta" => "Super".to_owned(),
            _ => part.to_owned(),
        })
        .collect::<Vec<_>>()
        .join(" + ")
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use global_hotkey::hotkey::HotKey;

    use super::*;

    fn key(k: Key) -> String {
        char::from(k).to_string()
    }

    fn set(c: Capture) -> String {
        match c {
            Capture::Set(s) => s,
            other => panic!("expected a shortcut, got {other:?}"),
        }
    }

    #[test]
    fn a_function_key_alone_is_a_shortcut() {
        assert_eq!(set(capture(&key(Key::F8), Mods::default())), "F8");
    }

    #[test]
    fn modifiers_come_first_in_a_fixed_order() {
        let mods = Mods {
            ctrl: true,
            alt: true,
            ..Mods::default()
        };
        assert_eq!(set(capture(" ", mods)), "ctrl+alt+Space");
    }

    #[test]
    fn a_modifier_alone_keeps_listening() {
        let mods = Mods {
            shift: true,
            ..Mods::default()
        };
        assert_eq!(capture(&key(Key::Shift), mods), Capture::Pending);
    }

    #[test]
    fn escape_cancels_and_backspace_clears() {
        assert_eq!(capture(&key(Key::Escape), Mods::default()), Capture::Cancel);
        assert_eq!(
            capture(&key(Key::Backspace), Mods::default()),
            Capture::Clear
        );
    }

    #[test]
    fn shifted_digits_and_letters_name_the_key() {
        let shift = Mods {
            shift: true,
            ..Mods::default()
        };
        assert_eq!(set(capture("!", shift)), "shift+1");
        assert_eq!(set(capture("D", shift)), "shift+D");
    }

    #[test]
    fn every_captured_shortcut_parses_as_a_hotkey() {
        let mods = Mods {
            ctrl: true,
            alt: true,
            shift: true,
            meta: true,
        };
        let keys = [
            key(Key::F1),
            key(Key::F24),
            key(Key::LeftArrow),
            key(Key::PageDown),
            " ".into(),
            "a".into(),
            "7".into(),
            "/".into(),
            "`".into(),
        ];
        for k in keys {
            let s = set(capture(&k, mods));
            assert!(HotKey::from_str(&s).is_ok(), "{s} did not parse");
        }
    }

    #[test]
    fn shortcuts_read_as_words() {
        assert_eq!(display("F8"), "F8");
        let words = display("ctrl+alt+Space");
        assert!(words.ends_with(" + Space"), "got {words}");
    }

    #[test]
    fn default_shortcut_registers() {
        let default = ramble_core::Config::default().hotkey;
        assert!(
            HotKey::from_str(&default).is_ok(),
            "{default} does not parse"
        );
        assert_eq!(display(&default).replace("Control", "Ctrl"), "Ctrl + T");
    }
}
