//! Names for Linux input event codes.
//!
//! Codes describe key positions on a US layout; the desktop's keyboard layout decides which
//! character comes out, exactly as with a physical keyboard.

/// Highest code in the ordinary `KEY_*` block (`KEY_MICMUTE`).
pub const MAX_KEY: u16 = 248;
pub const BTN_LEFT: u16 = 0x110;
pub const BTN_TASK: u16 = 0x117;

const KEYS: &[(&str, u16)] = &[
    // Modifiers
    ("ctrl", 29),
    ("control", 29),
    ("leftctrl", 29),
    ("rightctrl", 97),
    ("shift", 42),
    ("leftshift", 42),
    ("rightshift", 54),
    ("alt", 56),
    ("leftalt", 56),
    ("rightalt", 100),
    ("altgr", 100),
    ("super", 125),
    ("meta", 125),
    ("win", 125),
    ("rightsuper", 126),
    // Editing and navigation
    ("esc", 1),
    ("escape", 1),
    ("backspace", 14),
    ("tab", 15),
    ("enter", 28),
    ("return", 28),
    ("space", 57),
    ("capslock", 58),
    ("numlock", 69),
    ("scrolllock", 70),
    ("print", 99),
    ("printscreen", 99),
    ("home", 102),
    ("up", 103),
    ("pageup", 104),
    ("left", 105),
    ("right", 106),
    ("end", 107),
    ("down", 108),
    ("pagedown", 109),
    ("insert", 110),
    ("delete", 111),
    ("del", 111),
    ("pause", 119),
    ("menu", 127),
    // Punctuation
    ("minus", 12),
    ("-", 12),
    ("equal", 13),
    ("=", 13),
    ("leftbracket", 26),
    ("[", 26),
    ("rightbracket", 27),
    ("]", 27),
    ("semicolon", 39),
    (";", 39),
    ("apostrophe", 40),
    ("'", 40),
    ("grave", 41),
    ("`", 41),
    ("backslash", 43),
    ("\\", 43),
    ("comma", 51),
    (",", 51),
    ("period", 52),
    (".", 52),
    ("slash", 53),
    ("/", 53),
    // Keypad
    ("kp0", 82),
    ("kp1", 79),
    ("kp2", 80),
    ("kp3", 81),
    ("kp4", 75),
    ("kp5", 76),
    ("kp6", 77),
    ("kp7", 71),
    ("kp8", 72),
    ("kp9", 73),
    ("kpdot", 83),
    ("kpenter", 96),
    ("kpplus", 78),
    ("kpminus", 74),
    ("kpasterisk", 55),
    ("kpslash", 98),
    // Mouse buttons, so that combos like "ctrl+mouse-left" work
    ("mouse-left", BTN_LEFT),
    ("mouse-right", 0x111),
    ("mouse-middle", 0x112),
    ("mouse-side", 0x113),
    ("mouse-extra", 0x114),
    ("mouse-back", 0x116),
    ("mouse-forward", 0x115),
];

const MEDIA: &[(&str, u16)] = &[
    ("mute", 113),
    ("volume-down", 114),
    ("volume-up", 115),
    ("mic-mute", 248),
    ("play-pause", 164),
    ("next-track", 163),
    ("previous-track", 165),
    ("stop", 166),
    ("rewind", 168),
    ("fast-forward", 208),
    ("eject", 161),
    ("brightness-down", 224),
    ("brightness-up", 225),
    ("calculator", 140),
    ("mail", 155),
    ("home-page", 172),
    ("search", 217),
];

const LETTERS: [u16; 26] = [
    30, 48, 46, 32, 18, 33, 34, 35, 23, 36, 37, 38, 50, 49, 24, 25, 16, 19, 31, 20, 22, 47, 17, 45,
    21, 44,
];

fn find(table: &[(&str, u16)], name: &str) -> Option<u16> {
    table.iter().find(|(n, _)| *n == name).map(|&(_, c)| c)
}

/// Code of any key, media key or `mouse-*` button. Case does not matter.
pub fn key_code(name: &str) -> Option<u16> {
    let name = name.to_ascii_lowercase();
    if let [c] = name.as_bytes() {
        match c {
            b'a'..=b'z' => return Some(LETTERS[usize::from(c - b'a')]),
            b'0' => return Some(11),
            b'1'..=b'9' => return Some(u16::from(c - b'1') + 2),
            _ => {}
        }
    }
    if let Some(n) = name.strip_prefix('f').and_then(|n| n.parse::<u16>().ok()) {
        return match n {
            1..=10 => Some(58 + n),
            11 | 12 => Some(76 + n),
            13..=24 => Some(170 + n),
            _ => None,
        };
    }
    find(KEYS, &name).or_else(|| media_code(&name))
}

pub fn media_code(name: &str) -> Option<u16> {
    find(MEDIA, &name.to_ascii_lowercase())
}

pub fn mouse_code(name: &str) -> Option<u16> {
    find(KEYS, &format!("mouse-{}", name.to_ascii_lowercase()))
}

pub fn media_names() -> String {
    let names: Vec<_> = MEDIA.iter().map(|(n, _)| *n).collect();
    names.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes() {
        // Values from linux/input-event-codes.h.
        for (name, code) in [
            ("a", 30), ("Z", 44), ("m", 50), ("q", 16), ("0", 11), ("1", 2), ("9", 10),
            ("F1", 59), ("f10", 68), ("f11", 87), ("f12", 88), ("f13", 183), ("f24", 194),
            ("[", 26), ("volume-up", 115), ("mouse-left", 0x110),
        ] {
            assert_eq!(key_code(name), Some(code), "{name}");
        }
        for name in ["", "f0", "f25", "bogus", "ctrl "] {
            assert_eq!(key_code(name), None, "{name}");
        }
        assert_eq!(mouse_code("right"), Some(0x111));
        assert_eq!(media_code("a"), None);
    }
}
