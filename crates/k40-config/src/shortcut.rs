//! Recording shortcuts from key events.
//!
//! Bindings name key positions on a US keyboard and the desktop's layout is applied to what
//! the daemon types. So what gets recorded is the position of a key, not its character.

use k40d::keys;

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

/// Position in [`KEY_NAMES`], where media keys count as coming last.
fn find(name: &str) -> Option<usize> {
    KEY_NAMES
        .iter()
        .position(|n| *n == name)
        .or_else(|| keys::media_code(name).map(|_| KEY_NAMES.len()))
}

/// The keys of a combination, without empty ones as in an unfinished "ctrl+".
fn parts(combo: &str) -> impl Iterator<Item = &str> {
    combo.split('+').map(str::trim).filter(|p| !p.is_empty())
}

pub fn contains(combo: &str, key: &str) -> bool {
    parts(combo).any(|p| p.eq_ignore_ascii_case(key))
}

/// `combo` with one of the first four modifiers added or removed. These come first and in a
/// fixed order, then whatever else there was.
pub fn set_modifier(combo: &str, modifier: &str, on: bool) -> String {
    let order = &KEY_NAMES[..4];
    let held = |m: &str| if m == modifier { on } else { contains(combo, m) };
    let mut names: Vec<&str> = order.iter().copied().filter(|m| held(m)).collect();
    names.extend(parts(combo).filter(|p| !order.iter().any(|m| p.eq_ignore_ascii_case(m))));
    names.join("+")
}

/// `combo` with `key` at the end, unless it is there already.
pub fn add_key(combo: &str, key: &str) -> String {
    let mut names: Vec<&str> = parts(combo).collect();
    if !contains(combo, key) {
        names.push(key);
    }
    names.join("+")
}

/// Collects modifiers until another key completes the shortcut, or until the modifiers are
/// released, since a modifier alone is a useful binding too.
#[derive(Debug, Default)]
pub struct Recorder {
    modifiers: Vec<usize>,
    /// A key went down that will only be known once it is released.
    unknown_press: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Recorded {
    /// Modifiers held so far.
    Partial(String),
    Done(String),
}

impl Recorder {
    /// `key` is a name as in a config file. Unknown keys change nothing.
    pub fn press(&mut self, key: &str) -> Recorded {
        match find(key) {
            Some(i) if i < MODIFIER_COUNT => {
                if !self.modifiers.contains(&i) {
                    self.modifiers.push(i);
                    self.modifiers.sort_unstable();
                }
                self.partial()
            }
            Some(_) => self.done(Some(key)),
            None => self.partial(),
        }
    }

    /// Some key was pressed but the toolkit does not tell which: it reports Ctrl+C as "copy".
    /// Its release completes the shortcut, even if the modifiers are released first.
    pub fn press_unknown(&mut self) {
        self.unknown_press = true;
    }

    pub fn release(&mut self, key: &str) -> Recorded {
        match find(key) {
            Some(i) if self.modifiers.contains(&i) && !self.unknown_press => self.done(None),
            Some(i) if i < MODIFIER_COUNT => self.partial(),
            // Its press was not reported at all, which happens to Ctrl+V with nothing to paste.
            Some(_) if !self.modifiers.is_empty() => self.done(Some(key)),
            _ => self.partial(),
        }
    }

    fn done(&mut self, last: Option<&str>) -> Recorded {
        let text = self.text(last);
        *self = Recorder::default();
        Recorded::Done(text)
    }

    fn partial(&self) -> Recorded {
        Recorded::Partial(self.text(None))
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
        assert_eq!(r.press("shift"), partial("shift"));
        assert_eq!(r.press("ctrl"), partial("ctrl+shift"));
        assert_eq!(r.press("z"), done("ctrl+shift+z"));
        // Nothing is left over for the next recording.
        assert_eq!(r.press("z"), done("z"));
    }

    #[test]
    fn modifiers_alone() {
        let mut r = Recorder::default();
        r.press("ctrl");
        r.press("shift");
        assert_eq!(r.release("ctrl"), done("ctrl+shift"));
        assert_eq!(r.release("shift"), partial(""));
    }

    #[test]
    fn keys_only_known_from_their_release() {
        let mut r = Recorder::default();
        r.press("ctrl");
        r.press_unknown();
        assert_eq!(r.release("c"), done("ctrl+c"));

        // Letting go of Ctrl first is no different.
        r.press("ctrl");
        r.press_unknown();
        assert_eq!(r.release("ctrl"), partial("ctrl"));
        assert_eq!(r.release("c"), done("ctrl+c"));

        r.press("ctrl");
        assert_eq!(r.release("v"), done("ctrl+v"));
    }

    #[test]
    fn other_keys() {
        let mut r = Recorder::default();
        assert_eq!(r.press("equal"), done("equal"));
        assert_eq!(r.press("volume-up"), done("volume-up"));
        assert_eq!(r.press(""), partial(""));
        assert_eq!(r.press("no-such-key"), partial(""));
        assert_eq!(r.release("z"), partial(""));
    }

    #[test]
    fn editing_combinations() {
        assert!(contains("Ctrl + z", "ctrl"));
        assert!(!contains("rightctrl", "ctrl"));
        assert_eq!(set_modifier("z", "shift", true), "shift+z");
        assert_eq!(set_modifier("shift+z", "ctrl", true), "ctrl+shift+z");
        assert_eq!(set_modifier("z+Shift+ctrl", "ctrl", false), "shift+z");
        assert_eq!(set_modifier("", "super", true), "super");
        assert_eq!(set_modifier("super", "super", false), "");
        assert_eq!(add_key("ctrl+", "z"), "ctrl+z");
        assert_eq!(add_key("ctrl+z", "z"), "ctrl+z");
    }
}
