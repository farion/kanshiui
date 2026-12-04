use anyhow::{Context, Result};
use swayipc::{Connection, Mode as SwayMode};

use crate::model::{OutputMode, RuntimeOutput, ScreenConfig, mode_for_current_layout};

pub fn rescan_outputs() -> Result<Vec<RuntimeOutput>> {
    let mut conn = Connection::new().context("failed to connect to sway IPC")?;
    let outputs = conn
        .get_outputs()
        .context("failed to query outputs from sway")?;

    let mut result = Vec::new();
    for output in outputs {
        let modes = output
            .modes
            .iter()
            .map(sway_mode_to_mode)
            .collect::<Vec<_>>();

        result.push(RuntimeOutput {
            connector_name: output.name,
            make: non_empty(output.make),
            model: non_empty(output.model),
            serial: non_empty(output.serial),
            active: output.active,
            current_scale: output.scale.unwrap_or(1.0),
            current_mode: output.current_mode.as_ref().map(sway_mode_to_mode),
            current_rotation: match output.transform.as_deref() {
                Some("normal") | None => 0,
                Some("90") => 90,
                Some("180") => 180,
                Some("270") => 270,
                _ => -1,
            },
            available_modes: modes,
            layout_x: output.rect.x,
            layout_y: output.rect.y,
            layout_width: output.rect.width,
            layout_height: output.rect.height,
        });
    }
    Ok(result)
}

pub fn default_screen_from_runtime(output: &RuntimeOutput, _index: usize) -> Option<ScreenConfig> {
    let mode = mode_for_current_layout(output)?;
    Some(ScreenConfig {
        id: output.display_id(),
        connector_name: output.connector_name.clone(),
        enabled: output.active,
        selected_mode: mode.clone(),
        available_modes: output.available_modes.clone(),
        scale: output.current_scale,
        rotation: 0,
        pos_x: output.layout_x,
        pos_y: output.layout_y,
        mirror: false,
        mirror_target: None,
    })
}

fn sway_mode_to_mode(mode: &SwayMode) -> OutputMode {
    let hz = (mode.refresh as f64) / 1000.0;
    OutputMode {
        width: mode.width as u32,
        height: mode.height as u32,
        refresh_hz: hz,
    }
}

// helper removed

fn non_empty(value: String) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}
