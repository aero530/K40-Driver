//! Fonts, sizes, and the desktop's choice between light and dark.

use std::fs;

use eframe::egui::{
    epaint::text::{FontInsert, FontPriority, InsertFontFamily, VariationCoords},
    vec2, Context, FontData, FontFamily, FontTweak, Stroke, TextStyle, Theme,
};
use futures_util::StreamExt;
use zbus::{zvariant::OwnedValue, Connection, Proxy};

/// Where distributions keep a font with Chinese, Japanese and Korean characters.
const CJK_FONTS: &[&str] = &[
    "/usr/share/fonts/google-noto-sans-cjk-vf-fonts/NotoSansCJK-VF.ttc",
    "/usr/share/fonts/google-noto-sans-cjk-fonts/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
];
/// Simplified Chinese among the fonts in one of these files.
const CJK_INDEX: u32 = 2;

pub fn set_up(ctx: &Context) {
    ctx.all_styles_mut(|style| {
        for (text_style, font) in &mut style.text_styles {
            font.size = match text_style {
                TextStyle::Heading => 19.0,
                TextStyle::Small => 11.0,
                _ => 14.0,
            };
        }
        style.spacing.item_spacing = vec2(8.0, 6.0);
        style.spacing.button_padding = vec2(8.0, 4.0);
        style.spacing.interact_size.y = 26.0;
        style.interaction.selectable_labels = false;
        // Fields and boxes hardly stand out from the background without an outline.
        let outline = style.visuals.text_color().gamma_multiply(0.3);
        style.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, outline);
    });
    // egui's own fonts lack these characters. The device's software names groups in Chinese.
    if let Some(font) = CJK_FONTS.iter().find_map(|path| fs::read(path).ok()) {
        let mut data = FontData::from_owned(font);
        data.index = CJK_INDEX;
        // A variable font is at its thinnest unless told otherwise; others ignore this.
        data.tweak = FontTweak {
            coords: VariationCoords::new([(b"wght", 400.0)]),
            ..FontTweak::default()
        };
        let families = [FontFamily::Proportional, FontFamily::Monospace]
            .map(|family| InsertFontFamily { family, priority: FontPriority::Lowest });
        ctx.add_font(FontInsert::new("cjk", data, families.into()));
    }
}

const APPEARANCE: &str = "org.freedesktop.appearance";
const COLOR_SCHEME: &str = "color-scheme";
const PREFER_DARK: u32 = 1;

/// Follow the desktop's setting, which on Linux only the desktop portal knows. Without a portal
/// this ends and the window stays light.
pub async fn follow_desktop(ctx: Context) -> zbus::Result<()> {
    let connection = Connection::session().await?;
    let portal = Proxy::new(
        &connection,
        "org.freedesktop.portal.Desktop",
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.Settings",
    )
    .await?;
    let apply = |value: OwnedValue| {
        let dark = u32::try_from(value) == Ok(PREFER_DARK);
        ctx.set_theme(if dark { Theme::Dark } else { Theme::Light });
        ctx.request_repaint();
    };
    let mut changes = portal.receive_signal("SettingChanged").await?;
    apply(portal.call("ReadOne", &(APPEARANCE, COLOR_SCHEME)).await?);
    while let Some(signal) = changes.next().await {
        let body = signal.body();
        let (namespace, key, value): (String, String, OwnedValue) = body.deserialize()?;
        if namespace == APPEARANCE && key == COLOR_SCHEME {
            apply(value);
        }
    }
    Ok(())
}
