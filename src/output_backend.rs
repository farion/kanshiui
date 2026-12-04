use anyhow::{Context, Result, bail};
use std::time::{Duration, Instant};

use crate::compositor::{Compositor, detect_compositor};
use crate::model::{Profile, RuntimeOutput, ScreenConfig};

/// Check the compositor rather than assuming a successful daemon start means
/// the requested layout was accepted. Use generated values for mirror layouts.
pub fn verify_applied_profile(profile: &Profile) -> Result<()> {
    let generated = crate::kanshi_config::generate_profile(profile);
    let expected = crate::kanshi_config::parse_profiles(&generated)?
        .into_iter()
        .next()
        .context("unable to read generated profile for verification")?;
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let outputs = rescan_outputs()?;
        let mismatched = mismatched_outputs(&expected, &outputs);
        if mismatched.is_empty() {
            return Ok(());
        }
        if Instant::now() >= deadline {
            bail!(
                "Compositor settings differ: {}",
                mismatch_details(&expected, &outputs).join("; ")
            );
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn mismatch_details(profile: &Profile, outputs: &[RuntimeOutput]) -> Vec<String> {
    let mismatched = mismatched_outputs(profile, outputs);
    profile
        .screens
        .iter()
        .filter(|s| mismatched.contains(&s.connector_name))
        .map(|screen| {
            let expected = format!(
                "enabled={} mode={} position={},{} scale={} rotation={}",
                screen.enabled,
                screen.selected_mode.as_kanshi_mode(),
                screen.pos_x,
                screen.pos_y,
                screen.scale,
                screen.rotation,
            );
            let actual = match outputs
                .iter()
                .find(|o| o.connector_name == screen.connector_name)
            {
                None => "output missing".to_string(),
                Some(output) => format!(
                    "enabled={} mode={} position={},{} scale={} rotation={}",
                    output.active,
                    output
                        .current_mode
                        .as_ref()
                        .map(|m| m.as_kanshi_mode())
                        .unwrap_or_else(|| "unknown".to_string()),
                    output.layout_x,
                    output.layout_y,
                    output.current_scale,
                    output.current_rotation,
                ),
            };
            format!(
                "{}: requested [{expected}], actual [{actual}]",
                screen.connector_name
            )
        })
        .collect()
}

fn mismatched_outputs(profile: &Profile, outputs: &[RuntimeOutput]) -> Vec<String> {
    profile
        .screens
        .iter()
        .filter_map(|screen| {
            let output = outputs
                .iter()
                .find(|o| o.connector_name == screen.connector_name);
            let matches = match output {
                None => !screen.enabled,
                Some(output) if !screen.enabled => !output.active,
                Some(output) => {
                    output.active
                        && (output.current_scale - screen.scale).abs() < 0.01
                        && output.current_rotation == screen.rotation
                        && output.layout_x == screen.pos_x
                        && output.layout_y == screen.pos_y
                        && output.current_mode.as_ref().is_some_and(|mode| {
                            mode.width == screen.selected_mode.width
                                && mode.height == screen.selected_mode.height
                                && (mode.refresh_hz - screen.selected_mode.refresh_hz).abs() < 0.1
                        })
                }
            };
            (!matches).then(|| screen.connector_name.clone())
        })
        .collect()
}

pub fn rescan_outputs() -> Result<Vec<RuntimeOutput>> {
    match detect_compositor() {
        Compositor::Hyprland => crate::hyprland::rescan_outputs(),
        Compositor::Sway | Compositor::Unknown => crate::sway::rescan_outputs(),
    }
}

pub fn default_screen_from_runtime(output: &RuntimeOutput, index: usize) -> Option<ScreenConfig> {
    match detect_compositor() {
        Compositor::Hyprland => crate::hyprland::default_screen_from_runtime(output, index),
        Compositor::Sway | Compositor::Unknown => {
            crate::sway::default_screen_from_runtime(output, index)
        }
    }
}

pub fn compositor_label() -> &'static str {
    match detect_compositor() {
        Compositor::Hyprland => "hyprland",
        Compositor::Sway => "sway",
        Compositor::Unknown => "unknown compositor",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::OutputMode;

    fn setup() -> (Profile, RuntimeOutput) {
        let mode = OutputMode {
            width: 1920,
            height: 1080,
            refresh_hz: 60.0,
        };
        let screen = ScreenConfig {
            id: "DP-1".into(),
            connector_name: "DP-1".into(),
            enabled: true,
            selected_mode: mode.clone(),
            available_modes: vec![mode.clone()],
            scale: 1.0,
            pos_x: 0,
            pos_y: 0,
            mirror: false,
            mirror_target: None,
            rotation: 0,
        };
        let runtime = RuntimeOutput {
            connector_name: "DP-1".into(),
            make: None,
            model: None,
            serial: None,
            active: true,
            current_scale: 1.0,
            current_mode: Some(mode),
            current_rotation: 0,
            available_modes: vec![],
            layout_x: 0,
            layout_y: 0,
            layout_width: 1920,
            layout_height: 1080,
        };
        (
            Profile {
                name: "Test".into(),
                screens: vec![screen],
                raw_range: None,
            },
            runtime,
        )
    }

    #[test]
    fn detects_unapplied_settings() {
        let (profile, runtime) = setup();
        assert!(mismatched_outputs(&profile, std::slice::from_ref(&runtime)).is_empty());
        for field in 0..6 {
            let mut changed = runtime.clone();
            match field {
                0 => changed.current_scale = 2.0,
                1 => changed.layout_x = 1920,
                2 => changed.current_rotation = 180,
                3 => changed.active = false,
                4 => changed.current_mode.as_mut().unwrap().width = 1280,
                _ => changed.current_mode.as_mut().unwrap().refresh_hz = 75.0,
            }
            assert_eq!(mismatched_outputs(&profile, &[changed]), vec!["DP-1"]);
        }
        assert_eq!(mismatched_outputs(&profile, &[]), vec!["DP-1"]);
    }

    #[test]
    fn accepts_missing_disabled_outputs_but_not_active_ones() {
        let (mut profile, runtime) = setup();
        profile.screens[0].enabled = false;
        assert!(mismatched_outputs(&profile, &[]).is_empty());
        assert_eq!(mismatched_outputs(&profile, &[runtime]), vec!["DP-1"]);
    }

    #[test]
    fn verification_diagnostics_show_requested_and_actual_values() {
        let (profile, mut runtime) = setup();
        runtime.current_scale = 2.0;
        runtime.layout_x = 1920;
        let details = mismatch_details(&profile, &[runtime]);
        assert_eq!(details.len(), 1);
        assert!(details[0].contains("DP-1: requested ["));
        assert!(details[0].contains("position=0,0 scale=1"));
        assert!(details[0].contains("actual ["));
        assert!(details[0].contains("position=1920,0 scale=2"));
        assert!(mismatch_details(&profile, &[])[0].contains("output missing"));
    }

    #[test]
    fn accepts_compositor_scale_and_refresh_rounding() {
        let (mut profile, mut runtime) = setup();
        profile.screens[0].scale = 2.222;
        runtime.current_scale = 2.2249999046325684;
        runtime.current_mode.as_mut().unwrap().refresh_hz = 59.951;
        assert!(mismatched_outputs(&profile, &[runtime]).is_empty());
    }
}
