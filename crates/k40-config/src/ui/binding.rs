//! Everything about the selected control.

use eframe::egui::{RichText, Ui};
use serde_json::json;

use super::{action, choice, control_name, edit, index, list, problem, text, Store};

pub fn show(ui: &mut Ui, store: &mut Store) {
    let v = store.v;
    let control = text(&v["control"]);
    let is_dial = control == "outer" || control == "inner";
    let key: Option<usize> = control.strip_prefix("key").and_then(|n| n.parse().ok());

    ui.label(RichText::new(control_name(control)).heading().strong());
    if is_dial || key.is_some() {
        ui.weak(format!("In group “{}”", store.group_name()));
    } else {
        ui.weak("The preset buttons do the same in every group.");
    }
    ui.add_space(6.0);

    // Fields of different controls must not share a cursor or an undo history.
    ui.push_id((store.group(), control), |ui| {
        if let Some(key) = key {
            let info = &v["slots"][control];
            ui.label("Label on the screen");
            let max = index(&store.choices["maxText"]);
            if let Some(label) = edit(ui, "Label", text(&info["label"]), "", max) {
                store.send(json!({ "cmd": "set_label", "key": key, "label": label }));
            }
            problem(ui, text(&info["labelProblem"]));
            ui.add_space(6.0);
        }
        if is_dial {
            dial_function(ui, store, control);
            ui.add_space(6.0);
            ui.label("Clockwise");
            action::show(ui, store, &format!("{control}_cw"));
            ui.add_space(12.0);
            ui.label("Counter-clockwise");
            action::show(ui, store, &format!("{control}_ccw"));
        } else {
            ui.label("Action");
            action::show(ui, store, control);
        }
    });
}

/// Ready-made pairs of actions for a dial; picking one fills in both directions.
fn dial_function(ui: &mut Ui, store: &mut Store, dial: &str) {
    let functions: Vec<String> = list(&store.choices["dialFunctions"])
        .iter()
        .map(|f| format!("{}: {}", text(&f["section"]), text(&f["name"])))
        .collect();
    let current = index(&store.v["dialFunctions"][dial]);
    let shown = current.and_then(|i| functions.get(i)).map_or("Custom", String::as_str);
    ui.label("Function");
    if let Some(function) = choice(ui, "Dial function", shown, &functions, current) {
        store.send(json!({ "cmd": "set_dial_function", "dial": dial, "function": function }));
    }
}
