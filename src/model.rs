use std::time::Instant;

#[derive(Clone, Debug, PartialEq)]
pub struct OutputMode {
    pub width: u32,
    pub height: u32,
    pub refresh_hz: f64,
}

impl OutputMode {
    pub fn as_kanshi_mode(&self) -> String {
        format!(
            "{}x{}@{}Hz",
            self.width,
            self.height,
            trim_float(self.refresh_hz)
        )
    }
}

#[derive(Clone, Debug)]
pub struct RuntimeOutput {
    pub connector_name: String,
    pub make: Option<String>,
    pub model: Option<String>,
    pub serial: Option<String>,
    pub active: bool,
    pub current_scale: f64,
    pub current_mode: Option<OutputMode>,
    pub current_rotation: i32,
    pub available_modes: Vec<OutputMode>,
    pub layout_x: i32,
    pub layout_y: i32,
    pub layout_width: i32,
    pub layout_height: i32,
}

impl RuntimeOutput {
    pub fn display_id(&self) -> String {
        canonical_display_id(
            self.make.as_deref(),
            self.model.as_deref(),
            self.serial.as_deref(),
            &self.connector_name,
        )
    }

    pub fn screen_identifier(&self) -> String {
        screen_identifier(&self.display_id(), &self.connector_name)
    }

    pub fn screen_identifier_label(&self) -> String {
        screen_identifier_label(&self.display_id(), &self.connector_name)
    }
}

#[derive(Clone, Debug)]
pub struct ScreenConfig {
    pub id: String,
    pub connector_name: String,
    pub enabled: bool,
    pub selected_mode: OutputMode,
    pub available_modes: Vec<OutputMode>,
    pub scale: f64,
    pub pos_x: i32,
    pub pos_y: i32,
    // Mirroring: when true this screen mirrors another target specified by
    // `mirror_target` (the target's composite screen identifier: id||connector).
    // On the canvas it appears as a miniature on its source. On save it is
    // placed on a separate output running wl-mirror with fit scaling.
    pub mirror: bool,
    pub mirror_target: Option<String>,
    // Rotation in degrees: 0, 90, 180, 270
    pub rotation: i32,
}

impl ScreenConfig {
    pub fn screen_identifier(&self) -> String {
        screen_identifier(&self.id, &self.connector_name)
    }

    pub fn screen_identifier_label(&self) -> String {
        screen_identifier_label(&self.id, &self.connector_name)
    }
}

#[derive(Clone, Debug)]
pub struct Profile {
    pub name: String,
    pub screens: Vec<ScreenConfig>,
    pub raw_range: Option<(usize, usize)>,
}

#[derive(Clone, Debug, Default)]
pub struct AppSettings {
    pub snap_threshold_px: i32,
}

#[derive(Clone, Debug, Default)]
pub struct AppState {
    pub connected_outputs: Vec<RuntimeOutput>,
    pub profiles: Vec<Profile>,
    pub current_profile: Option<Profile>,
    pub current_profile_name: String,
    pub current_profile_read_only: bool,
    pub status: String,
    pub error_dialog: Option<String>,
    pub settings: AppSettings,
    pub identify_enabled: bool,
    pub identify_last_reposition: Option<Instant>,
    pub identify_overlay_pids: Vec<u32>,
    // When a profile is applied we enter a confirmation period where the user
    // can confirm the new configuration. If the timer elapses or the user
    // rejects, the previous configuration (raw config file contents) is
    // restored.
    pub pending_confirmation: bool,
    pub confirmation_warning: Option<String>,
    pub confirm_deadline: Option<Instant>,
    pub previous_config_contents: Option<String>,
    // If true, show the one-time first-run informational dialog when the
    // dedicated kanshiui config file was empty on first load.
    pub show_first_run_dialog: bool,
    // Drag anchor state used during interactive dragging so the rectangle
    // remains under the cursor after snapping adjustments.
    pub drag_anchor_screen: Option<usize>,
    pub drag_start_position: Option<(i32, i32)>,
    // A mirrored output dragged out of its miniature on the source monitor.
    pub drag_mirror_screen: Option<usize>,
    pub drag_anchor_offset: Option<(f32, f32)>,
    // Whether snapping was active during the current drag session
    pub drag_snap_active: bool,
    // When a drag is in progress we capture the canvas origin (physical px)
    // used to render the scrollable content so updates to screen positions
    // during the drag do not cause the canvas to reflow/scroll. Cleared when
    // the drag ends.
    pub drag_canvas_origin: Option<(i32, i32)>,
    // Runtime-only sidebar width persistence
    pub sidebar_width: f32,
}

impl AppState {
    pub fn init_defaults(&mut self) {
        if self.settings.snap_threshold_px <= 0 {
            self.settings.snap_threshold_px = 100;
        }
        if self.sidebar_width <= 0.0 {
            self.sidebar_width = 400.0;
        }
    }
}

pub fn canonical_display_id(
    make: Option<&str>,
    model: Option<&str>,
    serial: Option<&str>,
    connector_name: &str,
) -> String {
    let mut parts: Vec<&str> = Vec::new();
    if let Some(v) = make {
        let t = v.trim();
        if !t.is_empty() {
            parts.push(t);
        }
    }
    if let Some(v) = model {
        let t = v.trim();
        if !t.is_empty() {
            parts.push(t);
        }
    }
    if let Some(v) = serial {
        let t = v.trim();
        if !t.is_empty() {
            parts.push(t);
        }
    }
    if parts.is_empty() {
        connector_name.to_string()
    } else {
        parts.join(" ")
    }
}

pub fn screen_identifier(id: &str, connector_name: &str) -> String {
    format!("{}||{}", id.trim(), connector_name.trim())
}

pub fn screen_identifier_label(id: &str, connector_name: &str) -> String {
    let id = id.trim();
    let connector_name = connector_name.trim();
    if connector_name.is_empty() || connector_name == id {
        id.to_string()
    } else {
        format!("{} ({})", id, connector_name)
    }
}

pub fn best_mode(modes: &[OutputMode]) -> Option<OutputMode> {
    modes.iter().cloned().max_by(|a, b| {
        let a_area = a.width as u64 * a.height as u64;
        let b_area = b.width as u64 * b.height as u64;
        a_area.cmp(&b_area).then_with(|| {
            a.refresh_hz
                .partial_cmp(&b.refresh_hz)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
    })
}

pub fn mode_for_current_layout(output: &RuntimeOutput) -> Option<OutputMode> {
    if !output.active {
        return best_mode(&output.available_modes);
    }

    let width = output.layout_width.unsigned_abs() as f64;
    let height = output.layout_height.unsigned_abs() as f64;
    let scale = output.current_scale.max(0.1);

    // Compositors do not consistently report layout dimensions in physical or
    // logical pixels. Accept either representation when finding the current mode.
    output.available_modes.iter().cloned().min_by(|a, b| {
        let error = |mode: &OutputMode| {
            let direct = (mode.width as f64 - width).abs() + (mode.height as f64 - height).abs();
            let scaled = (mode.width as f64 - width * scale).abs()
                + (mode.height as f64 - height * scale).abs();
            direct.min(scaled)
        };
        error(a)
            .partial_cmp(&error(b))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| {
                b.refresh_hz
                    .partial_cmp(&a.refresh_hz)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
    })
}

pub fn trim_float(v: f64) -> String {
    let s = format!("{v:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_mode_matching_scaled_layout() {
        let output = RuntimeOutput {
            connector_name: "eDP-1".to_string(),
            make: None,
            model: None,
            serial: None,
            active: true,
            current_scale: 2.0,
            current_mode: None,
            current_rotation: 0,
            available_modes: vec![
                OutputMode {
                    width: 1920,
                    height: 1080,
                    refresh_hz: 60.0,
                },
                OutputMode {
                    width: 2560,
                    height: 1600,
                    refresh_hz: 60.0,
                },
            ],
            layout_x: 0,
            layout_y: 0,
            layout_width: 1280,
            layout_height: 800,
        };

        assert_eq!(
            mode_for_current_layout(&output),
            Some(OutputMode {
                width: 2560,
                height: 1600,
                refresh_hz: 60.0
            })
        );
    }
}
