use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

use eframe::egui;

use crate::kanshi_config::{kanshi_config_path, load_profiles, screen_multiset, upsert_profile};
use crate::kanshi_restart::restart_kanshi;
use crate::model::{AppState, Profile};
use crate::notify::notify_profile;
use crate::output_backend::{compositor_label, default_screen_from_runtime, rescan_outputs};
use crate::overlay::{kill_identify_overlays, spawn_identify_overlays};
use crate::ui::render_main_ui;

pub struct KanshiApp {
    pub state: AppState,
    pub config_path: PathBuf,
}

impl KanshiApp {
    pub fn new() -> Self {
        let mut state = AppState::default();
        state.init_defaults();

        let config_path =
            kanshi_config_path().unwrap_or_else(|_| PathBuf::from("~/.config/kanshi/default"));
        let mut app = Self { state, config_path };
        app.refresh_all();
        // Prepare the managed service, but do not change displays on startup.
        match crate::kanshi_restart::ensure_kanshi_user_service() {
            Ok(()) => {
                // no-op
            }
            Err(err) => {
                app.report_error(format!("Failed to ensure kanshi user service: {err:#}"));
            }
        }
        app
    }

    pub fn report_error(&mut self, message: impl Into<String>) {
        let message = message.into();
        eprintln!("kanshi: {message}");
        self.state.status = message.clone();
        self.state.error_dialog = Some(message);
    }

    pub fn refresh_all(&mut self) {
        match rescan_outputs() {
            Ok(outputs) => {
                // Save discovered outputs and log a concise summary for diagnostics
                let count = outputs.len();
                let ids: Vec<String> = outputs.iter().map(|o| o.screen_identifier()).collect();
                eprintln!("kanshi: scanned {} outputs: {}", count, ids.join(", "));
                self.state.connected_outputs = outputs;
            }
            Err(err) => {
                self.report_error(format!(
                    "Failed to scan {} outputs: {err:#}",
                    compositor_label()
                ));
                return;
            }
        }

        match load_profiles(&self.config_path) {
            Ok((raw, profiles)) => {
                self.state.profiles = profiles;
                // If the dedicated config file is empty (first run) we should
                // show an informational dialog once.
                if raw.trim().is_empty() {
                    self.state.show_first_run_dialog = true;
                }
            }
            Err(err) => {
                self.report_error(format!("Failed to load kanshi config: {err:#}"));
                self.state.profiles.clear();
            }
        }

        self.state.current_profile = self.find_matching_profile();
        if let Some(profile) = &self.state.current_profile {
            self.state.current_profile_name = profile.name.clone();
            self.state.current_profile_read_only = false;
        } else {
            // No matching profile found: generate a new profile for the current
            // connected outputs and give it a unique name derived from the
            // connector names (in-memory only until the user saves).
            let mut generated = self.default_profile(String::new());
            // Build a base name from connector names in stable order.
            let mut connectors: Vec<String> = self
                .state
                .connected_outputs
                .iter()
                .map(|o| o.screen_identifier())
                .collect();
            connectors.sort();
            let base = connectors.join("+");
            let mut candidate = if base.is_empty() {
                "Profile".to_string()
            } else {
                format!("Auto - {}", base)
            };

            // Ensure uniqueness among existing profile names in state.profiles.
            let mut idx = 1;
            let exists = |name: &str| self.state.profiles.iter().any(|p| p.name == name);
            while exists(&candidate) {
                idx += 1;
                candidate = format!("{} ({})", candidate, idx);
            }

            generated.name = candidate.clone();
            // Add to in-memory profiles list if not already present so the UI
            // shows it in the picker. Do not write to disk until the user
            // explicitly presses Save.
            if !exists(&generated.name) {
                self.state.profiles.push(generated.clone());
            }
            self.state.current_profile = Some(generated);
            self.state.current_profile_name = candidate;
            self.state.current_profile_read_only = false;
        }
        self.state.status = "Loaded current outputs and profiles".to_string();
    }

    pub fn save_current_profile(&mut self) {
        if self.state.current_profile_read_only {
            self.report_error("Profile is read-only because it does not match current hardware");
            return;
        }

        let mut profile = if let Some(profile) = self.state.current_profile.clone() {
            profile
        } else {
            self.report_error("No profile in editor");
            return;
        };

        if self.state.current_profile_name.trim().is_empty() {
            self.report_error("Please provide a profile name");
            return;
        }

        profile.name = self.state.current_profile_name.trim().to_string();
        if let Err(err) = crate::mirror::preflight(&profile) {
            eprintln!("kanshi: cannot apply profile: {err:#}");
            self.report_error(format!("Cannot apply profile: {err:#}"));
            return;
        }

        // NOTE: alignment to 0,0 is now a user action (button) and is not
        // applied automatically on save.

        // Read previous contents before we overwrite the file so we can restore
        // them if the user rejects the changes.
        let prev = match std::fs::read_to_string(&self.config_path) {
            Ok(contents) if !contents.trim().is_empty() => contents,
            Ok(_) => crate::kanshi_config::generate_profile(
                &self.default_profile("Previous layout".to_string()),
            ),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                crate::kanshi_config::generate_profile(
                    &self.default_profile("Previous layout".to_string()),
                )
            }
            Err(err) => {
                self.report_error(format!("Cannot back up current configuration: {err:#}"));
                return;
            }
        };

        match upsert_profile(&self.config_path, &profile) {
            Ok(()) => {
                self.state.previous_config_contents = Some(prev);

                // Start confirmation window unconditionally after save.
                self.state.pending_confirmation = true;
                self.state.confirmation_warning = None;

                // Try to restart kanshi to apply the new config; report any
                // error but keep the confirmation dialog active so the user can
                // revert if needed.
                match restart_kanshi().and_then(|()| crate::mirror::verify_running(&profile)) {
                    Ok(()) => {
                        match crate::output_backend::verify_applied_profile(&profile) {
                            Ok(()) => {
                                notify_profile(&profile.name);
                                self.state.status =
                                    format!("Applied profile '{}' (confirming...)", profile.name);
                            }
                            Err(err) => {
                                // IPC can differ from requested settings (rounding,
                                // driver mode selection, mirror layouts). Do not
                                // undo a working layout before the user can see
                                // and confirm it. Only a failed daemon restart is
                                // an immediate rollback; verification is advisory.
                                eprintln!("kanshi: verification warning: {err:#}");
                                self.state.confirmation_warning = Some(format!("{err:#}"));
                                self.state.status = format!(
                                    "Profile '{}' started, but verification differs: {err:#}. Confirm if the layout is correct; otherwise it will revert.",
                                    profile.name
                                );
                            }
                        }
                    }
                    Err(err) => {
                        eprintln!(
                            "kanshi: profile activation failed, restoring previous configuration: {err:#}"
                        );
                        self.state.pending_confirmation = false;
                        self.state.confirm_deadline = None;
                        let previous = self.state.previous_config_contents.take().unwrap();
                        let restore =
                            crate::kanshi_config::replace_config(&self.config_path, &previous)
                                .and_then(|()| restart_kanshi());
                        let message = match restore {
                            Ok(()) => format!(
                                "Could not apply profile '{}': {err:#}. Previous configuration restored.",
                                profile.name
                            ),
                            Err(restore_err) => format!(
                                "Could not apply profile '{}': {err:#}. Restore also failed: {restore_err:#}",
                                profile.name
                            ),
                        };
                        self.report_error(message);
                        return;
                    }
                }
                // Give the user the full confirmation period after applying
                // and verifying, not while waiting for the daemon.
                self.state.confirm_deadline =
                    Some(Instant::now() + std::time::Duration::from_secs(10));

                // Update in-memory profiles to reflect the saved profile so
                // UI-only metadata (like mirroring) is preserved until the
                // user or external event forces a full reload. Avoid a full
                // refresh here because parsing the file currently does not
                // retain UI-only fields and would wipe them.
                if let Some(pos) = self
                    .state
                    .profiles
                    .iter()
                    .position(|p| p.name == profile.name)
                {
                    self.state.profiles[pos] = profile.clone();
                } else {
                    self.state.profiles.push(profile.clone());
                }
                self.state.current_profile = Some(profile);
            }
            Err(err) => {
                self.report_error(format!("Save failed: {err:#}"));
            }
        }
    }

    pub fn apply_current_profile(&mut self) {
        if self.state.current_profile_read_only {
            self.report_error("Profile is read-only because it does not match current hardware");
            return;
        }

        self.save_current_profile();
    }

    pub fn revert_pending_configuration(&mut self, timed_out: bool) {
        self.state.pending_confirmation = false;
        self.state.confirmation_warning = None;
        self.state.confirm_deadline = None;
        let Some(previous) = self.state.previous_config_contents.take() else {
            return;
        };
        match crate::kanshi_config::replace_config(&self.config_path, &previous)
            .and_then(|()| restart_kanshi())
        {
            Ok(()) => {
                self.refresh_all();
                self.state.status = if timed_out {
                    "Confirmation timeout — previous configuration restored"
                } else {
                    "Previous configuration restored"
                }
                .to_string();
            }
            Err(err) => {
                self.state.previous_config_contents = Some(previous);
                self.report_error(format!(
                    "Could not restore the previous configuration: {err:#}"
                ));
            }
        }
    }

    #[allow(dead_code)]
    pub fn load_profile_into_editor(&mut self, profile_name: &str) {
        if let Some(profile) = self
            .state
            .profiles
            .iter()
            .find(|p| p.name == profile_name)
            .cloned()
        {
            let read_only = !self.profile_matches_current_hardware(&profile);
            self.state.current_profile_name = profile.name.clone();
            self.state.current_profile = Some(profile);
            self.state.current_profile_read_only = read_only;
            self.state.status = if read_only {
                format!("Loaded profile '{profile_name}' as read-only (hardware mismatch)")
            } else {
                format!("Loaded profile '{profile_name}' in editor")
            };
        }
    }

    pub fn profile_matches_current_hardware(&self, profile: &Profile) -> bool {
        // Build composite multisets (display id + connector) for strict matching.
        let mut output_combined = HashMap::<String, usize>::new();
        for output in &self.state.connected_outputs {
            let key = output.screen_identifier();
            *output_combined.entry(key).or_insert(0) += 1;
        }

        // Build profile multiset with the same composite identifier.
        let profile_set = screen_multiset(&profile.screens);
        profile_set == output_combined
    }

    pub fn identify_screens(&mut self) {
        self.state.identify_enabled = !self.state.identify_enabled;
        if self.state.identify_enabled {
            self.state.identify_last_reposition = None;
            let pids = spawn_identify_overlays(&self.state.connected_outputs);
            self.state.identify_overlay_pids = pids.clone();
            if pids.is_empty() {
                self.report_error("Failed to spawn identify overlays");
            } else {
                self.state.status = format!(
                    "Screen identification overlays enabled ({} windows)",
                    pids.len()
                );
            }
        } else {
            kill_identify_overlays(&mut self.state.identify_overlay_pids);
            self.state.status = "Screen identification overlays disabled".to_string();
        }
    }

    fn default_profile(&self, name: String) -> Profile {
        let mut screens = Vec::new();
        for (idx, output) in self.state.connected_outputs.iter().enumerate() {
            if let Some(screen) = default_screen_from_runtime(output, idx) {
                screens.push(screen);
            }
        }
        Profile {
            name,
            screens,
            raw_range: None,
        }
    }

    // Shift all screen positions so the minimal x/y among enabled screens
    // becomes 0,0. This ensures saved profiles have their bounding rect
    // anchored at the origin.
    #[allow(dead_code)]
    fn align_profile_positions(profile: &mut Profile) {
        let mut min_x: Option<i32> = None;
        let mut min_y: Option<i32> = None;
        for s in &profile.screens {
            if !s.enabled {
                continue;
            }
            min_x = Some(min_x.map(|m| m.min(s.pos_x)).unwrap_or(s.pos_x));
            min_y = Some(min_y.map(|m| m.min(s.pos_y)).unwrap_or(s.pos_y));
        }
        let min_x = min_x.unwrap_or(0);
        let min_y = min_y.unwrap_or(0);
        for s in &mut profile.screens {
            s.pos_x -= min_x;
            s.pos_y -= min_y;
        }
    }

    // Public helper to align the currently loaded profile in-place. Returns
    // an error string when there is no profile loaded.
    #[allow(dead_code)]
    pub fn align_current_profile(&mut self) -> Result<(), &'static str> {
        if let Some(profile) = self.state.current_profile.as_mut() {
            Self::align_profile_positions(profile);
            Ok(())
        } else {
            Err("No profile loaded")
        }
    }

    fn find_matching_profile(&self) -> Option<Profile> {
        self.state
            .profiles
            .iter()
            .find(|profile| self.profile_matches_current_hardware(profile))
            .cloned()
    }
}

impl eframe::App for KanshiApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        render_main_ui(self, ctx);
    }
}

impl Drop for KanshiApp {
    fn drop(&mut self) {
        kill_identify_overlays(&mut self.state.identify_overlay_pids);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> KanshiApp {
        KanshiApp {
            state: AppState::default(),
            config_path: PathBuf::from("unused-test-config"),
        }
    }

    #[test]
    fn errors_open_a_persistent_dialog_with_full_details() {
        let mut app = app();
        let message = "Could not apply profile.\nMirror failed.\nPrevious configuration restored.";
        app.report_error(message);
        assert_eq!(app.state.error_dialog.as_deref(), Some(message));
        assert_eq!(app.state.status, message);
        // Routine status updates must not dismiss or overwrite the error.
        app.state.status = "Ready".into();
        assert_eq!(app.state.error_dialog.as_deref(), Some(message));
    }

    #[test]
    fn applying_without_a_profile_opens_error_dialog() {
        let mut app = app();
        app.apply_current_profile();
        assert_eq!(
            app.state.error_dialog.as_deref(),
            Some("No profile in editor")
        );
        assert!(!app.state.pending_confirmation);
    }
}
