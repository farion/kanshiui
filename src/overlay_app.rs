use eframe::egui;
use egui::{Color32, Stroke, StrokeKind};

pub struct OverlayPayload {
    pub connector: String,
    pub display_name: String,
    pub color: Color32,
    pub scale: String,
    pub mode: String,
    pub rotation: i32,
}

pub struct IdentifyOverlayApp {
    payload: OverlayPayload,
}

impl IdentifyOverlayApp {
    pub fn new(payload: OverlayPayload) -> Self {
        Self { payload }
    }
}

fn overlay_lines(payload: &OverlayPayload) -> [String; 4] {
    let mode = payload.mode.split_once('@').and_then(|(size, refresh)| {
        let (width, height) = size.split_once('x')?;
        Some(crate::model::OutputMode {
            width: width.parse().ok()?,
            height: height.parse().ok()?,
            refresh_hz: refresh.trim_end_matches("Hz").parse().ok()?,
        })
    });
    let scale = payload
        .scale
        .parse::<f64>()
        .ok()
        .filter(|scale| scale.is_finite() && *scale > 0.0)
        .unwrap_or(1.0);
    crate::theme::display_lines(
        &payload.connector,
        &payload.display_name,
        mode.as_ref(),
        scale,
        payload.rotation,
    )
}

impl eframe::App for IdentifyOverlayApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(Color32::TRANSPARENT))
            .show(ctx, |ui| {
                let rect = ui.max_rect().shrink(2.0);
                let bg = self.payload.color;
                ui.painter().rect_filled(rect, 5.0, bg);
                ui.painter().rect_stroke(
                    rect,
                    5.0,
                    Stroke::new(2.0_f32, bg.gamma_multiply(1.15)),
                    StrokeKind::Inside,
                );
                crate::theme::paint_display_text(ui.painter(), rect, &overlay_lines(&self.payload));
            });
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_matches_canvas_order_and_logical_resolution() {
        let mut payload = OverlayPayload {
            connector: "eDP-1".into(),
            display_name: "Samsung Display Corp. 0x4202 Unknown".into(),
            color: crate::theme::BLUE,
            scale: "2".into(),
            mode: "3840x2400@120Hz".into(),
            rotation: 0,
        };
        assert_eq!(
            overlay_lines(&payload),
            [
                "eDP-1",
                "Samsung Display Corp. 0x4202 Unknown",
                "1920x1200 @120Hz",
                "Scale 2.0"
            ]
        );
        payload.rotation = 90;
        assert_eq!(overlay_lines(&payload)[2], "1200x1920 @120Hz");
    }
}
