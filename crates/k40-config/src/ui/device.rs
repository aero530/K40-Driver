//! Schematic drawing of the K40, scaled to fit. Lights up what is pressed on the real one.

use std::{
    collections::HashMap,
    f32::consts::TAU,
    time::{Duration, Instant},
};

use eframe::egui::{
    accesskit::Role, pos2, text::LayoutJob, vec2, Align, Color32, FontId, Painter, Pos2, Rect,
    Response, Sense, Shape, Stroke, StrokeKind, Ui, Vec2, WidgetInfo,
};
use serde_json::json;

use super::{control_name, text, Store, BLUE, RED};

/// Size of the drawing before scaling.
const BODY: Vec2 = vec2(460.0, 610.0);
const DIALS: Pos2 = pos2(230.0, 132.0);
const OUTER_RADIUS: f32 = 110.0;
const INNER_RADIUS: f32 = 65.0;
const SCREEN: Rect = Rect::from_min_max(pos2(98.0, 262.0), pos2(362.0, 536.0));

/// How long a dial stays lit after a turn.
const TURN_TIME: Duration = Duration::from_millis(350);
/// The least time a key is lit, so that a short press is seen as well.
const PRESS_TIME: Duration = Duration::from_millis(120);

/// What happens on the real device.
#[derive(Default)]
pub struct Lights {
    /// When a key was pressed last, and whether it still is.
    keys: HashMap<String, (Instant, bool)>,
    outer: Dial,
    inner: Dial,
}

#[derive(Default)]
struct Dial {
    /// Clockwise steps since the start.
    steps: i32,
    /// When it was turned last, and whether clockwise.
    turned: Option<(Instant, bool)>,
}

impl Lights {
    pub fn button(&mut self, control: String, pressed: bool) {
        let light = self.keys.entry(control).or_insert((Instant::now(), pressed));
        if pressed {
            light.0 = Instant::now();
        }
        light.1 = pressed;
    }

    pub fn dial(&mut self, dial: &str, direction: &str) {
        let clockwise = direction == "cw";
        let dial = if dial == "outer" { &mut self.outer } else { &mut self.inner };
        dial.steps += if clockwise { 1 } else { -1 };
        dial.turned = Some((Instant::now(), clockwise));
    }

    fn key(&self, ui: &Ui, control: &str) -> bool {
        self.keys
            .get(control)
            .is_some_and(|(since, pressed)| *pressed || lit(ui, *since, PRESS_TIME))
    }
}

impl Dial {
    /// Whether it is being turned clockwise, if at all.
    fn direction(&self, ui: &Ui) -> Option<bool> {
        self.turned.filter(|(since, _)| lit(ui, *since, TURN_TIME)).map(|(_, clockwise)| clockwise)
    }
}

/// Whether less than `time` has passed; if so, look again when it has.
fn lit(ui: &Ui, since: Instant, time: Duration) -> bool {
    let left = time.saturating_sub(since.elapsed());
    if !left.is_zero() {
        ui.ctx().request_repaint_after(left);
    }
    !left.is_zero()
}

/// The place of the drawing in the window, and its colors.
struct Canvas {
    painter: Painter,
    origin: Pos2,
    scale: f32,
    face: Color32,
    ink: Color32,
}

impl Canvas {
    fn at(&self, pos: Pos2) -> Pos2 {
        self.origin + pos.to_vec2() * self.scale
    }

    fn rect(&self, rect: Rect) -> Rect {
        Rect::from_min_max(self.at(rect.min), self.at(rect.max))
    }

    /// Fill and outline of a control.
    fn look(
        &self,
        ui: &Ui,
        response: &Response,
        active: bool,
        selected: bool,
    ) -> (Color32, Stroke) {
        let lit = ui.ctx().animate_bool_with_time(response.id.with("lit"), active, 0.08);
        let hover = if response.hovered() { 0.2 } else { 0.0 };
        let fill = self.face.lerp_to_gamma(BLUE, lit.max(hover));
        let outline = if selected || response.has_focus() {
            Stroke::new(3.0 * self.scale, BLUE)
        } else {
            Stroke::new(1.0, self.ink.gamma_multiply(0.35))
        };
        (fill, outline)
    }

    /// Text of at most `rows` lines, centered vertically on `y`.
    fn text(&self, text: &str, size: f32, color: Color32, area: Rect, align: Align, rows: usize) {
        let area = self.rect(area);
        let font = FontId::proportional(size * self.scale);
        let mut job = LayoutJob::simple(text.to_owned(), font, color, area.width());
        job.halign = align;
        job.wrap.max_rows = rows;
        let galley = self.painter.layout_job(job);
        let x = match align {
            Align::Min => area.left(),
            Align::Center => area.center().x,
            Align::Max => area.right(),
        };
        let y = area.center().y - galley.size().y / 2.0;
        self.painter.galley(pos2(x, y), galley, color);
    }

    fn problem(&self, at: Pos2) {
        self.painter.circle_filled(self.at(at), 5.0 * self.scale, RED);
    }
}

pub fn show(ui: &mut Ui, store: &mut Store, lights: &Lights) {
    let (area, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
    let scale = (area.width() / BODY.x).min(area.height() / BODY.y).min(1.25);
    // Tiling desktops ignore the window's minimum size, and text cannot shrink to nothing.
    if scale < 0.1 {
        return;
    }
    let visuals = ui.visuals();
    let canvas = Canvas {
        painter: ui.painter().clone(),
        origin: area.center() - BODY * scale / 2.0,
        scale,
        face: visuals.panel_fill,
        ink: visuals.text_color(),
    };
    canvas.painter.rect(
        canvas.rect(Rect::from_min_size(Pos2::ZERO, BODY)),
        36.0 * scale,
        canvas.face.lerp_to_gamma(canvas.ink, 0.12),
        Stroke::new(1.0, canvas.ink.gamma_multiply(0.35)),
        StrokeKind::Inside,
    );
    dials(ui, store, lights, &canvas);
    screen(store, &canvas);
    for i in 0..8 {
        let (left, row) = (i % 2 == 0, (i / 2) as f32);
        let x = if left { 22.0 } else { BODY.x - 88.0 };
        let rect = Rect::from_min_size(pos2(x, 300.0 + row * 59.0), vec2(66.0, 50.0));
        button(ui, store, lights, &canvas, &format!("key{}", i + 1), &format!("{}", i + 1), rect);
    }
    for (control, sign, x) in [("previous", "<", SCREEN.left()), ("next", ">", 236.0)] {
        let rect = Rect::from_min_size(pos2(x, 552.0), vec2(126.0, 38.0));
        button(ui, store, lights, &canvas, control, sign, rect);
    }
}

/// Black, with the group's name and the labels next to their keys.
fn screen(store: &Store, canvas: &Canvas) {
    canvas.painter.rect_filled(
        canvas.rect(SCREEN),
        6.0 * canvas.scale,
        Color32::from_rgb(0x15, 0x18, 0x1c),
    );
    let name = Rect::from_min_size(SCREEN.min + vec2(8.0, 6.0), vec2(SCREEN.width() - 16.0, 24.0));
    let color = Color32::from_rgb(0x7f, 0xc8, 0xf0);
    canvas.text(store.group_name(), 16.0, color, name, Align::Center, 1);
    for i in 0..8 {
        let left = i % 2 == 0;
        let label = text(&store.v["slots"][format!("key{}", i + 1)]["label"]);
        let x = if left { SCREEN.left() + 8.0 } else { SCREEN.center().x + 4.0 };
        let min = pos2(x, 300.0 + (i / 2) as f32 * 59.0);
        let area = Rect::from_min_size(min, vec2(SCREEN.width() / 2.0 - 12.0, 50.0));
        let align = if left { Align::Min } else { Align::Max };
        canvas.text(label, 14.0, Color32::from_rgb(0xe8, 0xec, 0xef), area, align, 2);
    }
}

fn button(
    ui: &mut Ui,
    store: &mut Store,
    lights: &Lights,
    canvas: &Canvas,
    control: &str,
    sign: &str,
    rect: Rect,
) {
    let info = &store.v["slots"][control];
    let summary = text(&info["summary"]);
    let response = ui.interact(canvas.rect(rect), ui.scope_id().with(control), Sense::click());
    let (active, selected) = (lights.key(ui, control), store.v["control"] == control);
    let (fill, outline) = canvas.look(ui, &response, active, selected);
    let radius = 8.0 * canvas.scale;
    canvas.painter.rect(canvas.rect(rect), radius, fill, outline, StrokeKind::Inside);
    let ink = if active { Color32::WHITE } else { canvas.ink };
    canvas.text(sign, 14.0, ink, rect, Align::Center, 1);
    if info["problem"] != "" || info["labelProblem"] != "" {
        canvas.problem(rect.right_top() + vec2(-9.0, 9.0));
    }
    describe(&response, control, summary);
    if response.clicked() {
        store.send(json!({ "cmd": "select", "control": control }));
    }
    if !summary.is_empty() {
        response.on_hover_text(summary);
    }
}

fn describe(response: &Response, control: &str, does: &str) {
    let name = format!("{}, {does}", control_name(control));
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &name));
}

fn dials(ui: &mut Ui, store: &mut Store, lights: &Lights, canvas: &Canvas) {
    let center = canvas.at(DIALS);
    let outer = (OUTER_RADIUS * canvas.scale, "outer", &lights.outer);
    let inner = (INNER_RADIUS * canvas.scale, "inner", &lights.inner);
    let mut turning = None;
    for (radius, control, dial) in [outer, inner] {
        let area = Rect::from_center_size(center, Vec2::splat(2.0 * radius));
        let mut response = ui.interact(area, ui.scope_id().with(control), Sense::click());
        // Clicks beside a circle arrive here, too: they are for the ring around it, if any.
        let hit = |pos: Pos2| match pos.distance(center) {
            d if d <= inner.0 => Some("inner"),
            d if d <= outer.0 => Some("outer"),
            _ => None,
        };
        let slot = |direction: &str| &store.v["slots"][format!("{control}_{direction}")];
        let (cw, ccw) = (slot("cw"), slot("ccw"));
        let tip = format!(
            "Clockwise: {}\nCounter-clockwise: {}",
            text(&cw["summary"]),
            text(&ccw["summary"])
        );
        describe(&response, control, &tip);
        if response.clicked() {
            // No position means the keyboard was used.
            let target = response.interact_pointer_pos().map_or(Some(control), hit);
            if let Some(target) = target {
                store.send(json!({ "cmd": "select", "control": target }));
            }
        }
        if response.hover_pos().is_some_and(|pos| hit(pos) == Some(control)) {
            response = response.on_hover_text_at_pointer(tip);
        }

        let direction = dial.direction(ui);
        turning = turning.or(direction);
        let selected = store.v["control"] == control;
        let (fill, outline) = canvas.look(ui, &response, direction.is_some(), selected);
        canvas.painter.circle(center, radius - outline.width / 2.0, fill, outline);
        let steps = ui.ctx().animate_value_with_time(
            response.id.with("steps"),
            dial.steps as f32,
            0.1,
        );
        notches(canvas, control, radius, steps * TAU / 24.0);
        if cw["problem"] != "" || ccw["problem"] != "" {
            canvas.problem(DIALS - vec2(0.0, radius / canvas.scale - 13.0));
        }
    }
    if let Some(clockwise) = turning {
        arrow(canvas, center, clockwise);
    }
}

/// Marks that make turning visible.
fn notches(canvas: &Canvas, control: &str, radius: f32, angle: f32) {
    let (count, length, width, ink) = match control {
        "outer" => (24, 10.0, 2.0, 0.3),
        _ => (1, 18.0, 6.0, 0.45),
    };
    let from = radius - if control == "outer" { 6.0 } else { 12.0 } * canvas.scale;
    let to = from - length * canvas.scale;
    let stroke = Stroke::new(width * canvas.scale, canvas.ink.gamma_multiply(ink));
    for i in 0..count {
        let out = -Vec2::angled(angle + TAU / 4.0 + i as f32 * TAU / count as f32);
        let center = canvas.at(DIALS);
        canvas.painter.line_segment([center + out * from, center + out * to], stroke);
    }
}

/// A circular arrow in the middle of the dials.
fn arrow(canvas: &Canvas, center: Pos2, clockwise: bool) {
    let radius = 14.0 * canvas.scale;
    let turn = if clockwise { 1.0 } else { -1.0 };
    let on_circle = |t: f32| Vec2::angled(-TAU / 4.0 + turn * t * TAU);
    let points = (0..=24).map(|i| center + on_circle(0.1 + 0.8 * i as f32 / 24.0) * radius);
    let stroke = Stroke::new(3.0 * canvas.scale, canvas.ink);
    canvas.painter.add(Shape::line(points.collect(), stroke));

    let end = on_circle(0.9);
    let ahead = end.rot90() * turn;
    let size = 7.0 * canvas.scale;
    let tip = center + end * radius;
    let head = vec![tip + ahead * size, tip + end * size * 0.8, tip - end * size * 0.8];
    canvas.painter.add(Shape::convex_polygon(head, canvas.ink, Stroke::NONE));
}
