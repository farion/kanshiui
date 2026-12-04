use crate::model::{OutputMode, trim_float};
use egui::{Color32, FontId, Pos2, Rect, Stroke, TextStyle};

pub const BACKGROUND: Color32 = Color32::from_rgb(30, 30, 30);
pub const CARD: Color32 = Color32::from_rgb(44, 44, 44);
pub const FIELD: Color32 = Color32::from_rgb(31, 31, 31);
pub const BLUE: Color32 = Color32::from_rgb(36, 112, 170);
pub const MUTED: Color32 = Color32::from_rgb(148, 148, 148);

pub fn display_lines(
    connector: &str,
    name: &str,
    mode: Option<&OutputMode>,
    scale: f64,
    rotation: i32,
) -> [String; 4] {
    let resolution = mode.map_or_else(
        || "Unknown resolution".into(),
        |mode| {
            let (width, height) = if rotation % 180 == 0 {
                (mode.width, mode.height)
            } else {
                (mode.height, mode.width)
            };
            format!(
                "{}x{} @{}Hz",
                (width as f64 / scale) as u32,
                (height as f64 / scale) as u32,
                trim_float(mode.refresh_hz)
            )
        },
    );
    [
        connector.into(),
        name.into(),
        resolution,
        format!("Scale {scale:.1}"),
    ]
}

/// Shared typography for canvas monitors and desktop identification overlays.
pub fn paint_display_text(painter: &egui::Painter, rect: Rect, lines: &[String; 4]) {
    let rect = rect.shrink(8.0);
    if !rect.is_positive() {
        return;
    }
    let painter = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
    let mut sizes = [20.0, 14.0, 14.0, 14.0];
    for (line, size) in lines.iter().zip(sizes.iter_mut()) {
        let galley =
            painter.layout_no_wrap(line.clone(), FontId::proportional(*size), Color32::WHITE);
        if galley.size().x > rect.width() {
            *size *= rect.width() / galley.size().x;
        }
    }
    let height: f32 = sizes.iter().map(|size| size * 1.3).sum();
    let factor = (rect.height() / height).min(1.0);
    let mut y = rect.center().y - height * factor / 2.0;
    for (line, size) in lines.iter().zip(sizes) {
        let galley = painter.layout_no_wrap(
            line.clone(),
            FontId::proportional(size * factor),
            Color32::WHITE,
        );
        painter.galley(
            Pos2::new(rect.center().x - galley.size().x / 2.0, y),
            galley,
            Color32::WHITE,
        );
        y += size * 1.3 * factor;
    }
}

pub fn apply(ctx: &egui::Context) {
    let mut style = egui::Style::default();
    for (kind, size) in [
        (TextStyle::Body, 14.0),
        (TextStyle::Button, 14.0),
        (TextStyle::Small, 11.0),
        (TextStyle::Heading, 18.0),
    ] {
        style.text_styles.insert(kind, FontId::proportional(size));
    }
    style.spacing.item_spacing = egui::vec2(10.0, 10.0);
    style.spacing.button_padding = egui::vec2(10.0, 6.0);
    style.spacing.interact_size.y = 34.0;
    style.visuals = egui::Visuals::dark();
    style.visuals.panel_fill = BACKGROUND;
    style.visuals.window_fill = CARD;
    style.visuals.extreme_bg_color = FIELD;
    style.visuals.faint_bg_color = CARD;
    style.visuals.override_text_color = Some(Color32::from_gray(238));
    style.visuals.selection.bg_fill = BLUE;
    style.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, Color32::from_gray(65));
    for widget in [
        &mut style.visuals.widgets.inactive,
        &mut style.visuals.widgets.hovered,
        &mut style.visuals.widgets.active,
        &mut style.visuals.widgets.open,
    ] {
        widget.corner_radius = 6.into();
        widget.bg_stroke = Stroke::NONE;
        widget.fg_stroke = Stroke::new(1.0_f32, Color32::from_gray(238));
    }
    style.visuals.widgets.inactive.bg_fill = FIELD;
    style.visuals.widgets.inactive.weak_bg_fill = FIELD;
    style.visuals.widgets.hovered.bg_fill = Color32::from_gray(58);
    style.visuals.widgets.hovered.weak_bg_fill = Color32::from_gray(58);
    style.visuals.widgets.active.bg_fill = BLUE;
    ctx.set_style(style);
}
