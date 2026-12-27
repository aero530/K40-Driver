//! Settings stored on the device itself.

use eframe::egui::Ui;
use serde_json::{json, Value};

use super::{choice, problem, text, Store};

pub fn show(ui: &mut Ui, store: &mut Store) {
    let v = store.v;
    ui.strong("Device");
    let sleep = [
        ("Leave unchanged", None),
        ("15 minutes", Some(15)),
        ("30 minutes", Some(30)),
        ("60 minutes", Some(60)),
    ];
    if let Some(value) = setting(ui, "Sleep after", &sleep, &v["sleep"], &v["deviceSleep"]) {
        store.send(json!({ "cmd": "set_sleep", "minutes": value }));
    }
    problem(ui, text(&v["sleepProblem"]));

    let rotation = [
        ("Leave unchanged", None),
        ("Position 1", Some(1)),
        ("Position 2", Some(2)),
        ("Position 3", Some(3)),
        ("Position 4", Some(4)),
    ];
    let (value, device) = (&v["rotation"], &v["deviceRotation"]);
    if let Some(value) = setting(ui, "Screen rotation", &rotation, value, device) {
        store.send(json!({ "cmd": "set_rotation", "rotation": value }));
    }
    problem(ui, text(&v["rotationProblem"]));
}

/// `device` is the device's own value, shown while the configuration leaves it alone.
fn setting(
    ui: &mut Ui,
    name: &str,
    options: &[(&str, Option<i64>)],
    value: &Value,
    device: &Value,
) -> Option<Option<i64>> {
    ui.label(name);
    let labels: Vec<&str> = options.iter().map(|(label, _)| *label).collect();
    let find = |value: &Value| options.iter().position(|(_, v)| json!(v) == *value);
    let selected = find(value);
    let shown = match (selected, find(device)) {
        (Some(0), Some(current)) if current > 0 => format!("{} (current)", labels[current]),
        (Some(selected), _) => labels[selected].into(),
        // Not on offer; the problem below says why.
        (None, _) => value.to_string(),
    };
    choice(ui, name, &shown, &labels, selected).map(|i| options[i].1)
}
