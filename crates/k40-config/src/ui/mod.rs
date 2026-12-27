//! What the window shows. Every part draws from the session's JSON view and answers with
//! commands; none of them keeps settings of its own.

pub mod action;
pub mod binding;
pub mod device;
pub mod dialogs;
pub mod footer;
pub mod groups;
pub mod header;
pub mod keys;
pub mod settings;
pub mod theme;

use eframe::egui::{vec2, Align, Color32, ComboBox, Layout, RichText, TextEdit, Ui};
use serde_json::{json, Value};

use keys::Recording;

pub const RED: Color32 = Color32::from_rgb(0xda, 0x44, 0x53);
pub const GREEN: Color32 = Color32::from_rgb(0x27, 0xae, 0x60);
pub const ORANGE: Color32 = Color32::from_rgb(0xf6, 0x74, 0x00);
pub const BLUE: Color32 = Color32::from_rgb(0x2f, 0x8d, 0xc8);

/// What the parts of the window share while a frame is drawn.
pub struct Store<'a> {
    /// See `Session::view`.
    pub v: &'a Value,
    /// See `session::choices`.
    pub choices: &'a Value,
    pub recording: &'a mut Recording,
    /// Commands to carry out after the frame, see `session::Command`.
    pub commands: Vec<Value>,
}

impl Store<'_> {
    pub fn send(&mut self, command: Value) {
        self.commands.push(command);
    }

    /// For commands without arguments.
    pub fn send_plain(&mut self, cmd: &str) {
        self.send(json!({ "cmd": cmd }));
    }

    /// The selected group.
    pub fn group(&self) -> usize {
        index(&self.v["group"]).unwrap_or(0)
    }

    pub fn group_name(&self) -> &str {
        text(&self.v["groups"][self.group()]["name"])
    }
}

/// The string in `value`, empty if there is none.
pub fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

pub fn index(value: &Value) -> Option<usize> {
    value.as_u64().and_then(|n| usize::try_from(n).ok())
}

pub fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

/// "leftbracket" -> "Leftbracket", "play-pause" -> "Play pause"
pub fn title(name: &str) -> String {
    let mut chars = name.chars();
    let first = chars.next().map(|c| c.to_ascii_uppercase());
    first.into_iter().chain(chars).collect::<String>().replace('-', " ")
}

pub fn control_name(control: &str) -> String {
    match control {
        "outer" => "Outer ring".into(),
        "inner" => "Inner dial".into(),
        "previous" => "Preset button <".into(),
        "next" => "Preset button >".into(),
        key => format!("Key {}", key.trim_start_matches("key")),
    }
}

/// What is wrong with the field above. Takes no space if nothing is.
fn problem(ui: &mut Ui, text: &str) {
    if !text.is_empty() {
        ui.label(RichText::new(text).color(RED));
    }
}

/// A drop-down list over the full width; returns what was picked. `selected` is `None` for a
/// value that is not on offer.
fn choice<S: AsRef<str>>(
    ui: &mut Ui,
    name: &str,
    shown: &str,
    items: &[S],
    selected: Option<usize>,
) -> Option<usize> {
    let mut picked = None;
    ui.name_inputs(name, |ui| {
        ComboBox::from_id_salt(name)
            .width(ui.available_width())
            .height(360.0)
            .truncate()
            .selected_text(shown)
            .show_ui(ui, |ui| {
                for (i, item) in items.iter().enumerate() {
                    if ui.selectable_label(selected == Some(i), item.as_ref()).clicked() {
                        picked = Some(i);
                    }
                }
            });
    });
    picked
}

/// Like [`choice`], showing the selected item.
fn choose<S: AsRef<str>>(
    ui: &mut Ui,
    name: &str,
    items: &[S],
    selected: Option<usize>,
) -> Option<usize> {
    let shown = selected.and_then(|i| items.get(i)).map_or("", S::as_ref);
    choice(ui, name, shown, items, selected)
}

/// A text field over the full width; returns the new text if it was edited.
fn edit(ui: &mut Ui, name: &str, text: &str, hint: &str, max: Option<usize>) -> Option<String> {
    let mut text = text.to_owned();
    let mut field =
        TextEdit::singleline(&mut text).id_salt(name).hint_text(hint).desired_width(f32::INFINITY);
    if let Some(max) = max {
        field = field.char_limit(max);
    }
    let response = ui.name_inputs(name, |ui| ui.add(field));
    response.changed().then_some(text)
}

/// One line filled from the right, so that the last thing added gets what space is left.
fn row_from_right<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let size = vec2(ui.available_width(), ui.spacing().interact_size.y);
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), add).inner
}
