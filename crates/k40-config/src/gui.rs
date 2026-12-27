//! The application: command line, main window, and what connects it to the session.

use std::{
    env,
    process::ExitCode,
    sync::mpsc,
    time::{Duration, Instant},
};

use eframe::egui::{
    CentralPanel, ColorImage, Context, Frame, IconData, Key, Margin, Modifiers, Panel, RawInput,
    ScrollArea, Theme, Ui, ViewportBuilder, ViewportCommand,
};
use serde_json::{json, Value};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

use crate::{
    client::{self, Event, Request},
    session::{self, Session},
    ui::{
        binding, device, dialogs, footer, groups, header, keys::Recording, settings, text, theme,
        Store,
    },
};

const USAGE: &str = "\
Usage: k40-config [options]

Configuration of the Huion Keydial Remote K40. Needs the k40d daemon.

  --version            print the version and quit

For testing:
  --send JSON          carry out a command once the config is loaded; repeatable
  --screenshot FILE    save a picture of the window as PNG, then quit";

/// Desktop file without its extension. Wayland finds the window's icon and name through it.
const APP_ID: &str = "org.k40.K40Config";
const TITLE: &str = "K40 Configuration";

/// Time for the daemon to answer and for the layout to settle.
const SETTLE_TIME: Duration = Duration::from_millis(1500);

#[derive(Default)]
struct Debug {
    send: Vec<String>,
    screenshot: Option<String>,
    /// When the commands were carried out.
    started: Option<Instant>,
}

pub fn main() -> ExitCode {
    let mut debug = Debug::default();
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        let value = match arg.as_str() {
            "--help" | "-h" => {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            "--version" | "-V" => {
                println!("k40-config {}", env!("CARGO_PKG_VERSION"));
                return ExitCode::SUCCESS;
            }
            "--send" | "--screenshot" => args.next(),
            _ => {
                eprintln!("unknown option {arg}\n{USAGE}");
                return ExitCode::from(2);
            }
        };
        let Some(value) = value else {
            eprintln!("{arg} needs a value\n{USAGE}");
            return ExitCode::from(2);
        };
        if arg == "--send" {
            debug.send.push(value);
        } else {
            debug.screenshot = Some(value);
        }
    }

    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_app_id(APP_ID)
            .with_title(TITLE)
            .with_inner_size([1120.0, 760.0])
            .with_min_inner_size([900.0, 560.0])
            // Instead of egui's own; the desktop file has the real one.
            .with_icon(IconData::default()),
        // See `theme::set_up`.
        system_font_fallback: false,
        ..eframe::NativeOptions::default()
    };
    let create: eframe::AppCreator = Box::new(|cc| Ok(Box::new(App::new(&cc.egui_ctx, debug))));
    match eframe::run_native(APP_ID, options, create) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("k40-config: cannot open the window: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Closing the window with unsaved changes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Closing {
    No,
    Asking,
    /// Close once the changes are saved.
    Applying,
    Now,
}

struct App {
    session: Session,
    choices: Value,
    requests: UnboundedSender<Request>,
    events: mpsc::Receiver<Event>,
    recording: Recording,
    lights: device::Lights,
    closing: Closing,
    title: &'static str,
    debug: Debug,
}

impl App {
    fn new(ctx: &Context, debug: Debug) -> App {
        theme::set_up(ctx);
        ctx.set_theme(Theme::Light);
        let (requests, requests_rx) = unbounded_channel();
        let (events_tx, events) = mpsc::channel();
        let thread_ctx = ctx.clone();
        std::thread::spawn(move || talk(&thread_ctx, requests_rx, &events_tx));
        App {
            session: Session::default(),
            choices: session::choices(),
            requests,
            events,
            recording: Recording::default(),
            lights: device::Lights::default(),
            closing: Closing::No,
            title: TITLE,
            debug,
        }
    }

    fn command(&mut self, command: &str) {
        match self.session.command(command) {
            Ok(Some(request)) => {
                // Fails only without a session bus, which is already on display.
                let _ = self.requests.send(request);
            }
            Ok(None) => {}
            Err(e) => eprintln!("k40-config: {command}: {e}"),
        }
    }

    fn event(&mut self, ctx: &Context, event: Event) {
        match event {
            Event::Button { control, pressed } => self.lights.button(control, pressed),
            Event::Dial { dial, direction } => self.lights.dial(&dial, &direction),
            event => {
                self.session.event(&event);
                if matches!(event, Event::Applied(_)) && self.closing == Closing::Applying {
                    self.close(ctx);
                }
            }
        }
    }

    fn close(&mut self, ctx: &Context) {
        self.closing = Closing::Now;
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }

    fn dialogs(&mut self, ctx: &Context, store: &mut Store) {
        let v = store.v;
        if v["conflict"] == true {
            let message = "The configuration was changed outside this window since it was \
                           loaded. Which version should be kept?";
            let answers = [("Mine", true), ("The other", true), ("Cancel", true)];
            match dialogs::ask(ctx, "Changed elsewhere", message, &answers) {
                Some(0) => store.send(json!({ "cmd": "apply", "overwrite": true })),
                Some(1) => store.send_plain("take_theirs"),
                Some(_) => store.send_plain("dismiss_conflict"),
                None => {}
            }
            return;
        }
        // A failed apply: stay, so that the reason can be read.
        if self.closing == Closing::Applying && v["applying"] == false && v["dirty"] == true {
            self.closing = Closing::No;
        }
        if self.closing == Closing::Asking {
            let can_apply = v["daemon"] == "running";
            let answers = [("Apply", can_apply), ("Discard", true), ("Cancel", true)];
            let message = "Apply the changes before closing?";
            match dialogs::ask(ctx, "Unsaved changes", message, &answers) {
                Some(0) => {
                    self.closing = Closing::Applying;
                    store.send_plain("apply");
                }
                Some(1) => self.close(ctx),
                Some(_) => self.closing = Closing::No,
                None => {}
            }
        }
    }

    /// Carry out `--send` and `--screenshot`.
    fn debug(&mut self, ctx: &Context, v: &Value) {
        let Some(started) = self.debug.started else {
            if v["loaded"] == true || v["daemon"] == "stopped" || v["loadError"] != "" {
                self.debug.started = Some(Instant::now());
                for command in std::mem::take(&mut self.debug.send) {
                    self.command(&command);
                }
                ctx.request_repaint();
            }
            return;
        };
        if self.debug.screenshot.is_none() {
            return;
        }
        let left = SETTLE_TIME.saturating_sub(started.elapsed());
        if !left.is_zero() {
            ctx.request_repaint_after(left);
        } else if let Some(path) = self.debug.screenshot.take() {
            ctx.request_screenshot(move |picture| match save(&picture, &path) {
                Ok(()) => std::process::exit(0),
                Err(e) => {
                    eprintln!("k40-config: cannot save {path}: {e}");
                    std::process::exit(1);
                }
            });
        }
    }
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, _ctx: &Context, raw_input: &mut RawInput) {
        self.recording.filter(raw_input);
    }

    fn logic(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        while let Ok(event) = self.events.try_recv() {
            self.event(ctx, event);
        }
        let dirty = self.session.is_dirty();
        let title = if dirty { "K40 Configuration *" } else { TITLE };
        if self.title != title {
            self.title = title;
            ctx.send_viewport_cmd(ViewportCommand::Title(title.into()));
        }
        let close = ctx.input(|i| i.viewport().close_requested());
        if close && dirty && self.closing != Closing::Now {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.closing = Closing::Asking;
        }
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let v = self.session.view();
        if v["connected"] == false {
            // A release cannot arrive without the daemon.
            self.lights = device::Lights::default();
        }
        let choices = std::mem::take(&mut self.choices);
        let mut recording = std::mem::take(&mut self.recording);
        let mut store =
            Store { v: &v, choices: &choices, recording: &mut recording, commands: Vec::new() };

        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::S)) {
            store.send_plain("apply");
        }
        window(ui, &mut store, &self.lights);
        self.dialogs(&ctx, &mut store);

        let commands = store.commands;
        recording.end_frame();
        self.recording = recording;
        self.choices = choices;
        for command in &commands {
            self.command(&command.to_string());
        }
        if !commands.is_empty() {
            // What was just drawn is out of date.
            ctx.request_repaint();
        }
        self.debug(&ctx, &v);
    }
}

fn window(ui: &mut Ui, store: &mut Store, lights: &device::Lights) {
    let margin = Frame::side_top_panel(ui.style()).inner_margin(12);
    Panel::top("header").frame(margin).show(ui, |ui| header::show(ui, store));
    if store.v["loaded"] != true {
        CentralPanel::default().show(ui, |_| {});
        return;
    }
    Panel::bottom("footer").frame(margin).show(ui, |ui| footer::show(ui, store));

    let side = margin.inner_margin(Margin { left: 12, right: 4, top: 12, bottom: 4 });
    Panel::left("groups").frame(side).resizable(false).exact_size(248.0).show(ui, |ui| {
        column(ui, "groups", |ui| {
            groups::show(ui, store);
            ui.add_space(20.0);
            settings::show(ui, store);
        });
    });
    Panel::right("binding").frame(side).resizable(false).exact_size(396.0).show(ui, |ui| {
        let control = text(&store.v["control"]);
        column(ui, control, |ui| binding::show(ui, store));
    });
    CentralPanel::default().show(ui, |ui| device::show(ui, store, lights));
}

/// Scrolls if the window is too low; the margin keeps the scroll bar off the contents.
fn column(ui: &mut Ui, name: &str, add: impl FnOnce(&mut Ui)) {
    ScrollArea::vertical().id_salt(name).auto_shrink(false).show(ui, |ui| {
        Frame::new().inner_margin(Margin { right: 8, ..Margin::ZERO }).show(ui, add);
    });
}

/// The D-Bus thread. Each event wakes the window up.
fn talk(ctx: &Context, requests: UnboundedReceiver<Request>, events: &mpsc::Sender<Event>) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("cannot start the D-Bus thread");
    // An error means that the desktop has no such setting.
    runtime.spawn(theme::follow_desktop(ctx.clone()));
    runtime.block_on(client::run(requests, |event| {
        // Fails only while the window is being closed.
        let _ = events.send(event);
        ctx.request_repaint();
    }));
}

fn save(picture: &ColorImage, path: &str) -> image::ImageResult<()> {
    let [width, height] = picture.resolution().map(|n| n as u32);
    let format = image::ImageFormat::Png;
    let color = image::ColorType::Rgba8;
    image::save_buffer_with_format(path, picture.as_raw(), width, height, color, format)
}
