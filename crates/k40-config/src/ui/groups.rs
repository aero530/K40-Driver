//! The list of groups with everything that can be done to them.

use eframe::egui::{vec2, Align, Button, Layout, RichText, Ui};
use serde_json::json;

use super::{edit, header::dot, index, list, problem, text, Store, GREEN, RED};

pub fn show(ui: &mut Ui, store: &mut Store) {
    ui.strong("Groups");
    let v = store.v;
    let selected = store.group();
    for (i, group) in list(&v["groups"]).iter().enumerate() {
        let broken = group["problem"] == true;
        let active = v["connected"] == true && index(&v["activeGroup"]) == Some(i);
        ui.horizontal(|ui| {
            let name = match text(&group["name"]) {
                "" => "(no name)",
                name => name,
            };
            // The marks have their place even if there are none, so that nothing jumps.
            let size = vec2(ui.available_width() - 28.0, 28.0);
            let entry = Button::selectable(selected == i, "")
                .left_text(format!("{}  {name}", i + 1))
                .min_size(size)
                .truncate();
            let clicked = ui
                .allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
                    ui.add(entry).clicked()
                })
                .inner;
            if clicked {
                store.send(json!({ "cmd": "select_group", "index": i }));
            }
            ui.spacing_mut().item_spacing.x = 4.0;
            if broken {
                dot(ui, 8.0, RED).on_hover_text("Has settings that are not valid");
            }
            if active {
                dot(ui, 8.0, GREEN).on_hover_text("Active on the device");
            }
        });
    }
    tools(ui, store);

    ui.add_space(6.0);
    ui.label("Name");
    let max = index(&store.choices["maxText"]);
    let name = ui.push_id(selected, |ui| edit(ui, "Group name", store.group_name(), "", max));
    if let Some(name) = name.inner {
        store.send(json!({ "cmd": "rename_group", "index": selected, "name": name }));
    }
    problem(ui, text(&v["groupProblem"]));

    let show = Button::new("Show on the device").min_size(vec2(ui.available_width(), 0.0));
    if ui.add_enabled(v["canActivate"] == true, show).clicked() {
        store.send_plain("activate_group");
    }
}

fn tools(ui: &mut Ui, store: &mut Store) {
    let count = list(&store.v["groups"]).len();
    let max = index(&store.choices["maxGroups"]).unwrap_or(0);
    let selected = store.group();
    let tool = |ui: &mut Ui, sign: &str, tip: &str, enabled: bool| {
        let button = Button::new(RichText::new(sign).strong()).min_size(vec2(28.0, 0.0));
        ui.add_enabled(enabled, button).on_hover_text(tip).clicked()
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.add_enabled_ui(count < max, |ui| {
            ui.menu_button(RichText::new(" + ").strong(), |ui| {
                if ui.button("Empty group").clicked() {
                    store.send(json!({ "cmd": "add_group" }));
                }
                ui.separator();
                for (i, name) in list(&store.choices["groupPresets"]).iter().enumerate() {
                    if ui.button(text(name)).clicked() {
                        store.send(json!({ "cmd": "add_group", "preset": i }));
                    }
                }
            })
            .response
            .on_hover_text("Add a group")
            .on_disabled_hover_text(format!("The K40 has room for {max} groups"));
        });
        if tool(ui, "−", "Remove this group", count > 1) {
            store.send(json!({ "cmd": "remove_group", "index": selected }));
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let mut to = None;
            if tool(ui, "↓", "Move down", selected + 1 < count) {
                to = Some(selected + 1);
            }
            if tool(ui, "↑", "Move up", selected > 0) {
                to = Some(selected - 1);
            }
            if let Some(to) = to {
                store.send(json!({ "cmd": "move_group", "from": selected, "to": to }));
            }
        });
    });
}
