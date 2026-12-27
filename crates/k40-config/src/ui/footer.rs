//! Problems on the left, saving on the right.

use eframe::egui::{Button, Label, RichText, Sides, Ui};
use serde_json::{json, Value};

use super::{list, text, Store, ORANGE};

pub fn show(ui: &mut Ui, store: &mut Store) {
    let v = store.v;
    let (dirty, applying) = (v["dirty"] == true, v["applying"] == true);
    let (picked, command) = Sides::new().shrink_left().truncate().show(
        ui,
        |ui| {
            let problems = list(&v["problems"]);
            if !problems.is_empty() {
                return problem_list(ui, problems);
            }
            ui.label(match (applying, dirty) {
                (true, _) => "Applying…",
                (_, true) => "Unsaved changes",
                _ => "",
            });
            None
        },
        |ui| {
            let can_revert = dirty && !applying;
            let can_apply = can_revert && v["daemon"] == "running";
            let apply = ui.add_enabled(can_apply, Button::new("Apply")).clicked();
            let revert = ui.add_enabled(can_revert, Button::new("Revert")).clicked();
            match (apply, revert) {
                (true, _) => Some("apply"),
                (_, true) => Some("revert"),
                _ => None,
            }
        },
    );
    if let Some(command) = command {
        store.send_plain(command);
    }
    if let Some(problem) = picked {
        if !problem["group"].is_null() {
            store.send(json!({ "cmd": "select_group", "index": problem["group"] }));
        }
        if !problem["control"].is_null() {
            store.send(json!({ "cmd": "select", "control": problem["control"] }));
        }
    }
}

/// Returns the problem to go to.
fn problem_list<'a>(ui: &mut Ui, problems: &'a [Value]) -> Option<&'a Value> {
    let mut picked = None;
    let count = match problems.len() {
        1 => "⚠ 1 problem".into(),
        n => format!("⚠ {n} problems"),
    };
    ui.menu_button(RichText::new(count).color(ORANGE), |ui| {
        for problem in problems {
            if ui.button(text(&problem["text"])).clicked() {
                picked = Some(problem);
            }
        }
    });
    let first = text(&problems[0]["text"]).split_whitespace().collect::<Vec<_>>().join(" ");
    ui.add(Label::new(first).truncate());
    picked
}
