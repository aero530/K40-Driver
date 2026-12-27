//! Questions that have to be answered before anything else.

use eframe::egui::{Align, Button, Context, Frame, Id, Key, Layout, Modal, RichText};

/// Ask, with one button per answer: its text and whether it is enabled. The last one is what
/// Escape means. Returns the answer's index.
pub fn ask(ctx: &Context, title: &str, message: &str, answers: &[(&str, bool)]) -> Option<usize> {
    let frame = Frame::popup(&ctx.global_style()).inner_margin(16);
    let modal = Modal::new(Id::unique(title)).frame(frame).show(ctx, |ui| {
        ui.set_width(420.0);
        ui.label(RichText::new(title).heading().strong());
        ui.add_space(8.0);
        ui.label(message);
        ui.add_space(12.0);
        let mut answer = None;
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            for (i, (text, enabled)) in answers.iter().enumerate().rev() {
                if ui.add_enabled(*enabled, Button::new(*text)).clicked() {
                    answer = Some(i);
                }
            }
        });
        answer
    });
    // Clicking beside the question is not an answer.
    let escape = ctx.input(|i| i.key_pressed(Key::Escape));
    modal.inner.or_else(|| escape.then(|| answers.len() - 1))
}
