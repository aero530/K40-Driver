//! A key combination such as "ctrl+shift+z": typed, recorded, or put together.

use eframe::egui::{Button, Context, Event, Id, Key, RawInput, RichText, Ui};

use super::{action::modifiers, choice, edit, list, row_from_right, text, Store, RED};
use crate::shortcut::{self, Recorded, Recorder};

/// The field with everything around it; returns the new combination if it was changed.
pub fn combo(ui: &mut Ui, store: &mut Store, combo: &str) -> Option<String> {
    let mut change = row_from_right(ui, |ui| field(ui, store, combo));
    ui.horizontal(|ui| {
        if let Some(combo) = modifiers(ui, combo) {
            change = Some(combo);
        }
    });
    let names: Vec<&str> = list(&store.choices["keys"]).iter().map(text).collect();
    if let Some(i) = choice(ui, "Add a key by name", "Add a key by name…", &names, None) {
        change = Some(shortcut::add_key(combo, names[i]));
    }
    change
}

/// Only the text and the recorder, for a layout filled from the right.
pub fn field(ui: &mut Ui, store: &mut Store, combo: &str) -> Option<String> {
    let recorded = record_button(ui, store.recording);
    let typed = edit(ui, "Key combination", combo, "ctrl+shift+z", None);
    recorded.or(typed)
}

/// Records the next shortcut pressed on the keyboard and returns it once.
fn record_button(ui: &mut Ui, recording: &mut Recording) -> Option<String> {
    let id = ui.scope_id().with("record");
    let active = recording.target == Some(id);
    let label = match (active, recording.partial.as_str()) {
        (false, _) => "Record".into(),
        (true, "") => "Press keys…".into(),
        (true, held) => format!("{held}+…"),
    };
    let button = Button::new((RichText::new("●").color(RED), label)).selected(active);
    let response = ui.add(button);
    if active {
        recording.shown = true;
        let pressed_elsewhere =
            ui.input(|i| i.pointer.any_pressed()) && !response.contains_pointer();
        if response.clicked() || pressed_elsewhere {
            recording.stop();
        }
    } else {
        let clicked = response.clicked();
        response.on_hover_text(
            "Press the shortcut on your keyboard. Shortcuts that the desktop itself uses,\n\
             such as Alt+Tab, have to be typed or put together instead.",
        );
        if clicked {
            recording.start(id, ui.ctx());
        }
    }
    recording.finished.take_if(|(target, _)| *target == id).map(|(_, combo)| combo)
}

/// The recording in progress. It takes key events before anything in the window sees them.
#[derive(Default)]
pub struct Recording {
    /// The button that started it.
    target: Option<Id>,
    recorder: Recorder,
    /// Modifiers held so far.
    partial: String,
    finished: Option<(Id, String)>,
    /// Keys whose repeated presses mean nothing until they are released: those held down when
    /// the recording started, and the one that completed it.
    ignored: Vec<Key>,
    /// Whether the button is still there in this frame.
    shown: bool,
}

impl Recording {
    fn start(&mut self, id: Id, ctx: &Context) {
        *self = Recording {
            target: Some(id),
            ignored: ctx.input(|i| i.keys_down.iter().copied().collect()),
            shown: true,
            ..Recording::default()
        };
    }

    fn stop(&mut self) {
        self.target = None;
        self.recorder = Recorder::default();
        self.partial.clear();
    }

    /// Call after everything was drawn. Without its button there is nothing to record for.
    pub fn end_frame(&mut self) {
        if !std::mem::take(&mut self.shown) {
            self.stop();
            self.finished = None;
        }
    }

    /// Take out what must not reach the window.
    pub fn filter(&mut self, input: &mut RawInput) {
        if input.events.contains(&Event::WindowFocused(false)) {
            // Keys released from now on go unnoticed.
            self.stop();
            self.ignored.clear();
        }
        if self.target.is_some() || !self.ignored.is_empty() {
            input.events.retain(|event| self.pass(event));
        }
    }

    /// Returns whether the window may see the event.
    fn pass(&mut self, event: &Event) -> bool {
        let recording = self.target.is_some();
        match event {
            Event::Key { key, physical_key, pressed, .. } => {
                let ignored = self.ignored.contains(key);
                if !pressed {
                    self.ignored.retain(|k| k != key);
                }
                if recording && !ignored {
                    let name = key_name(physical_key.unwrap_or(*key)).unwrap_or_default();
                    let recorded = if *pressed {
                        self.recorder.press(name)
                    } else {
                        self.recorder.release(name)
                    };
                    self.recorded(recorded, pressed.then_some(*key));
                }
                // Releases do nothing by themselves, and egui may be waiting for one.
                !pressed || !(recording || ignored)
            }
            Event::Copy | Event::Cut | Event::Paste(_) | Event::PasteImage(_) => {
                if recording {
                    self.recorder.press_unknown();
                }
                !recording
            }
            Event::Text(_) | Event::Ime(_) => false,
            _ => true,
        }
    }

    fn recorded(&mut self, recorded: Recorded, pressed: Option<Key>) {
        match recorded {
            Recorded::Partial(text) => self.partial = text,
            Recorded::Done(text) => {
                self.finished = self.target.map(|id| (id, text));
                self.ignored.extend(pressed);
                self.stop();
            }
        }
    }
}

/// The name of a key in config files. egui does not tell the number pad's keys from the others,
/// except for the plus sign, which has no key of its own on a US keyboard.
fn key_name(key: Key) -> Option<&'static str> {
    Some(match key {
        Key::ControlLeft => "ctrl",
        Key::ShiftLeft => "shift",
        Key::AltLeft => "alt",
        Key::SuperLeft => "super",
        Key::ControlRight => "rightctrl",
        Key::ShiftRight => "rightshift",
        Key::AltRight => "rightalt",
        Key::SuperRight => "rightsuper",

        Key::A => "a",
        Key::B => "b",
        Key::C => "c",
        Key::D => "d",
        Key::E => "e",
        Key::F => "f",
        Key::G => "g",
        Key::H => "h",
        Key::I => "i",
        Key::J => "j",
        Key::K => "k",
        Key::L => "l",
        Key::M => "m",
        Key::N => "n",
        Key::O => "o",
        Key::P => "p",
        Key::Q => "q",
        Key::R => "r",
        Key::S => "s",
        Key::T => "t",
        Key::U => "u",
        Key::V => "v",
        Key::W => "w",
        Key::X => "x",
        Key::Y => "y",
        Key::Z => "z",
        Key::Num0 => "0",
        Key::Num1 => "1",
        Key::Num2 => "2",
        Key::Num3 => "3",
        Key::Num4 => "4",
        Key::Num5 => "5",
        Key::Num6 => "6",
        Key::Num7 => "7",
        Key::Num8 => "8",
        Key::Num9 => "9",

        Key::F1 => "f1",
        Key::F2 => "f2",
        Key::F3 => "f3",
        Key::F4 => "f4",
        Key::F5 => "f5",
        Key::F6 => "f6",
        Key::F7 => "f7",
        Key::F8 => "f8",
        Key::F9 => "f9",
        Key::F10 => "f10",
        Key::F11 => "f11",
        Key::F12 => "f12",
        Key::F13 => "f13",
        Key::F14 => "f14",
        Key::F15 => "f15",
        Key::F16 => "f16",
        Key::F17 => "f17",
        Key::F18 => "f18",
        Key::F19 => "f19",
        Key::F20 => "f20",
        Key::F21 => "f21",
        Key::F22 => "f22",
        Key::F23 => "f23",
        Key::F24 => "f24",

        Key::Enter => "enter",
        Key::Escape => "esc",
        Key::Tab => "tab",
        Key::Space => "space",
        Key::Backspace => "backspace",
        Key::Delete => "delete",
        Key::Insert => "insert",
        Key::Home => "home",
        Key::End => "end",
        Key::PageUp => "pageup",
        Key::PageDown => "pagedown",
        Key::ArrowUp => "up",
        Key::ArrowDown => "down",
        Key::ArrowLeft => "left",
        Key::ArrowRight => "right",
        Key::PrintScreen => "print",
        Key::Pause => "pause",
        Key::Menu => "menu",
        Key::CapsLock => "capslock",
        Key::NumLock => "numlock",
        Key::ScrollLock => "scrolllock",

        Key::Minus => "minus",
        Key::Equals => "equal",
        Key::OpenBracket => "leftbracket",
        Key::CloseBracket => "rightbracket",
        Key::Semicolon => "semicolon",
        Key::Quote => "apostrophe",
        Key::Backtick => "grave",
        Key::Backslash => "backslash",
        Key::Comma => "comma",
        Key::Period => "period",
        Key::Slash => "slash",
        Key::Plus => "kpplus",

        Key::AudioVolumeMute => "mute",
        Key::AudioVolumeDown => "volume-down",
        Key::AudioVolumeUp => "volume-up",
        Key::MediaPlayPause => "play-pause",
        Key::MediaTrackNext => "next-track",
        Key::MediaTrackPrevious => "previous-track",
        Key::MediaStop => "stop",
        Key::Eject => "eject",
        Key::LaunchApp2 => "calculator",
        Key::LaunchMail => "mail",
        Key::BrowserHome => "home-page",
        Key::BrowserSearch => "search",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use eframe::egui::Modifiers;
    use k40d::keys::key_code;

    use super::*;

    fn key(key: Key, pressed: bool) -> Event {
        let modifiers = Modifiers::NONE;
        Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers }
    }

    /// Returns what is left of the events for the window.
    fn feed(recording: &mut Recording, events: Vec<Event>) -> Vec<Event> {
        let mut input = RawInput { events, ..RawInput::default() };
        recording.filter(&mut input);
        input.events
    }

    fn started() -> Recording {
        let mut recording = Recording::default();
        recording.start(Id::unique("button"), &Context::default());
        recording
    }

    fn finished(recording: &Recording) -> Option<&str> {
        recording.finished.as_ref().map(|(_, text)| text.as_str())
    }

    #[test]
    fn names_are_known_to_the_daemon_and_unique() {
        let mut names: Vec<_> = Key::ALL.iter().filter_map(|k| key_name(*k)).collect();
        assert!(names.iter().all(|n| key_code(n).is_some()), "{names:?}");
        let count = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), count);
        // Everything on offer can be recorded, except for these.
        let missing: Vec<_> = shortcut::KEY_NAMES.iter().filter(|n| !names.contains(n)).collect();
        assert!(missing.iter().all(|n| n.starts_with("kp") || n.starts_with("mouse-")));
    }

    #[test]
    fn recording_hides_the_keys_from_the_window() {
        let mut r = started();
        let events = vec![key(Key::ControlLeft, true), key(Key::S, true), Event::Text("s".into())];
        assert_eq!(feed(&mut r, events), []);
        assert_eq!(finished(&r), Some("ctrl+s"));
        // Not even when held for longer.
        assert_eq!(feed(&mut r, vec![key(Key::S, true)]), []);
        feed(&mut r, vec![key(Key::S, false)]);
        assert_eq!(feed(&mut r, vec![key(Key::S, true)]).len(), 1);
    }

    #[test]
    fn positions_count_and_not_characters() {
        let mut r = started();
        // The key labelled A on a French keyboard.
        feed(
            &mut r,
            vec![Event::Key {
                key: Key::A,
                physical_key: Some(Key::Q),
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
        );
        assert_eq!(finished(&r), Some("q"));
    }

    #[test]
    fn clipboard_shortcuts() {
        let mut r = started();
        assert_eq!(feed(&mut r, vec![key(Key::ControlLeft, true), Event::Copy]), []);
        assert_eq!(finished(&r), None);
        feed(&mut r, vec![key(Key::C, false)]);
        assert_eq!(finished(&r), Some("ctrl+c"));
    }

    #[test]
    fn losing_the_focus_ends_it() {
        let mut r = started();
        feed(&mut r, vec![key(Key::AltLeft, true)]);
        feed(&mut r, vec![Event::WindowFocused(false), key(Key::AltLeft, false)]);
        assert_eq!((r.target, finished(&r)), (None, None));
    }
}
