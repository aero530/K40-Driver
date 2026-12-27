//! Edits the action of one slot: a key, a preset button, or one direction of a dial.

use eframe::egui::{vec2, Button, DragValue, Ui};
use serde_json::{json, Value};

use super::{choice, choose, keys, list, problem, row_from_right, text, title, Store};
use crate::shortcut;

/// The four modifiers offered as boxes: name in the config, name on the keyboard.
const MODIFIERS: [(&str, &str); 4] =
    [("ctrl", "Ctrl"), ("shift", "Shift"), ("alt", "Alt"), ("super", "Meta")];

/// The kinds of action, with what each starts out as.
fn kinds() -> [(&'static str, Value); 7] {
    [
        ("Nothing", json!({ "kind": "none" })),
        ("Key combination", json!({ "kind": "key", "combo": "" })),
        ("Macro", json!({ "kind": "macro", "steps": [""] })),
        ("Mouse button", json!({ "kind": "mouse", "button": "left" })),
        ("Scroll", json!({ "kind": "scroll", "direction": "down", "amount": 1, "with": "" })),
        ("Media key", json!({ "kind": "media", "name": "play-pause" })),
        ("Switch group", json!({ "kind": "group", "target": "next" })),
    ]
}

pub fn show(ui: &mut Ui, store: &mut Store, slot: &str) {
    let v = store.v;
    let info = &v["slots"][slot];
    let action = &info["action"];
    ui.push_id(slot, |ui| {
        if let Some(action) = editor(ui, store, action, text(&info["summary"])) {
            store.send(json!({ "cmd": "set_action", "slot": slot, "action": action }));
        }
        problem(ui, text(&info["problem"]));
    });
}

/// Returns the new action if it was changed.
fn editor(ui: &mut Ui, store: &mut Store, action: &Value, summary: &str) -> Option<Value> {
    let kinds = kinds();
    let kind = kinds.iter().position(|(_, a)| a["kind"] == action["kind"]);
    let names = kinds.each_ref().map(|(name, _)| *name);
    let shown = kind.map_or("Not editable here", |i| names[i]);
    if let Some(picked) = choice(ui, "Action", shown, &names, kind) {
        // Picking the same kind again must not reset it.
        return (Some(picked) != kind).then(|| kinds[picked].1.clone());
    }

    // An action has one field to edit, except for scrolling.
    let (field, value) = match text(&action["kind"]) {
        "key" => ("combo", keys::combo(ui, store, text(&action["combo"]))?.into()),
        "macro" => ("steps", steps(ui, store, list(&action["steps"]))?.into()),
        "mouse" => {
            ("button", pick(ui, "Mouse button", list(&store.choices["mouse"]), &action["button"])?)
        }
        "media" => ("name", pick(ui, "Media key", list(&store.choices["media"]), &action["name"])?),
        "scroll" => scroll(ui, action)?,
        "group" => ("target", target(ui, store, &action["target"])?),
        "other" => {
            ui.label(summary);
            return None;
        }
        _ => return None,
    };
    let mut action = action.clone();
    action[field] = value;
    Some(action)
}

/// A drop-down list of names from the config, made readable.
fn pick(ui: &mut Ui, name: &str, values: &[Value], value: &Value) -> Option<Value> {
    let titles: Vec<String> = values.iter().map(|v| title(text(v))).collect();
    let selected = values.iter().position(|v| v == value);
    choose(ui, name, &titles, selected).map(|i| values[i].clone())
}

fn scroll(ui: &mut Ui, action: &Value) -> Option<(&'static str, Value)> {
    let mut change = None;
    ui.horizontal(|ui| {
        let directions = ["up", "down", "left", "right"].map(Value::from);
        ui.scope(|ui| {
            ui.set_max_width(180.0);
            let direction = pick(ui, "Scroll direction", &directions, &action["direction"]);
            change = direction.map(|d| ("direction", d));
        });
        ui.label("Amount");
        let mut amount = action["amount"].as_i64().unwrap_or(1);
        // A value from the file that is out of range stays until it is edited.
        let field = DragValue::new(&mut amount)
            .range(1..=100)
            .clamp_existing_to_range(false)
            .speed(0.1)
            .min_size(vec2(60.0, 0.0));
        let response = ui.name_inputs("Scroll amount", |ui| ui.add(field));
        if response.on_hover_text("Drag, or click to type").changed() {
            change = Some(("amount", amount.into()));
        }
    });
    // Keys held while the wheel turns, as in Ctrl+scroll.
    let with = text(&action["with"]);
    ui.horizontal(|ui| {
        ui.label("Holding");
        if let Some(with) = modifiers(ui, with) {
            change = Some(("with", with.into()));
        }
    });
    change
}

/// Boxes for the modifiers in `combo`; returns it with the change made.
pub fn modifiers(ui: &mut Ui, combo: &str) -> Option<String> {
    let mut change = None;
    for (name, title) in MODIFIERS {
        let mut held = shortcut::contains(combo, name);
        if ui.checkbox(&mut held, title).changed() {
            change = Some(shortcut::set_modifier(combo, name, held));
        }
    }
    change
}

fn target(ui: &mut Ui, store: &Store, target: &Value) -> Option<Value> {
    let mut values = vec![json!("next"), json!("previous")];
    let mut titles = vec!["Next group".to_owned(), "Previous group".to_owned()];
    for (i, group) in list(&store.v["groups"]).iter().enumerate() {
        values.push(json!(i + 1));
        titles.push(format!("Group {}: {}", i + 1, text(&group["name"])));
    }
    let selected = values.iter().position(|v| v == target);
    choose(ui, "Group", &titles, selected).map(|i| values[i].clone())
}

/// Macro steps: strings are key combinations, numbers are delays in milliseconds.
fn steps(ui: &mut Ui, store: &mut Store, steps: &[Value]) -> Option<Vec<Value>> {
    let mut new = steps.to_vec();
    let mut changed = false;
    for (i, step) in steps.iter().enumerate() {
        ui.push_id(i, |ui| {
            row_from_right(ui, |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                if ui.button("×").on_hover_text("Remove step").clicked() {
                    new.remove(i);
                    changed = true;
                }
                let up = ui.add_enabled(i > 0, Button::new("↑"));
                if up.on_hover_text("Move step up").clicked() {
                    new.swap(i - 1, i);
                    changed = true;
                }
                let value: Option<Value> = match step.as_i64() {
                    Some(delay) => wait(ui, delay).map(Value::from),
                    None => keys::field(ui, store, text(step)).map(Value::from),
                };
                // After a click above the positions no longer match.
                if let (Some(value), false) = (value, changed) {
                    new[i] = value;
                    changed = true;
                }
            });
        });
    }
    ui.horizontal(|ui| {
        if ui.button("+ Add shortcut").clicked() {
            new.push("".into());
            changed = true;
        }
        if ui.button("+ Add delay").clicked() {
            new.push(50.into());
            changed = true;
        }
    });
    changed.then_some(new)
}

fn wait(ui: &mut Ui, mut delay: i64) -> Option<i64> {
    let size = vec2(ui.available_width(), ui.spacing().interact_size.y);
    let field = DragValue::new(&mut delay)
        .range(0..=10000)
        .clamp_existing_to_range(false)
        .prefix("Wait ")
        .suffix(" ms");
    let response = ui.name_inputs("Delay", |ui| ui.add_sized(size, field));
    response.on_hover_text("Drag, or click to type").changed().then_some(delay)
}
