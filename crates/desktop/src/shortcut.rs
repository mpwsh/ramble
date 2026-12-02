//! Turning a key pressed in the shortcut field into a global shortcut,
//! and a saved shortcut into words for the settings.
//!
//! Shortcuts are stored in the `global-hotkey` format: modifiers then
//! one key, joined by `+` (`"ctrl+alt+Space"`, `"F8"`). A key alone is
//! allowed: F-keys make good hold-to-record keys, since nothing types
//! them.

use slint::winit_030::winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey};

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
    /// A key no shortcut can name (a media key, say). The capture ends;
    /// see [`UNUSABLE`].
    Unusable,
}

/// What the field says after [`Capture::Unusable`].
pub const UNUSABLE: &str = "That key can't be a shortcut. Use a letter, a digit or an F-key.";

/// Modifier keys held with the key, as `global-hotkey` names them:
/// `ctrl` is the Control key and `meta` is Command (macOS) or the
/// Windows key, on every platform.
#[derive(Debug, Clone, Copy, Default)]
pub struct Mods {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub meta: bool,
}

impl From<ModifiersState> for Mods {
    /// winit reports the physical keys on every platform (Slint swaps
    /// Command and Control on macOS for app shortcuts; a global shortcut
    /// needs them as they are, so the field reads winit's events).
    fn from(m: ModifiersState) -> Self {
        Self {
            ctrl: m.control_key(),
            alt: m.alt_key(),
            shift: m.shift_key(),
            meta: m.super_key(),
        }
    }
}

/// Reads one key press, from winit's event: `logical` is what the key
/// means in the keyboard layout, `physical` where it sits.
///
/// The key is named by its meaning when that has a name ("A" on any
/// layout that types an A there, which is what Windows and X11 register
/// by). When it has none, the physical key names it: on macOS Option
/// turns P into "π" and E into a dead key, and other alphabets type
/// letters no shortcut names, but the key under the finger is still P.
pub fn capture(logical: &Key, physical: PhysicalKey, mods: Mods) -> Capture {
    match logical {
        Key::Named(NamedKey::Escape) => return Capture::Cancel,
        Key::Named(NamedKey::Backspace | NamedKey::Delete) => {
            let any = mods.ctrl || mods.alt || mods.shift || mods.meta;
            return if any {
                Capture::Pending
            } else {
                Capture::Clear
            };
        }
        Key::Named(named) if is_modifier(*named) => return Capture::Pending,
        _ => {}
    }
    let name = match logical {
        Key::Character(text) => single_char(text).and_then(char_name),
        Key::Named(named) => named_key(*named),
        _ => None,
    };
    let Some(key) = name.or_else(|| physical_name(physical)) else {
        return Capture::Unusable;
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

fn single_char(text: &str) -> Option<char> {
    let mut chars = text.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) => Some(c),
        _ => None,
    }
}

/// Keys that only change other keys: the field keeps listening.
fn is_modifier(key: NamedKey) -> bool {
    matches!(
        key,
        NamedKey::Shift
            | NamedKey::Control
            | NamedKey::Alt
            | NamedKey::AltGraph
            | NamedKey::Super
            | NamedKey::Meta
            | NamedKey::Hyper
            | NamedKey::Fn
            | NamedKey::FnLock
            | NamedKey::CapsLock
            | NamedKey::NumLock
            | NamedKey::Symbol
            | NamedKey::SymbolLock
    )
}

/// The `global-hotkey` name of a typed character.
fn char_name(c: char) -> Option<String> {
    if c.is_ascii_alphanumeric() {
        return Some(c.to_ascii_uppercase().to_string());
    }
    if c == ' ' {
        return Some("Space".to_owned());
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

/// The `global-hotkey` name of a key that types nothing.
fn named_key(key: NamedKey) -> Option<String> {
    use NamedKey as N;
    const F_KEYS: [NamedKey; 24] = [
        N::F1,
        N::F2,
        N::F3,
        N::F4,
        N::F5,
        N::F6,
        N::F7,
        N::F8,
        N::F9,
        N::F10,
        N::F11,
        N::F12,
        N::F13,
        N::F14,
        N::F15,
        N::F16,
        N::F17,
        N::F18,
        N::F19,
        N::F20,
        N::F21,
        N::F22,
        N::F23,
        N::F24,
    ];
    if let Some(n) = F_KEYS.iter().position(|&k| k == key) {
        return Some(format!("F{}", n + 1));
    }
    let name = match key {
        N::Space => "Space",
        N::Enter => "Enter",
        N::Tab => "Tab",
        N::Home => "Home",
        N::End => "End",
        N::PageUp => "PageUp",
        N::PageDown => "PageDown",
        N::Insert => "Insert",
        N::ArrowLeft => "ArrowLeft",
        N::ArrowRight => "ArrowRight",
        N::ArrowUp => "ArrowUp",
        N::ArrowDown => "ArrowDown",
        N::Pause => "Pause",
        N::ScrollLock => "ScrollLock",
        _ => return None,
    };
    Some(name.to_owned())
}

/// The `global-hotkey` name of the key at this position, as a US
/// layout labels it.
fn physical_name(key: PhysicalKey) -> Option<String> {
    use KeyCode as K;
    let PhysicalKey::Code(code) = key else {
        return None;
    };
    let letters = [
        K::KeyA,
        K::KeyB,
        K::KeyC,
        K::KeyD,
        K::KeyE,
        K::KeyF,
        K::KeyG,
        K::KeyH,
        K::KeyI,
        K::KeyJ,
        K::KeyK,
        K::KeyL,
        K::KeyM,
        K::KeyN,
        K::KeyO,
        K::KeyP,
        K::KeyQ,
        K::KeyR,
        K::KeyS,
        K::KeyT,
        K::KeyU,
        K::KeyV,
        K::KeyW,
        K::KeyX,
        K::KeyY,
        K::KeyZ,
    ];
    if let Some(i) = letters.iter().position(|&k| k == code) {
        return Some(char::from(b'A' + i as u8).to_string());
    }
    let digits = [
        K::Digit0,
        K::Digit1,
        K::Digit2,
        K::Digit3,
        K::Digit4,
        K::Digit5,
        K::Digit6,
        K::Digit7,
        K::Digit8,
        K::Digit9,
    ];
    if let Some(i) = digits.iter().position(|&k| k == code) {
        return Some(i.to_string());
    }
    let name = match code {
        K::Backquote => "`",
        K::Backslash => "\\",
        K::BracketLeft => "[",
        K::BracketRight => "]",
        K::Comma => ",",
        K::Minus => "-",
        K::Equal => "=",
        K::Period => ".",
        K::Semicolon => ";",
        K::Quote => "'",
        K::Slash => "/",
        K::Space => "Space",
        _ => return None,
    };
    Some(name.to_owned())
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

    const NONE: PhysicalKey = PhysicalKey::Code(KeyCode::F35);

    fn named(k: NamedKey) -> Key {
        Key::Named(k)
    }

    fn typed(s: &str) -> Key {
        Key::Character(s.into())
    }

    fn set(c: Capture) -> String {
        match c {
            Capture::Set(s) => s,
            other => panic!("expected a shortcut, got {other:?}"),
        }
    }

    const OPTION: Mods = Mods {
        ctrl: false,
        alt: true,
        shift: false,
        meta: false,
    };

    #[test]
    fn a_function_key_alone_is_a_shortcut() {
        let f8 = capture(&named(NamedKey::F8), NONE, Mods::default());
        assert_eq!(set(f8), "F8");
    }

    #[test]
    fn modifiers_come_first_in_a_fixed_order() {
        let mods = Mods {
            ctrl: true,
            alt: true,
            ..Mods::default()
        };
        let space = capture(&named(NamedKey::Space), NONE, mods);
        assert_eq!(set(space), "ctrl+alt+Space");
    }

    #[test]
    fn a_modifier_alone_keeps_listening() {
        let shift = capture(&named(NamedKey::Shift), NONE, Mods::default());
        assert_eq!(shift, Capture::Pending);
        let option = capture(&named(NamedKey::Alt), NONE, OPTION);
        assert_eq!(option, Capture::Pending);
    }

    #[test]
    fn escape_cancels_and_backspace_clears() {
        let escape = capture(&named(NamedKey::Escape), NONE, Mods::default());
        assert_eq!(escape, Capture::Cancel);
        let backspace = capture(&named(NamedKey::Backspace), NONE, Mods::default());
        assert_eq!(backspace, Capture::Clear);
    }

    #[test]
    fn shifted_digits_and_letters_name_the_key() {
        let shift = Mods {
            shift: true,
            ..Mods::default()
        };
        assert_eq!(set(capture(&typed("!"), NONE, shift)), "shift+1");
        assert_eq!(set(capture(&typed("D"), NONE, shift)), "shift+D");
    }

    #[test]
    fn option_with_a_letter_is_the_letter_not_its_symbol() {
        // macOS: Option+P types "π".
        let p = PhysicalKey::Code(KeyCode::KeyP);
        assert_eq!(set(capture(&typed("π"), p, OPTION)), "alt+P");
    }

    #[test]
    fn option_with_a_dead_key_is_the_key() {
        // macOS: Option+E starts an accent and types nothing.
        let e = PhysicalKey::Code(KeyCode::KeyE);
        assert_eq!(set(capture(&Key::Dead(Some('´')), e, OPTION)), "alt+E");
    }

    #[test]
    fn a_letter_of_another_alphabet_names_the_key_under_it() {
        let ctrl = Mods {
            ctrl: true,
            ..Mods::default()
        };
        let k = PhysicalKey::Code(KeyCode::KeyK);
        assert_eq!(set(capture(&typed("л"), k, ctrl)), "ctrl+K");
    }

    #[test]
    fn a_key_with_no_name_ends_the_capture_instead_of_hanging() {
        let media = capture(&named(NamedKey::MediaPlay), NONE, Mods::default());
        assert_eq!(media, Capture::Unusable);
    }

    #[test]
    fn command_is_saved_as_super_and_control_as_ctrl() {
        let command = Mods::from(ModifiersState::SUPER | ModifiersState::SHIFT);
        assert_eq!(set(capture(&typed("r"), NONE, command)), "shift+super+R");
        let control = Mods::from(ModifiersState::CONTROL);
        assert_eq!(set(capture(&typed("r"), NONE, control)), "ctrl+R");
        let option = Mods::from(ModifiersState::ALT);
        assert_eq!(set(capture(&typed("r"), NONE, option)), "alt+R");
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
            named(NamedKey::F1),
            named(NamedKey::F24),
            named(NamedKey::ArrowLeft),
            named(NamedKey::PageDown),
            named(NamedKey::Space),
            typed("a"),
            typed("7"),
            typed("/"),
            typed("`"),
        ];
        for k in keys {
            let s = set(capture(&k, NONE, mods));
            assert!(HotKey::from_str(&s).is_ok(), "{s} did not parse");
        }
        for code in [
            KeyCode::KeyZ,
            KeyCode::Digit0,
            KeyCode::BracketLeft,
            KeyCode::Quote,
        ] {
            let s = set(capture(&typed("¤"), PhysicalKey::Code(code), mods));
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
    }
}
