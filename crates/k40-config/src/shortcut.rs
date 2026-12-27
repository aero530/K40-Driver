//! Recording shortcuts from key events.
//!
//! Bindings name key positions on a US keyboard and the desktop's layout is applied to what
//! the daemon types. So the recorder looks at which key was pressed, not at its character.

use k40d::keys;

/// XKB keycodes, which both Wayland and X11 report, are evdev codes plus this.
const XKB_OFFSET: u32 = 8;

/// One name per key, in the order shown to the user. Modifiers come first.
pub const KEY_NAMES: &[&str] = &[
    "ctrl", "shift", "alt", "super", "rightctrl", "rightshift", "rightalt", "rightsuper",
    "a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m", "n", "o", "p", "q", "r", "s",
    "t", "u", "v", "w", "x", "y", "z", "0", "1", "2", "3", "4", "5", "6", "7", "8", "9",
    "f1", "f2", "f3", "f4", "f5", "f6", "f7", "f8", "f9", "f10", "f11", "f12", "f13", "f14",
    "f15", "f16", "f17", "f18", "f19", "f20", "f21", "f22", "f23", "f24",
    "enter", "esc", "tab", "space", "backspace", "delete", "insert", "home", "end", "pageup",
    "pagedown", "up", "down", "left", "right", "print", "pause", "menu", "capslock", "numlock",
    "scrolllock",
    "minus", "equal", "leftbracket", "rightbracket", "semicolon", "apostrophe", "grave",
    "backslash", "comma", "period", "slash",
    "kp0", "kp1", "kp2", "kp3", "kp4", "kp5", "kp6", "kp7", "kp8", "kp9", "kpdot", "kpenter",
    "kpplus", "kpminus", "kpasterisk", "kpslash",
    "mouse-left", "mouse-right", "mouse-middle", "mouse-side", "mouse-extra", "mouse-back",
    "mouse-forward",
];
const MODIFIER_COUNT: usize = 8;

pub const MOUSE_BUTTONS: &[&str] =
    &["left", "right", "middle", "side", "extra", "back", "forward"];

pub fn media_names() -> Vec<String> {
    keys::media_names().split(", ").map(str::to_owned).collect()
}

/// Position in [`KEY_NAMES`], or the media key with that code.
fn find(xkb: u32) -> Option<(usize, String)> {
    let code = u16::try_from(xkb.checked_sub(XKB_OFFSET)?).ok()?;
    let known = KEY_NAMES.iter().position(|n| keys::key_code(n) == Some(code));
    known.map(|i| (i, KEY_NAMES[i].to_owned())).or_else(|| {
        let name = media_names().into_iter().find(|n| keys::media_code(n) == Some(code))?;
        Some((KEY_NAMES.len(), name))
    })
}

/// Collects modifiers until another key completes the shortcut, or until the modifiers are
/// released, since a modifier alone is a useful binding too.
#[derive(Debug, Default)]
pub struct Recorder {
    modifiers: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Recorded {
    /// Modifiers held so far.
    Partial(String),
    Done(String),
}

impl Recorder {
    /// `xkb` is the native scan code of the key event. Unknown keys change nothing.
    pub fn press(&mut self, xkb: u32) -> Recorded {
        match find(xkb) {
            Some((i, _)) if i < MODIFIER_COUNT => {
                if !self.modifiers.contains(&i) {
                    self.modifiers.push(i);
                    self.modifiers.sort_unstable();
                }
                Recorded::Partial(self.text(None))
            }
            Some((_, name)) => {
                let text = self.text(Some(&name));
                self.modifiers.clear();
                Recorded::Done(text)
            }
            None => Recorded::Partial(self.text(None)),
        }
    }

    pub fn release(&mut self, xkb: u32) -> Recorded {
        match find(xkb) {
            Some((i, _)) if self.modifiers.contains(&i) => {
                let text = self.text(None);
                self.modifiers.clear();
                Recorded::Done(text)
            }
            _ => Recorded::Partial(self.text(None)),
        }
    }

    fn text(&self, last: Option<&str>) -> String {
        let names: Vec<&str> =
            self.modifiers.iter().map(|&i| KEY_NAMES[i]).chain(last).collect();
        names.join("+")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CTRL: u32 = 29 + XKB_OFFSET;
    const SHIFT: u32 = 42 + XKB_OFFSET;
    const Z: u32 = 44 + XKB_OFFSET;

    fn done(text: &str) -> Recorded {
        Recorded::Done(text.into())
    }

    fn partial(text: &str) -> Recorded {
        Recorded::Partial(text.into())
    }

    #[test]
    fn names_are_known_to_the_daemon_and_unique() {
        let mut codes: Vec<_> =
            KEY_NAMES.iter().map(|n| keys::key_code(n).unwrap_or_else(|| panic!("{n}"))).collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), KEY_NAMES.len());
        assert!(MOUSE_BUTTONS.iter().all(|n| keys::mouse_code(n).is_some()));
        assert!(media_names().iter().all(|n| keys::media_code(n).is_some()));
        assert!(media_names().len() > 10);
    }

    #[test]
    fn modifiers_then_key() {
        let mut r = Recorder::default();
        assert_eq!(r.press(SHIFT), partial("shift"));
        assert_eq!(r.press(CTRL), partial("ctrl+shift"));
        assert_eq!(r.press(Z), done("ctrl+shift+z"));
        // Nothing is left over for the next recording.
        assert_eq!(r.press(Z), done("z"));
    }

    #[test]
    fn modifiers_alone() {
        let mut r = Recorder::default();
        r.press(CTRL);
        r.press(SHIFT);
        assert_eq!(r.release(CTRL), done("ctrl+shift"));
        assert_eq!(r.release(SHIFT), partial(""));
    }

    #[test]
    fn other_keys() {
        let mut r = Recorder::default();
        assert_eq!(r.press(13 + XKB_OFFSET), done("equal"));
        assert_eq!(r.press(115 + XKB_OFFSET), done("volume-up"));
        assert_eq!(r.press(0), partial(""));
        assert_eq!(r.press(600), partial(""));
        assert_eq!(r.release(Z), partial(""));
    }
}
