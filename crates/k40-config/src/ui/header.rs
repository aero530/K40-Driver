//! Device state in one line, with messages about the driver below it.

use eframe::egui::{vec2, Align, Color32, Frame, Layout, Response, Sense, Sides, Stroke, Ui};
use serde_json::Value;

use super::{text, Store, BLUE, GREEN, ORANGE, RED};

pub fn show(ui: &mut Ui, store: &mut Store) {
    status(ui, store.v);
    banners(ui, store);
}

fn status(ui: &mut Ui, v: &Value) {
    let connected = v["connected"] == true;
    let daemon = text(&v["daemon"]);
    let device = match daemon {
        "running" if !connected => "K40 not connected",
        "running" => match text(&v["transport"]) {
            "usb" => "Connected via USB",
            "bluetooth" => "Connected via Bluetooth",
            _ => "Connected",
        },
        "starting" => "Starting the driver…",
        "unknown" => "Looking for the driver…",
        _ => "Driver not running",
    };
    ui.horizontal(|ui| {
        let color = match daemon {
            _ if connected => GREEN,
            "running" => ORANGE,
            _ => RED,
        };
        dot(ui, 10.0, color);
        ui.strong(device);
        if connected {
            let battery = v["battery"].as_i64().map_or("unknown".into(), |n| format!("{n}%"));
            fact(ui, "Battery", &battery);
            fact(ui, "Active group", text(&v["activeGroupName"]));
            fact(ui, "Firmware", text(&v["firmware"]));
        }
        // Of this program, to tell apart from the device's firmware.
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.weak(concat!("Version ", env!("CARGO_PKG_VERSION")));
        });
    });
}

fn fact(ui: &mut Ui, name: &str, value: &str) {
    if !value.is_empty() {
        ui.add_space(12.0);
        ui.weak(name);
        ui.label(value);
    }
}

pub fn dot(ui: &mut Ui, size: f32, color: Color32) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    ui.painter().circle_filled(rect.center(), size / 2.0, color);
    response
}

fn banners(ui: &mut Ui, store: &mut Store) {
    let v = store.v;
    let daemon = text(&v["daemon"]);
    let (error, load_error) = (text(&v["error"]), text(&v["loadError"]));

    if daemon == "stopped" || daemon == "starting" {
        let what = if v["loaded"] == true { "saved" } else { "loaded" };
        let message = format!(
            "The driver (k40d) is not running, so the K40 does nothing and its configuration \
             cannot be {what}."
        );
        let button = if daemon == "starting" { "Starting…" } else { "Start the driver" };
        if banner(ui, BLUE, &message, Some((button, daemon == "stopped"))) {
            store.send_plain("start_daemon");
        }
    }
    if daemon == "no-bus" {
        let message = format!("There is no D-Bus session to reach the driver through: {error}");
        banner(ui, RED, &message, None);
    } else if !error.is_empty() && banner(ui, RED, error, Some(("Dismiss", true))) {
        store.send_plain("dismiss_error");
    }
    if !load_error.is_empty() {
        let message = format!("The configuration file cannot be read:\n{load_error}");
        if banner(ui, RED, &message, Some(("Start over from the defaults", true))) {
            store.send_plain("use_defaults");
        }
    } else if v["configError"] != "" {
        let message = "The driver is not using the saved configuration because parts of it are \
                       not valid. Correct them and apply.";
        banner(ui, BLUE, message, None);
    }
}

/// A message across the window; `button` is a text and whether it is enabled. Returns whether
/// the button was clicked.
fn banner(ui: &mut Ui, accent: Color32, message: &str, button: Option<(&str, bool)>) -> bool {
    // An endless message must not push the rest out of the window.
    let message = message.lines().take(8).collect::<Vec<_>>().join("\n");
    ui.add_space(4.0);
    Frame::new()
        .fill(accent.gamma_multiply(0.15))
        .stroke(Stroke::new(1.0, accent.gamma_multiply(0.6)))
        .corner_radius(4)
        .inner_margin(8)
        .show(ui, |ui| {
            let (_, clicked) = Sides::new().shrink_left().wrap().show(
                ui,
                |ui| ui.label(message),
                |ui| {
                    button.is_some_and(|(text, enabled)| {
                        ui.add_enabled_ui(enabled, |ui| ui.button(text)).inner.clicked()
                    })
                },
            );
            clicked
        })
        .inner
}
