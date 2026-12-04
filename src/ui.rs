use std::time::Instant;

use eframe::egui;
use egui::{Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};

use crate::app::KanshiApp;
use crate::colors::color_for_id_among;
use crate::model::{OutputMode, ScreenConfig, trim_float};
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

const CANVAS_MARGIN: f32 = 24.0;
const PIXELS_PER_MODE_PIXEL: f32 = 0.19;

fn mirror_destinations(screens: &[ScreenConfig], source: &ScreenConfig) -> Vec<usize> {
    if !source.enabled || source.mirror {
        return Vec::new();
    }
    let key = source.screen_identifier();
    screens
        .iter()
        .enumerate()
        .filter_map(|(index, screen)| {
            (screen.enabled && screen.mirror && screen.mirror_target.as_deref() == Some(&key))
                .then_some(index)
        })
        .collect()
}

fn mirror_drop_target(
    screens: &[ScreenConfig],
    visible: &[usize],
    rects: &[Rect],
    dragging: usize,
    pointer: Pos2,
) -> Option<usize> {
    // A source already feeding other mirrors cannot itself become a mirror.
    if !mirror_destinations(screens, &screens[dragging]).is_empty() {
        return None;
    }
    mirror_geometry_target(screens, visible, rects, dragging, pointer)
}

fn mirror_geometry_target(
    screens: &[ScreenConfig],
    visible: &[usize],
    rects: &[Rect],
    dragging: usize,
    pointer: Pos2,
) -> Option<usize> {
    visible.iter().zip(rects).rev().find_map(|(&index, rect)| {
        let screen = &screens[index];
        let inset = Vec2::new(rect.width() * 0.2, rect.height() * 0.2);
        (index != dragging
            && screen.enabled
            && !screen.mirror
            && rect.shrink2(inset).contains(pointer))
        .then_some(index)
    })
}

fn set_mirror_target(screens: &mut [ScreenConfig], dragging: usize, target: usize) {
    let target_key = screens[target].screen_identifier();
    screens[dragging].mirror = true;
    screens[dragging].mirror_target = Some(target_key);
}

fn detach_mirror(
    screen: &mut ScreenConfig,
    pointer: Pos2,
    canvas: Rect,
    origin_x: i32,
    origin_y: i32,
    pixels_per_mode_pixel: f32,
) {
    let size =
        screen_rect_from_config(screen, canvas, origin_x, origin_y, pixels_per_mode_pixel).size();
    screen.pos_x = ((pointer.x - size.x / 2.0 - canvas.left() - CANVAS_MARGIN)
        / pixels_per_mode_pixel
        + origin_x as f32)
        .round() as i32;
    screen.pos_y = ((pointer.y - size.y / 2.0 - canvas.top() - CANVAS_MARGIN)
        / pixels_per_mode_pixel
        + origin_y as f32)
        .round() as i32;
    screen.mirror = false;
    screen.mirror_target = None;
}

struct MirrorBadgeLayout {
    text_rect: Rect,
    footer: Rect,
    slots: Vec<Rect>,
    shown_destinations: usize,
}

fn mirror_badge_layout(rect: Rect, count: usize) -> MirrorBadgeLayout {
    let footer_height = (rect.height() * 0.3).min(62.0);
    let footer = Rect::from_min_max(
        Pos2::new(rect.left(), rect.bottom() - footer_height),
        rect.max,
    );
    let padding = 14.0_f32.min(rect.width() / 4.0).min(footer_height / 4.0);
    let width = (rect.width() - 2.0 * padding).max(0.0);
    let capacity = ((width + 6.0) / 70.0).floor().max(1.0) as usize;
    let slot_count = count.min(capacity);
    let shown_destinations = if count > capacity {
        capacity - 1
    } else {
        count
    };
    let slot_width = 64.0_f32.min(width);
    let slot_height = (footer_height - 2.0 * padding).min(30.0);
    let total_width = slot_count as f32 * slot_width + slot_count.saturating_sub(1) as f32 * 6.0;
    let left = rect.right() - padding - total_width;
    let slots = (0..slot_count)
        .map(|i| {
            Rect::from_min_size(
                Pos2::new(
                    left + i as f32 * (slot_width + 6.0),
                    footer.center().y - slot_height / 2.0,
                ),
                Vec2::new(slot_width, slot_height),
            )
        })
        .collect();
    MirrorBadgeLayout {
        text_rect: Rect::from_min_max(rect.min, Pos2::new(rect.right(), footer.top())),
        footer,
        slots,
        shown_destinations,
    }
}

fn paint_mirror_badges(
    painter: &egui::Painter,
    layout: &MirrorBadgeLayout,
    destinations: &[&ScreenConfig],
    color_ids: &[String],
) {
    painter.rect_filled(layout.footer.shrink(3.0), 0.0, crate::theme::FIELD);
    if layout.footer.height() >= 44.0 && layout.footer.width() >= 84.0 {
        painter.text(
            layout.footer.left_center() + Vec2::new(14.0, 0.0),
            Align2::LEFT_CENTER,
            "Spiegelt auf",
            FontId::proportional(13.0),
            Color32::WHITE,
        );
    }
    for (index, rect) in layout.slots.iter().enumerate() {
        let (label, color) = if index < layout.shown_destinations {
            let screen = destinations[index];
            (
                screen.connector_name.clone(),
                color_for_id_among(&screen.screen_identifier(), color_ids),
            )
        } else {
            (
                format!("+{}", destinations.len() - layout.shown_destinations),
                Color32::from_gray(70),
            )
        };
        let stand_height = (rect.height() * 0.2).min(6.0);
        let display = Rect::from_min_max(
            rect.min,
            Pos2::new(rect.right(), rect.bottom() - stand_height),
        );
        painter.rect_filled(display, 4.0, crate::theme::CARD);
        painter.rect_stroke(
            display,
            4.0,
            Stroke::new(1.5_f32, color),
            StrokeKind::Inside,
        );
        painter.rect_filled(display.shrink(3.0), 2.0, color);
        let stand_stroke = Stroke::new(1.5_f32, color);
        painter.line_segment(
            [display.center_bottom(), rect.center_bottom()],
            stand_stroke,
        );
        painter.line_segment(
            [
                Pos2::new(rect.center().x - rect.width() * 0.18, rect.bottom()),
                Pos2::new(rect.center().x + rect.width() * 0.18, rect.bottom()),
            ],
            stand_stroke,
        );
        if display.width() >= 28.0 && display.height() >= 12.0 {
            painter
                .with_clip_rect(display.shrink(2.0).intersect(painter.clip_rect()))
                .text(
                    display.center(),
                    Align2::CENTER_CENTER,
                    label,
                    FontId::proportional(11.0),
                    Color32::WHITE,
                );
        }
    }
}

fn screen_toggle(ui: &mut egui::Ui, enabled: &mut bool, color: Color32) {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(52.0, 28.0), Sense::click());
    if response.clicked() {
        *enabled = !*enabled;
    }
    response.clone().on_hover_text("Enable / disable display");
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::Checkbox,
            ui.is_enabled(),
            *enabled,
            "Enabled",
        )
    });
    ui.painter().rect_filled(
        rect,
        14.0,
        if *enabled {
            color
        } else {
            Color32::from_gray(80)
        },
    );
    let x = if *enabled {
        rect.right() - 14.0
    } else {
        rect.left() + 14.0
    };
    ui.painter()
        .circle_filled(Pos2::new(x, rect.center().y), 11.0, Color32::from_gray(248));
}

fn rotation_control(ui: &mut egui::Ui, rotation: &mut i32) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let width = ((ui.spacing().combo_width - 12.0) / 4.0).max(28.0);
        for angle in [0, 90, 180, 270] {
            let selected = *rotation == angle;
            let response = ui.add_sized(
                [width, 34.0],
                egui::Button::new("").fill(if selected {
                    crate::theme::BLUE
                } else {
                    crate::theme::FIELD
                }),
            );
            if response.clicked() {
                *rotation = angle;
            }
            response.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::WidgetType::RadioButton,
                    ui.is_enabled(),
                    selected,
                    format!("{angle}°"),
                )
            });
            let center = response.rect.center();
            let size = if angle % 180 == 0 {
                Vec2::new(23.0, 16.0)
            } else {
                Vec2::new(16.0, 23.0)
            };
            let color = if ui.is_enabled() {
                Color32::from_gray(235)
            } else {
                crate::theme::MUTED
            };
            let painter = ui.painter();
            painter.rect_stroke(
                Rect::from_center_size(center, size),
                2.0,
                Stroke::new(1.2_f32, color),
                StrokeKind::Inside,
            );
            let direction = match angle {
                0 => Vec2::new(0.0, -1.0),
                90 => Vec2::new(1.0, 0.0),
                180 => Vec2::new(0.0, 1.0),
                _ => Vec2::new(-1.0, 0.0),
            };
            // Explicit geometry keeps the arrowhead legible at this small size.
            let tip = center + direction * 4.5;
            let head_base = tip - direction * 3.5;
            let perpendicular = Vec2::new(-direction.y, direction.x);
            let arrow_stroke = Stroke::new(1.5_f32, color);
            painter.line_segment([center - direction * 4.5, tip], arrow_stroke);
            painter.add(egui::Shape::line(
                vec![
                    head_base + perpendicular * 3.0,
                    tip,
                    head_base - perpendicular * 3.0,
                ],
                arrow_stroke,
            ));
            response.on_hover_text(format!("{angle}°"));
        }
    });
}

fn resolution_control(
    ui: &mut egui::Ui,
    screen: &mut ScreenConfig,
    uid: &str,
    runtime_modes: &HashMap<String, Vec<OutputMode>>,
) {
    ui.label("Resolution");
    ui.add_enabled_ui(screen.enabled, |ui| {
        egui::ComboBox::from_id_salt(format!("mode-side-{uid}"))
            .selected_text(screen.selected_mode.as_kanshi_mode())
            .show_ui(ui, |ui| {
                ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
                    let modes = runtime_modes
                        .get(&screen.connector_name)
                        .or_else(|| runtime_modes.get(&screen.id))
                        .unwrap_or(&screen.available_modes);
                    for mode in modes {
                        if ui
                            .selectable_label(*mode == screen.selected_mode, mode.as_kanshi_mode())
                            .clicked()
                        {
                            screen.selected_mode = mode.clone();
                        }
                    }
                });
            });
    });
    ui.end_row();
}

fn toolbar_button(ui: &mut egui::Ui, label: &str, width: f32, rescan: bool) -> egui::Response {
    let response = ui.add_sized(
        [width, 46.0],
        egui::Button::new(format!("    {label}")).fill(crate::theme::CARD),
    );
    let center = response.rect.left_center() + Vec2::new(26.0, 0.0);
    let stroke = Stroke::new(1.5_f32, Color32::from_gray(238));
    if rescan {
        for offset in [0.0, std::f32::consts::PI] {
            let points: Vec<_> = (0..=16)
                .map(|i| {
                    let angle = offset + i as f32 / 16.0 * 2.4;
                    center + Vec2::angled(angle) * 8.0
                })
                .collect();
            let end = *points.last().unwrap();
            ui.painter().add(egui::Shape::line(points, stroke));
            let direction = Vec2::angled(offset + 2.4);
            ui.painter()
                .line_segment([end, end + direction * 5.0], stroke);
            ui.painter()
                .line_segment([end, end + Vec2::angled(offset + 0.8) * 5.0], stroke);
        }
    } else {
        let display = Rect::from_center_size(center - Vec2::new(0.0, 2.0), Vec2::new(17.0, 12.0));
        ui.painter()
            .rect_stroke(display, 1.0, stroke, StrokeKind::Inside);
        ui.painter().line_segment(
            [display.center_bottom(), center + Vec2::new(0.0, 8.0)],
            stroke,
        );
        ui.painter().line_segment(
            [center + Vec2::new(-5.0, 8.0), center + Vec2::new(5.0, 8.0)],
            stroke,
        );
    }
    response
}

pub fn render_main_ui(app: &mut KanshiApp, ctx: &egui::Context) {
    egui::TopBottomPanel::bottom("bottom_bar")
        .show_separator_line(false)
        .frame(
            egui::Frame::new()
                .fill(crate::theme::BACKGROUND)
                .inner_margin(egui::Margin::symmetric(12, 4)),
        )
        .show(ctx, |ui| {
            // Add vertical padding inside the bottom bar.
            ui.vertical(|ui| {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    // Left-aligned group: Identify, Rescan, Align
                    let identify_label = if app.state.identify_enabled {
                        "Hide Overlays"
                    } else {
                        "Identify Screens"
                    };
                    if toolbar_button(ui, identify_label, 188.0, false).clicked() {
                        app.identify_screens();
                    }

                    if toolbar_button(ui, "Rescan", 132.0, true).clicked() {
                        app.refresh_all();
                    }

                    ui.add_space(12.0);
                    ui.label(
                        egui::RichText::new(format!(
                            "Compositor: {}",
                            crate::output_backend::compositor_label()
                        ))
                        .color(crate::theme::MUTED),
                    );
                    let (dot, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                    ui.painter().circle_filled(
                        dot.center(),
                        6.0,
                        if app.state.connected_outputs.is_empty() {
                            crate::theme::MUTED
                        } else {
                            Color32::from_rgb(70, 145, 88)
                        },
                    );

                    // Align button removed per UI request.

                    // Spacer to push the Apply button to the right edge. Keep a 36px margin.
                    let remaining = ui.available_size_before_wrap().x;
                    let apply_w = 142.0f32;
                    // No extra right margin requested; align Apply to right edge.
                    let spacer = (remaining - apply_w - ui.spacing().item_spacing.x).max(0.0);
                    ui.add_space(spacer);

                    // Right-aligned Apply button
                    if ui
                        .add_enabled(
                            !app.state.current_profile_read_only,
                            egui::Button::new("Apply")
                                .fill(crate::theme::BLUE)
                                .min_size(Vec2::new(apply_w, 46.0)),
                        )
                        .clicked()
                    {
                        app.apply_current_profile();
                    }
                });
                ui.add_space(8.0);
            });
        });

    egui::SidePanel::right("profiles_panel")
        .resizable(true)
        .show_separator_line(false)
        .default_width(442.0)
        .min_width(330.0)
        .max_width(800.0)
        .frame(
            egui::Frame::new()
                .fill(crate::theme::BACKGROUND)
                .inner_margin(egui::Margin::symmetric(18, 20)),
        )
        .show(ctx, |ui| {
            ui.set_min_width(ui.available_width());
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let runtime_color_ids = app
                        .state
                        .connected_outputs
                        .iter()
                        .map(|output| output.screen_identifier())
                        .collect::<Vec<_>>();
                    if let Some(profile) = app.state.current_profile.as_mut() {
                        if app.state.current_profile_read_only {
                            ui.label(
                                "This profile does not match current hardware and is read-only.",
                            );
                        }
                        // Build a map of runtime-available modes keyed by composite
                        // identifier and connector name.
                        let mut runtime_modes: HashMap<String, Vec<OutputMode>> = HashMap::new();
                        for out in &app.state.connected_outputs {
                            let did = out.screen_identifier();
                            runtime_modes.insert(did.clone(), out.available_modes.clone());
                            runtime_modes
                                .insert(out.connector_name.clone(), out.available_modes.clone());
                        }

                        // Make each screen box fill the full sidebar width and have
                        // the same fixed height so the layout looks consistent.
                        // Reduced height to avoid visible empty space at the bottom.
                        // Render boxes without background/border and insert a horizontal
                        // separator between them. Boxes size to their content.
                        let last = profile.screens.len().saturating_sub(1);
                        let active_color_ids = if runtime_color_ids.is_empty() {
                            profile
                                .screens
                                .iter()
                                .map(|screen| screen.screen_identifier())
                                .collect::<Vec<_>>()
                        } else {
                            runtime_color_ids.clone()
                        };

                        // Precompute candidate mirror target lists for each screen to
                        // avoid immutable borrows of profile.screens while we iterate
                        // mutably. Each entry is a Vec<String> of ids that are enabled
                        // and not mirroring (excluding the screen itself).
                        let mut candidate_lists: Vec<Vec<String>> = Vec::new();
                        // Snapshot some physical info to decide repositioning when a
                        // screen is unmirrored. This avoids borrowing profile while we
                        // hold a mutable reference to one of its screens.
                        let mut physical_snapshot: Vec<(String, i32, i32, i32, i32, bool)> =
                            Vec::new();
                        for s in &profile.screens {
                            let list = profile
                                .screens
                                .iter()
                                .filter(|o| {
                                    o.enabled
                                        && !o.mirror
                                        && o.screen_identifier() != s.screen_identifier()
                                })
                                .map(|o| o.screen_identifier())
                                .collect::<Vec<_>>();
                            candidate_lists.push(list);
                            // Store the physical width/height adjusted for rotation
                            let (pw, ph) = if s.rotation % 180 != 0 {
                                (s.selected_mode.height as i32, s.selected_mode.width as i32)
                            } else {
                                (s.selected_mode.width as i32, s.selected_mode.height as i32)
                            };
                            physical_snapshot.push((
                                s.screen_identifier(),
                                s.pos_x,
                                s.pos_y,
                                pw,
                                ph,
                                s.mirror,
                            ));
                        }
                        let connector_labels: HashMap<_, _> = profile
                            .screens
                            .iter()
                            .map(|s| (s.screen_identifier(), s.connector_name.clone()))
                            .collect();

                        for (idx, screen) in profile.screens.iter_mut().enumerate() {
                            // Create a short stable UID for this screen derived from
                            // both its friendly id and connector so UI element IDs
                            // remain unique even when multiple screens share the
                            // same friendly name.
                            let id_clone = screen.id.clone();
                            let conn_clone = screen.connector_name.clone();
                            let uid = {
                                let mut hasher = DefaultHasher::new();
                                id_clone.hash(&mut hasher);
                                conn_clone.hash(&mut hasher);
                                format!("{:x}", hasher.finish())
                            };

                            let left_color =
                                color_for_id_among(&screen.screen_identifier(), &active_color_ids);
                            let card = egui::Frame::new()
                                .fill(crate::theme::CARD)
                                .corner_radius(14.0)
                                .inner_margin(egui::Margin {
                                    left: 22,
                                    right: 14,
                                    top: 14,
                                    bottom: 14,
                                })
                                .show(ui, |ui| {
                                    ui.set_width((ui.available_width()).max(0.0));
                                    ui.add_enabled_ui(!app.state.current_profile_read_only, |ui| {
                                        // Left color bar spanning the whole card height
                                        ui.vertical(|ui| {
                                            ui.horizontal(|ui| {
                                                ui.with_layout(
                                                    egui::Layout::right_to_left(
                                                        egui::Align::Center,
                                                    ),
                                                    |ui| {
                                                        screen_toggle(
                                                            ui,
                                                            &mut screen.enabled,
                                                            left_color,
                                                        );
                                                        let text_width = ui.available_width();
                                                        ui.allocate_ui_with_layout(
                                                            Vec2::new(text_width, 38.0),
                                                            egui::Layout::top_down(
                                                                egui::Align::Min,
                                                            ),
                                                            |ui| {
                                                                ui.spacing_mut().item_spacing.y =
                                                                    2.0;
                                                                ui.label(
                                                                    egui::RichText::new(
                                                                        &screen.connector_name,
                                                                    )
                                                                    .size(18.0),
                                                                );
                                                                ui.add(
                                                                    egui::Label::new(
                                                                        egui::RichText::new(
                                                                            &screen.id,
                                                                        )
                                                                        .size(11.0)
                                                                        .color(crate::theme::MUTED),
                                                                    )
                                                                    .truncate(),
                                                                )
                                                                .on_hover_text(
                                                                    screen
                                                                        .screen_identifier_label(),
                                                                );
                                                            },
                                                        );
                                                    },
                                                );
                                            });
                                            ui.add_space(2.0);
                                            ui.separator();
                                            ui.add_space(4.0);
                                            ui.spacing_mut().interact_size = Vec2::new(180.0, 34.0);
                                            ui.spacing_mut().combo_width =
                                                (ui.available_width() * 0.52).max(150.0);
                                            egui::Grid::new(format!("grid-{}", uid))
                                                .num_columns(2)
                                                .min_col_width(
                                                    (ui.available_width() * 0.46 - 10.0).max(90.0),
                                                )
                                                .spacing([10.0, 10.0])
                                                .striped(false)
                                                .show(ui, |ui| {
                                                    resolution_control(
                                                        ui,
                                                        screen,
                                                        &uid,
                                                        &runtime_modes,
                                                    );
                                                    // Scale
                                                    ui.label("Scale");
                                                    ui.add_enabled_ui(screen.enabled, |ui| {
                                                        ui.add(
                                                            egui::DragValue::new(&mut screen.scale)
                                                                .speed(0.1)
                                                                .min_decimals(1)
                                                                .range(0.5..=4.0),
                                                        );
                                                    });
                                                    ui.end_row();

                                                    // Rotation
                                                    ui.label("Rotation");
                                                    ui.add_enabled_ui(screen.enabled, |ui| {
                                                        rotation_control(ui, &mut screen.rotation);
                                                    });
                                                    ui.end_row();

                                                    // Mirror: always show the pulldown. "None" means not mirrored.
                                                    ui.label("Mirror");
                                                    // capture previous mirror state to detect unmirror
                                                    let prev_mirror = screen.mirror;
                                                    let candidates = &candidate_lists[idx];
                                                    // Ensure current target is valid
                                                    if let Some(ref t) = screen.mirror_target
                                                        && !candidates.contains(t)
                                                    {
                                                        screen.mirror_target = None;
                                                    }
                                                    let selected_text = screen
                                                        .mirror_target
                                                        .as_deref()
                                                        .and_then(|key| {
                                                            connector_labels
                                                                .get(key)
                                                                .map(String::as_str)
                                                        })
                                                        .unwrap_or("None");
                                                    ui.add_enabled_ui(screen.enabled, |ui| {
                                                        egui::ComboBox::from_id_salt(format!(
                                                            "mirror-target-{}",
                                                            uid
                                                        ))
                                                        .selected_text(selected_text)
                                                        .show_ui(ui, |ui| {
                                                            ui.with_layout(
                                                                egui::Layout::top_down_justified(
                                                                    egui::Align::Min,
                                                                ),
                                                                |ui| {
                                                                    ui.selectable_value(
                                                                        &mut screen.mirror_target,
                                                                        None,
                                                                        "None",
                                                                    );
                                                                    for cand in candidates.iter() {
                                                                        ui.selectable_value(
                                                                            &mut screen
                                                                                .mirror_target,
                                                                            Some(cand.clone()),
                                                                            connector_labels
                                                                                .get(cand)
                                                                                .unwrap_or(cand),
                                                                        );
                                                                    }
                                                                },
                                                            );
                                                        });
                                                    });

                                                    // Keep mirror flag consistent and handle unmirror reposition
                                                    screen.mirror = screen.mirror_target.is_some();
                                                    if prev_mirror && !screen.mirror {
                                                        // compute current bbox in physical pixels
                                                        let left = screen.pos_x;
                                                        let top = screen.pos_y;
                                                        let right = left
                                                            + screen.selected_mode.width as i32;
                                                        let bottom = top
                                                            + screen.selected_mode.height as i32;
                                                        let mut overlaps = false;
                                                        let mut max_right = right;
                                                        for (oid, ox, oy, ow, oh, omirror) in
                                                            &physical_snapshot
                                                        {
                                                            if *oid == screen.screen_identifier() {
                                                                continue;
                                                            }
                                                            // skip mirrored screens; they are not visible
                                                            if *omirror {
                                                                continue;
                                                            }
                                                            let oleft = *ox;
                                                            let otop = *oy;
                                                            let oright = oleft + *ow;
                                                            let obottom = otop + *oh;
                                                            if !(right <= oleft
                                                                || left >= oright
                                                                || bottom <= otop
                                                                || top >= obottom)
                                                            {
                                                                overlaps = true;
                                                            }
                                                            if oright > max_right {
                                                                max_right = oright;
                                                            }
                                                        }
                                                        if overlaps {
                                                            let padding = 40; // physical px
                                                            screen.pos_x = max_right + padding;
                                                        }
                                                    }
                                                    ui.end_row();
                                                });
                                        });
                                    });
                                });
                            // Clip the accent into the same rounded silhouette as the card.
                            let rect = card.response.rect;
                            let bar = Rect::from_min_size(rect.min, Vec2::new(9.0, rect.height()));
                            ui.painter()
                                .with_clip_rect(bar)
                                .rect_filled(rect, 14.0, left_color);

                            // Add small vertical gap and separator unless last
                            if idx != last {
                                ui.add_space(8.0);
                            }
                        }
                    }
                });
        });

    // Status bar removed

    if app.state.pending_confirmation {
        render_confirmation_dialog(app, ctx);
    }

    // First-run informational dialog when using a dedicated kanshiui file.
    if app.state.show_first_run_dialog {
        egui::Window::new("About KanshiUI")
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                // Top margin for dialog content (small)
                ui.add_space(8.0);
                ui.label("KanshiUI will manage display configuration using a dedicated file and a user systemd service.");
                ui.label("Your existing kanshi configuration will not be modified, but it will not be used while KanshiUI manages output profiles.");
                ui.label("If you only want to temporarily adjust your screens, this is fine — KanshiUI keeps backups and lets you restore the previous configuration.");
                ui.horizontal_centered(|ui| {
                    if ui
                        .add_sized([160.0, 40.0], egui::Button::new("OK"))
                        .clicked()
                    {
                        app.state.show_first_run_dialog = false;
                    }
                });
            });
        // ensure repaint so the dialog is interactive
        ctx.request_repaint();
    }

    egui::CentralPanel::default()
        .frame(egui::Frame::new().fill(crate::theme::BACKGROUND))
        .show(ctx, |ui| {
            // Read flags we need before mutably borrowing current_profile
            let read_only = app.state.current_profile_read_only;
            if app.state.current_profile.is_some() {
                render_canvas(app, ui, !read_only);
            } else {
                ui.centered_and_justified(|ui| {
                    ui.label("No profile loaded");
                });
            }
        });

    if let Some(message) = app.state.error_dialog.clone() {
        let mut dismiss = false;
        egui::Modal::new(egui::Id::new("error_dialog")).show(ctx, |ui| {
            let width = (ctx.screen_rect().width() - 64.0).clamp(160.0, 640.0);
            ui.set_width(width);
            ui.heading(egui::RichText::new("Fehler").color(ui.visuals().error_fg_color));
            ui.add_space(12.0);
            egui::ScrollArea::vertical()
                .max_height((ctx.screen_rect().height() * 0.6).max(80.0))
                .show(ui, |ui| {
                    ui.add(egui::Label::new(&message).wrap().selectable(true));
                });
            ui.add_space(16.0);
            ui.horizontal(|ui| {
                if ui.button("Details kopieren").clicked() {
                    ui.ctx().copy_text(message.clone());
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    dismiss = ui
                        .add_sized([100.0, 36.0], egui::Button::new("OK"))
                        .clicked();
                });
            });
        });
        if dismiss {
            app.state.error_dialog = None;
        }
    }
}

struct ConfirmationDisplay {
    heading: String,
    connector: String,
    mirror_source: Option<String>,
    details: String,
    tooltip: String,
}

fn confirmation_displays(profile: &crate::model::Profile) -> Vec<ConfirmationDisplay> {
    profile
        .screens
        .iter()
        .map(|screen| {
            let source = screen.mirror_target.as_ref().and_then(|key| {
                profile
                    .screens
                    .iter()
                    .find(|source| source.screen_identifier() == *key)
            });
            let mirror_source = (screen.enabled && screen.mirror).then(|| {
                source
                    .map_or("?", |source| source.connector_name.as_str())
                    .to_string()
            });
            let heading = if let Some(source) = &mirror_source {
                format!("{} mirrors {}", screen.connector_name, source)
            } else {
                screen.connector_name.clone()
            };
            let details = if !screen.enabled {
                "Disabled".to_string()
            } else if screen.mirror {
                format!(
                    "Mirror · Fit to screen · {} × {}",
                    screen.selected_mode.width, screen.selected_mode.height
                )
            } else {
                let rotation = if screen.rotation == 0 {
                    String::new()
                } else {
                    format!(" · {}°", screen.rotation)
                };
                format!(
                    "{} × {} · {} Hz · Scale {}{}",
                    screen.selected_mode.width,
                    screen.selected_mode.height,
                    trim_float(screen.selected_mode.refresh_hz),
                    trim_float(screen.scale),
                    rotation
                )
            };
            ConfirmationDisplay {
                heading,
                connector: screen.connector_name.clone(),
                mirror_source,
                details,
                tooltip: screen.id.clone(),
            }
        })
        .collect()
}

fn countdown_seconds(remaining: std::time::Duration) -> u64 {
    remaining
        .as_secs()
        .saturating_add(u64::from(remaining.subsec_nanos() != 0))
}

fn centered_label(ui: &mut egui::Ui, text: egui::RichText) -> egui::Response {
    ui.add(egui::Label::new(text).wrap().halign(egui::Align::Center))
}

fn confirmation_display_heading(ui: &mut egui::Ui, display: &ConfirmationDisplay, size: f32) {
    let Some(source_name) = &display.mirror_source else {
        ui.add(
            egui::Label::new(egui::RichText::new(&display.heading).size(size).strong())
                .truncate()
                .halign(egui::Align::Center),
        )
        .on_hover_text(&display.tooltip);
        return;
    };
    // Draw the arrow as geometry: the bundled UI font does not contain every
    // Unicode arrow and otherwise renders a missing-glyph square.
    let color = ui.visuals().text_color();
    let arrow_width = 20.0;
    let gap = 6.0;
    let mut font = FontId::proportional(size);
    let mut destination =
        ui.painter()
            .layout_no_wrap(display.connector.clone(), font.clone(), color);
    let mut source = ui
        .painter()
        .layout_no_wrap(source_name.clone(), font.clone(), color);
    let labels_width = destination.size().x + source.size().x;
    let available = ui.available_width();
    if labels_width + arrow_width + 2.0 * gap > available {
        font.size *= ((available - arrow_width - 2.0 * gap) / labels_width).clamp(0.5, 1.0);
        destination = ui
            .painter()
            .layout_no_wrap(display.connector.clone(), font.clone(), color);
        source = ui
            .painter()
            .layout_no_wrap(source_name.clone(), font, color);
    }
    let total_width = destination.size().x + source.size().x + arrow_width + 2.0 * gap;
    let height = destination.size().y.max(source.size().y);
    let (rect, response) = ui.allocate_exact_size(Vec2::new(available, height), Sense::hover());
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let x = rect.center().x - total_width / 2.0;
    let arrow_right = x + destination.size().x + gap + arrow_width;
    let source_left = arrow_right + gap;
    painter.galley(
        Pos2::new(x, rect.center().y - destination.size().y / 2.0),
        destination,
        color,
    );
    painter.arrow(
        Pos2::new(arrow_right, rect.center().y),
        Vec2::new(-arrow_width, 0.0),
        Stroke::new(1.5_f32, color),
    );
    painter.galley(
        Pos2::new(source_left, rect.center().y - source.size().y / 2.0),
        source,
        color,
    );
    response.on_hover_text(format!("{}\n{}", display.heading, display.tooltip));
}

fn render_confirmation_dialog(app: &mut KanshiApp, ctx: &egui::Context) {
    let remaining = app
        .state
        .confirm_deadline
        .map_or(std::time::Duration::ZERO, |deadline| {
            deadline.saturating_duration_since(Instant::now())
        });
    if remaining.is_zero() {
        app.revert_pending_configuration(true);
        return;
    }
    let mut keep = false;
    let mut revert = false;
    let compact = ctx.screen_rect().height() < 520.0;
    let margin = if compact { 12.0 } else { 20.0 };
    let width = (ctx.screen_rect().width() - margin * 2.0 - 32.0).clamp(160.0, 440.0);
    let displays = app
        .state
        .current_profile
        .as_ref()
        .map(confirmation_displays)
        .unwrap_or_default();
    let custom_name = app.state.current_profile_name.trim();
    let custom_name =
        (!custom_name.is_empty() && !custom_name.starts_with("Auto - ")).then_some(custom_name);
    // Reserve room for the question, countdown and action buttons first. A
    // large monitor list is summarized, never allowed to push actions offscreen.
    let reserved = if compact { 190.0 } else { 300.0 }
        + if custom_name.is_some() { 24.0 } else { 0.0 }
        + if app.state.confirmation_warning.is_some() {
            28.0
        } else {
            0.0
        };
    let max_rows = ((ctx.screen_rect().height() - reserved - 32.0)
        / if compact { 42.0 } else { 54.0 })
    .floor()
    .max(1.0) as usize;
    let frame = egui::Frame::popup(&ctx.style())
        .inner_margin(margin)
        .corner_radius(12.0);
    egui::Modal::new(egui::Id::new("confirm_configuration"))
        .frame(frame)
        .show(ctx, |ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = if compact { 2.0 } else { 4.0 };
            ui.vertical_centered(|ui| {
                centered_label(
                    ui,
                    egui::RichText::new(if ctx.screen_rect().height() < 360.0 {
                        "Keep these settings?"
                    } else {
                        "Keep these display settings?"
                    })
                    .size(if compact { 22.0 } else { 24.0 })
                    .strong(),
                );
                if !compact {
                    ui.add_space(6.0);
                    centered_label(
                        ui,
                        egui::RichText::new("Check that every display looks correct.")
                            .size(15.0)
                            .weak(),
                    );
                }
                ui.add_space(if compact { 6.0 } else { 14.0 });
                centered_label(
                    ui,
                    egui::RichText::new(if compact {
                        format!("Reverting in {} s", countdown_seconds(remaining))
                    } else {
                        format!("{} s", countdown_seconds(remaining))
                    })
                    .size(if compact { 24.0 } else { 32.0 })
                    .strong(),
                );
                if !compact {
                    centered_label(
                        ui,
                        egui::RichText::new("Until the previous settings are restored")
                            .size(13.0)
                            .weak(),
                    );
                }
                ui.add_space(if compact { 4.0 } else { 8.0 });
                ui.add(
                    egui::ProgressBar::new((remaining.as_secs_f32() / 10.0).clamp(0.0, 1.0))
                        .desired_width(width)
                        .desired_height(4.0),
                );
                ui.add_space(if compact { 8.0 } else { 16.0 });

                egui::Frame::new()
                    .fill(ui.visuals().extreme_bg_color)
                    .corner_radius(8.0)
                    .inner_margin(if compact { 8.0 } else { 12.0 })
                    .show(ui, |ui| {
                        ui.set_width((width - if compact { 16.0 } else { 24.0 }).max(100.0));
                        ui.vertical_centered(|ui| {
                            centered_label(
                                ui,
                                egui::RichText::new("Applied configuration")
                                    .size(13.0)
                                    .weak(),
                            );
                            if let Some(name) = custom_name {
                                ui.add_space(4.0);
                                ui.add(
                                    egui::Label::new(egui::RichText::new(name).size(16.0).strong())
                                        .truncate()
                                        .halign(egui::Align::Center),
                                )
                                .on_hover_text(name);
                            }
                            for (index, display) in displays.iter().take(max_rows).enumerate() {
                                ui.add_space(if compact { 4.0 } else { 8.0 });
                                if index > 0 {
                                    ui.separator();
                                    ui.add_space(if compact { 0.0 } else { 4.0 });
                                }
                                confirmation_display_heading(
                                    ui,
                                    display,
                                    if compact { 15.0 } else { 16.0 },
                                );
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(&display.details)
                                            .size(if compact { 12.0 } else { 13.0 })
                                            .weak(),
                                    )
                                    .truncate()
                                    .halign(egui::Align::Center),
                                )
                                .on_hover_text(&display.details);
                            }
                            if displays.len() > max_rows {
                                ui.add_space(4.0);
                                let details = displays[max_rows..]
                                    .iter()
                                    .map(|display| {
                                        format!("{}\n{}", display.heading, display.details)
                                    })
                                    .collect::<Vec<_>>()
                                    .join("\n\n");
                                centered_label(
                                    ui,
                                    egui::RichText::new(format!(
                                        "+ {} more displays",
                                        displays.len() - max_rows,
                                    ))
                                    .size(12.0)
                                    .weak(),
                                )
                                .on_hover_text(details);
                            }
                        });
                    });

                if let Some(warning) = &app.state.confirmation_warning {
                    ui.add_space(if compact { 4.0 } else { 10.0 });
                    centered_label(
                        ui,
                        egui::RichText::new("Verification notice")
                            .size(13.0)
                            .color(ui.visuals().warn_fg_color),
                    )
                    .on_hover_text(warning);
                }
                ui.add_space(if compact { 10.0 } else { 18.0 });
                ui.horizontal(|ui| {
                    let gap = 12.0;
                    ui.spacing_mut().item_spacing.x = gap;
                    let button_width = ((ui.available_width() - gap) / 2.0).max(50.0);
                    keep = ui
                        .add_sized(
                            [button_width, if compact { 40.0 } else { 44.0 }],
                            egui::Button::new(
                                egui::RichText::new("Keep settings").size(16.0).strong(),
                            )
                            .fill(ui.visuals().selection.bg_fill),
                        )
                        .clicked();
                    revert = ui
                        .add_sized(
                            [button_width, if compact { 40.0 } else { 44.0 }],
                            egui::Button::new(egui::RichText::new("Revert").size(16.0)),
                        )
                        .clicked();
                });
            });
        });
    if keep {
        app.state.pending_confirmation = false;
        app.state.confirm_deadline = None;
        app.state.previous_config_contents = None;
        app.state.confirmation_warning = None;
        app.state.status = format!(
            "Profile '{}' confirmed",
            app.state.current_profile_name.trim()
        );
    } else if revert {
        app.revert_pending_configuration(false);
    } else {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
}

// (identify overlay rendering moved to overlay_app.rs)

fn render_canvas(app: &mut KanshiApp, ui: &mut egui::Ui, editable: bool) {
    let zoom_id = ui.make_persistent_id("canvas-zoom");
    let mut zoom = ui
        .ctx()
        .data_mut(|data| *data.get_temp_mut_or(zoom_id, 1.0_f32));
    let viewport = ui.available_rect_before_wrap();
    let wheel = ui.ctx().input_mut(|input| {
        if input
            .pointer
            .hover_pos()
            .is_some_and(|pos| viewport.contains(pos))
            && !input.pointer.any_down()
        {
            let delta = input.raw_scroll_delta.y;
            input.smooth_scroll_delta = Vec2::ZERO;
            input.raw_scroll_delta = Vec2::ZERO;
            delta
        } else {
            0.0
        }
    });
    if wheel != 0.0 {
        zoom = (zoom * (wheel * 0.003).exp()).clamp(0.3, 2.5);
        ui.ctx().data_mut(|data| data.insert_temp(zoom_id, zoom));
    }
    let pixels_per_mode_pixel = PIXELS_PER_MODE_PIXEL * zoom;
    let runtime_color_ids = app
        .state
        .connected_outputs
        .iter()
        .map(|output| output.screen_identifier())
        .collect::<Vec<_>>();
    let profile = match app.state.current_profile.as_mut() {
        Some(p) => p,
        None => return,
    };
    let available = ui.available_size();

    // Build a list of visible (non-mirroring) screen indices and precompute
    // UI rects only for those. Mirror destinations are shown as source badges,
    // not as independently draggable desktop rectangles.
    // Only show screens that are enabled and not mirroring on the canvas.
    let visible_indices: Vec<usize> = (0..profile.screens.len())
        .filter(|&i| profile.screens[i].enabled && !profile.screens[i].mirror)
        .collect();
    let active_color_ids = if runtime_color_ids.is_empty() {
        profile
            .screens
            .iter()
            .map(|screen| screen.screen_identifier())
            .collect::<Vec<_>>()
    } else {
        runtime_color_ids
    };

    // Compute bounding box in physical pixels (taking rotation/scale into account
    // for sizes) so we can make the scrollable content large enough to contain
    // all visible screens. We convert to UI pixels later by multiplying by
    // PIXELS_PER_MODE_PIXEL.
    let mut min_px_x = f32::INFINITY;
    let mut min_px_y = f32::INFINITY;
    let mut max_px_right = f32::NEG_INFINITY;
    let mut max_px_bottom = f32::NEG_INFINITY;
    if !visible_indices.is_empty() {
        for &i in &visible_indices {
            let s = &profile.screens[i];
            let (phys_w, phys_h) = if s.rotation % 180 != 0 {
                (s.selected_mode.height as f32, s.selected_mode.width as f32)
            } else {
                (s.selected_mode.width as f32, s.selected_mode.height as f32)
            };
            let left = s.pos_x as f32;
            let top = s.pos_y as f32;
            let right = left + (phys_w / s.scale as f32);
            let bottom = top + (phys_h / s.scale as f32);
            if left < min_px_x {
                min_px_x = left;
            }
            if top < min_px_y {
                min_px_y = top;
            }
            if right > max_px_right {
                max_px_right = right;
            }
            if bottom > max_px_bottom {
                max_px_bottom = bottom;
            }
        }
    } else {
        // No visible screens: default origin at 0 and content sized to available
        min_px_x = 0.0;
        min_px_y = 0.0;
        max_px_right = (available.x - 2.0 * CANVAS_MARGIN) / pixels_per_mode_pixel;
        max_px_bottom = (available.y - 2.0 * CANVAS_MARGIN) / pixels_per_mode_pixel;
    }

    // Convert bounding box into UI pixels and add margins. Ensure content is at
    // least as big as the available area to avoid shrinking the scroll region.
    let mut content_w = ((max_px_right - min_px_x) * pixels_per_mode_pixel) + 2.0 * CANVAS_MARGIN;
    let mut content_h = ((max_px_bottom - min_px_y) * pixels_per_mode_pixel) + 2.0 * CANVAS_MARGIN;
    if content_w < available.x {
        content_w = available.x;
    }
    if content_h < available.y {
        content_h = available.y;
    }

    // Use a scrollable area for the canvas so large configurations can be
    // panned when parts of the layout are out of view.
    egui::ScrollArea::both()
        .auto_shrink([false, false])
        .id_salt("canvas-scroll")
        .show(ui, |ui| {
            let (content_rect, _) =
                ui.allocate_exact_size(Vec2::new(content_w, content_h), Sense::hover());
            let painter = ui.painter_at(content_rect);

            let visible = content_rect.intersect(painter.clip_rect());
            let step = 18.0;
            let mut y = visible.top() + 16.0;
            while y < visible.bottom() {
                let mut x = visible.left() + 14.0;
                while x < visible.right() {
                    painter.circle_filled(Pos2::new(x, y), 0.7, Color32::from_gray(66));
                    x += step;
                }
                y += step;
            }

            // Continue with canvas rendering inside the scrollable content.
            // Precompute the UI rects for visible screens using the computed origin.
            // If a drag is in progress we capture a stable canvas origin in
            // app.state.drag_canvas_origin so the scrollable content doesn't
            // jump while the user is dragging a screen.
            let origin_x = app
                .state
                .drag_canvas_origin
                .map(|(x, _)| x)
                .unwrap_or((min_px_x - ((available.x - (max_px_right - min_px_x) * pixels_per_mode_pixel)
                    / 2.0 - CANVAS_MARGIN).max(0.0) / pixels_per_mode_pixel) as i32);
            let origin_y = app
                .state
                .drag_canvas_origin
                .map(|(_, y)| y)
                .unwrap_or((min_px_y - ((available.y - (max_px_bottom - min_px_y) * pixels_per_mode_pixel)
                    / 2.0 - CANVAS_MARGIN).max(0.0) / pixels_per_mode_pixel) as i32);
            let mut rects: Vec<Rect> = visible_indices
                .iter()
                .map(|&i| {
                    screen_rect_from_config(&profile.screens[i], content_rect, origin_x, origin_y, pixels_per_mode_pixel)
                })
                .collect();
            let mut regular_drop = None;
            let mut miniature_drop = None;

            // From here on the code mirrors the non-scrolling path but uses
            // the scrollable content_rect and precomputed rects.

            for vis_idx in 0..visible_indices.len() {
                let i = visible_indices[vis_idx];
                // Use the precomputed rect for UI interaction.
                let mut screen_rect = rects[vis_idx];
                let response = ui.allocate_rect(screen_rect, Sense::click_and_drag());

                if editable && response.dragged() {
                    // current pointer position
                    let pointer_pos = ui
                        .ctx()
                        .pointer_interact_pos()
                        .unwrap_or_else(|| Pos2::new(screen_rect.left(), screen_rect.top()));

                    // If this is a new drag for this screen, capture the anchor offset
                    if app.state.drag_anchor_screen != Some(i) {
                        app.state.drag_start_position =
                            Some((profile.screens[i].pos_x, profile.screens[i].pos_y));
                        let anchor_offset_x = pointer_pos.x - screen_rect.left();
                        let anchor_offset_y = pointer_pos.y - screen_rect.top();
                        app.state.drag_anchor_screen = Some(i);
                        app.state.drag_anchor_offset = Some((anchor_offset_x, anchor_offset_y));
                        // Capture the canvas origin at drag start so the
                        // scrollable content remains stable while dragging.
                        app.state.drag_canvas_origin = Some((origin_x, origin_y));
                    }

                    let (anchor_x, anchor_y) = app.state.drag_anchor_offset.unwrap_or((
                        pointer_pos.x - screen_rect.left(),
                        pointer_pos.y - screen_rect.top(),
                    ));

                    // Desired rectangle positioned so the pointer stays at the same relative offset
                    let desired_left = pointer_pos.x - anchor_x;
                    let desired_top = pointer_pos.y - anchor_y;
                    let desired = Rect::from_min_size(
                        Pos2::new(desired_left, desired_top),
                        screen_rect.size(),
                    );

                    // Build list of other screens' UI rects for snapping. rects[]
                    // were created by screen_rect_from_config and already map stored
                    // pos_x/pos_y (physical) to UI positions, and width/height are
                    // virtual sizes mapped to UI.
                    let mut others_ui: Vec<Rect> = Vec::new();
                    for (j, r) in rects.iter().enumerate() {
                        if j == vis_idx {
                            continue;
                        }
                        others_ui.push(*r);
                    }

                    let shift_held = ui.ctx().input(|i| i.modifiers.shift);

                    // Apply snapping in UI coordinates (consistent units). Threshold
                    // is 100 virtual px -> convert to UI pixels.
                    let final_rect = if !shift_held {
                        let threshold_ui = 100.0 * pixels_per_mode_pixel;
                        let snapped = snap_rect_to_others(desired, &others_ui, threshold_ui);
                        if (snapped.left() - desired.left()).abs() > 0.1
                            || (snapped.top() - desired.top()).abs() > 0.1
                        {
                            app.state.drag_snap_active = true;
                            snapped
                        } else {
                            app.state.drag_snap_active = false;
                            desired
                        }
                    } else {
                        app.state.drag_snap_active = false;
                        desired
                    };

                    // Convert final_rect UI coords back to stored physical pos_x/pos_y
                    let new_x_ui = final_rect.left() - (content_rect.left() + CANVAS_MARGIN);
                    let new_y_ui = final_rect.top() - (content_rect.top() + CANVAS_MARGIN);
                    let new_pos_x = (new_x_ui / pixels_per_mode_pixel) + origin_x as f32;
                    let new_pos_y = (new_y_ui / pixels_per_mode_pixel) + origin_y as f32;

                    let screen = &mut profile.screens[i];
                    screen.pos_x = new_pos_x.round() as i32;
                    screen.pos_y = new_pos_y.round() as i32;

                    // Recompute the UI rect for drawing after the update
                    screen_rect = screen_rect_from_config(screen, content_rect, origin_x, origin_y, pixels_per_mode_pixel);
                    rects[vis_idx] = screen_rect;

                }
                // drag_stopped is a separate frame from dragged.
                if editable && response.drag_stopped() {
                    regular_drop = Some(i);
                }

                // Borrow the (possibly-updated) screen for drawing
                let screen = &profile.screens[i];
                let destinations: Vec<_> = mirror_destinations(&profile.screens, screen)
                    .into_iter().map(|index| &profile.screens[index]).collect();
                let badges = (!destinations.is_empty())
                    .then(|| mirror_badge_layout(screen_rect, destinations.len()));
                if !destinations.is_empty() {
                    let names = destinations.iter()
                        .map(|s| format!("• {} ({})", s.id, s.connector_name))
                        .collect::<Vec<_>>().join("\n");
                    response.on_hover_text(format!(
                        "Bildquelle: {} ({})\nWird gespiegelt auf:\n{}\n\nKleine Monitore auf freie Fläche ziehen, um die Spiegelung zu lösen.\nVorschau des bearbeiteten Profils; Änderungen werden mit Apply übernommen.",
                        screen.id, screen.connector_name, names,
                    ));
                }
                let screen_painter = painter.with_clip_rect(screen_rect.intersect(painter.clip_rect()));

                // Use deterministic color per-screen as background when enabled,
                // fallback to gray when disabled so the user can tell disabled
                // screens apart. Keep text white for contrast.
                let fill = if screen.enabled {
                    let mut c = color_for_id_among(&screen.screen_identifier(), &active_color_ids);
                    // make slightly darker / semi-opaque for canvas readability
                    c = Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), 230);
                    c
                } else {
                    Color32::from_rgb(65, 65, 65)
                };
                screen_painter.rect_filled(screen_rect, 5.0, fill);
                screen_painter.rect_stroke(screen_rect, 5.0, Stroke::new(2.0_f32, fill), StrokeKind::Inside);
                let text_rect = badges.as_ref().map_or(screen_rect, |layout| layout.text_rect);
                let lines = crate::theme::display_lines(&screen.connector_name, &screen.id,
                    Some(&screen.selected_mode), screen.scale, screen.rotation);
                crate::theme::paint_display_text(&screen_painter, text_rect, &lines);
                if let Some(layout) = &badges {
                    paint_mirror_badges(&screen_painter, layout, &destinations, &active_color_ids);
                    for (slot, destination) in layout.slots.iter()
                        .zip(destinations.iter()).take(layout.shown_destinations)
                    {
                        let destination_index = profile.screens.iter()
                            .position(|s| s.screen_identifier() == destination.screen_identifier())
                            .expect("destination belongs to this profile");
                        let badge_response = ui.interact(
                            *slot,
                            ui.make_persistent_id(("mirror-drag", destination.screen_identifier())),
                            if editable { Sense::drag() } else { Sense::hover() },
                        );
                        if editable && badge_response.drag_started() {
                            app.state.drag_mirror_screen = Some(destination_index);
                        }
                        if editable && badge_response.drag_stopped() {
                            miniature_drop = Some(destination_index);
                        }
                        badge_response.on_hover_text(format!(
                            "{} ({}) zeigt das Bild von {}.\nZum Lösen auf freie Fläche ziehen; zum Wechseln auf einen anderen Monitor ziehen.\nMit Apply übernehmen.",
                            destination.id, destination.connector_name, screen.connector_name,
                        ));
                    }
                }
            }
            let dragging = app.state.drag_mirror_screen.or(app.state.drag_anchor_screen);
            let pointer = ui.ctx().pointer_interact_pos();
            let target = dragging.zip(pointer)
                .filter(|(_, pointer)| painter.clip_rect().contains(*pointer))
                .and_then(|(index, pointer)| mirror_drop_target(
                    &profile.screens, &visible_indices, &rects, index, pointer,
                ));
            if let Some(index) = target
                && let Some(slot) = visible_indices.iter().position(|&i| i == index)
            {
                let rect = rects[slot];
                painter.rect_stroke(rect.shrink(2.0), 0.0, Stroke::new(3.0_f32, Color32::YELLOW), StrokeKind::Inside);
                painter.text(rect.center_top() + Vec2::new(0.0, 6.0), Align2::CENTER_TOP,
                    "Hier spiegeln", FontId::proportional(13.0), Color32::YELLOW);
            }
            if let Some(index) = app.state.drag_mirror_screen && let Some(pointer) = pointer {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                let ghost = Rect::from_center_size(pointer, Vec2::new(86.0, 38.0));
                let color = color_for_id_among(&profile.screens[index].screen_identifier(), &active_color_ids);
                painter.rect_filled(ghost, 3.0, color);
                painter.rect_stroke(ghost, 3.0, Stroke::new(2.0_f32, Color32::WHITE), StrokeKind::Inside);
                painter.text(ghost.center(), Align2::CENTER_CENTER,
                    &profile.screens[index].connector_name, FontId::proportional(12.0), Color32::WHITE);
            }
            if let Some(index) = miniature_drop.or(regular_drop) {
                if let Some(target) = target {
                    set_mirror_target(&mut profile.screens, index, target);
                    app.state.status = "Spiegelung geändert — mit Apply übernehmen".into();
                } else if miniature_drop.is_some()
                    && let Some(pointer) = pointer
                    && painter.clip_rect().intersect(content_rect).contains(pointer)
                    && !rects.iter().any(|rect| rect.contains(pointer))
                {
                    detach_mirror(&mut profile.screens[index], pointer, content_rect, origin_x, origin_y, pixels_per_mode_pixel);
                    app.state.status = "Spiegelung gelöst — mit Apply übernehmen".into();
                } else if regular_drop.is_some()
                    && let Some(pointer) = pointer
                    && mirror_geometry_target(&profile.screens, &visible_indices, &rects, index, pointer).is_some()
                    && !mirror_destinations(&profile.screens, &profile.screens[index]).is_empty()
                {
                    if let Some((x, y)) = app.state.drag_start_position {
                        profile.screens[index].pos_x = x;
                        profile.screens[index].pos_y = y;
                    }
                    app.state.error_dialog = Some(
                        "Dieser Bildschirm dient bereits als Spiegelungsquelle. Bitte zuerst seine kleinen Spiegelungs-Monitore herausziehen, bevor er selbst einen anderen Bildschirm spiegeln kann.".into()
                    );
                }
                app.state.drag_mirror_screen = None;
                app.state.drag_anchor_screen = None;
                app.state.drag_start_position = None;
                app.state.drag_anchor_offset = None;
                app.state.drag_snap_active = false;
                app.state.drag_canvas_origin = None;
            }
            if !ui.ctx().input(|input| input.pointer.any_down()) {
                app.state.drag_mirror_screen = None;
                app.state.drag_anchor_screen = None;
                app.state.drag_start_position = None;
                app.state.drag_anchor_offset = None;
                app.state.drag_snap_active = false;
                app.state.drag_canvas_origin = None;
            }
        });

    let controls = Rect::from_min_size(
        viewport.right_bottom() - Vec2::new(168.0, 60.0),
        Vec2::new(148.0, 40.0),
    );
    // A child UI keeps the zoom controls fixed while the canvas scrolls.
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(controls)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
        |ui| {
            egui::Frame::new()
                .fill(crate::theme::CARD)
                .corner_radius(8.0)
                .inner_margin(4)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    let mut next_zoom = zoom;
                    if ui
                        .add_sized(
                            [32.0, 32.0],
                            egui::Button::new("−").fill(crate::theme::CARD),
                        )
                        .clicked()
                    {
                        next_zoom = (zoom - 0.1).max(0.3);
                    }
                    if ui
                        .add_sized(
                            [68.0, 32.0],
                            egui::Button::new(format!("{:.0}%", zoom * 100.0))
                                .fill(crate::theme::CARD),
                        )
                        .on_hover_text("Reset zoom")
                        .clicked()
                    {
                        next_zoom = 1.0;
                    }
                    if ui
                        .add_sized(
                            [32.0, 32.0],
                            egui::Button::new("+").fill(crate::theme::CARD),
                        )
                        .clicked()
                    {
                        next_zoom = (zoom + 0.1).min(2.5);
                    }
                    ui.ctx()
                        .data_mut(|data| data.insert_temp(zoom_id, next_zoom));
                });
        },
    );
}

fn screen_rect_from_config(
    screen: &ScreenConfig,
    canvas: Rect,
    origin_x: i32,
    origin_y: i32,
    pixels_per_mode_pixel: f32,
) -> Rect {
    // Show the virtual (logical) resolution when scale is applied. Virtual
    // width/height are physical dimensions divided by scale. Positions are
    // stored in physical pixels, so convert them to virtual coordinates for
    // display by dividing by the scale.
    let scale = screen.scale as f32;
    // Width/height are shown as virtual (physical / scale). Positions are
    // stored in physical pixels and must NOT be scaled; only the size is
    // reduced by the scale when displayed.
    // Account for rotation: swap width/height for 90/270
    let (phys_w, phys_h) = if screen.rotation % 180 != 0 {
        (
            screen.selected_mode.height as f32,
            screen.selected_mode.width as f32,
        )
    } else {
        (
            screen.selected_mode.width as f32,
            screen.selected_mode.height as f32,
        )
    };
    let w = (phys_w / scale) * pixels_per_mode_pixel;
    let h = (phys_h / scale) * pixels_per_mode_pixel;
    // Position relative to the computed origin so multiple screens that have
    // negative positions or large offsets are correctly placed inside the
    // scrollable content rect.
    let rel_x = (screen.pos_x - origin_x) as f32;
    let rel_y = (screen.pos_y - origin_y) as f32;
    let x = canvas.left() + CANVAS_MARGIN + rel_x * pixels_per_mode_pixel;
    let y = canvas.top() + CANVAS_MARGIN + rel_y * pixels_per_mode_pixel;
    Rect::from_min_size(Pos2::new(x, y), Vec2::new(w, h))
}

/// Snap `rect` to nearby edges in `others` if within `threshold_ui` pixels.
/// Returns a new rect translated by the chosen snap offsets.
fn snap_rect_to_others(mut rect: Rect, others: &[Rect], threshold_ui: f32) -> Rect {
    let mut best_dx: Option<f32> = None;
    let mut best_dy: Option<f32> = None;

    let cand_left = rect.left();
    let cand_right = rect.right();
    let cand_top = rect.top();
    let cand_bottom = rect.bottom();

    for o in others {
        let other_left = o.left();
        let other_right = o.right();
        let other_top = o.top();
        let other_bottom = o.bottom();

        // horizontal edges: candidate left/right to other left/right
        let candidates_x = [
            other_left - cand_left,
            other_left - cand_right,
            other_right - cand_left,
            other_right - cand_right,
        ];
        for &dx in &candidates_x {
            let adx = dx.abs();
            if adx <= threshold_ui && best_dx.map(|b| adx < b.abs()).unwrap_or(true) {
                best_dx = Some(dx);
            }
        }

        // vertical edges
        let candidates_y = [
            other_top - cand_top,
            other_top - cand_bottom,
            other_bottom - cand_top,
            other_bottom - cand_bottom,
        ];
        for &dy in &candidates_y {
            let ady = dy.abs();
            if ady <= threshold_ui && best_dy.map(|b| ady < b.abs()).unwrap_or(true) {
                best_dy = Some(dy);
            }
        }
    }

    let dx = best_dx.unwrap_or(0.0);
    let dy = best_dy.unwrap_or(0.0);
    rect = rect.translate(Vec2::new(dx, dy));
    rect
}
// consider_axis_candidate removed (unused)

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotation_icons_use_landscape_for_normal_and_select_each_angle() {
        let ctx = egui::Context::default();
        crate::theme::apply(&ctx);
        let mut rotation = 0;
        let frame = |rotation: &mut i32, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 100.0))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| rotation_control(ui, rotation));
                },
            )
        };
        frame(&mut rotation, vec![]);
        let output = frame(&mut rotation, vec![]);
        let buttons: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect) if (rect.rect.height() - 34.0).abs() < 0.1 => {
                    Some(rect.rect)
                }
                _ => None,
            })
            .collect();
        let monitors: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect)
                    if rect.rect.size() == Vec2::new(23.0, 16.0)
                        || rect.rect.size() == Vec2::new(16.0, 23.0) =>
                {
                    Some(rect.rect)
                }
                _ => None,
            })
            .collect();
        assert_eq!(buttons.len(), 4);
        assert_eq!(monitors.len(), 4);
        for (index, rect) in monitors.iter().enumerate() {
            assert_eq!(rect.width() > rect.height(), index % 2 == 0);
        }
        for (rect, angle) in buttons.iter().zip([0, 90, 180, 270]) {
            let point = rect.center();
            frame(
                &mut rotation,
                vec![
                    egui::Event::PointerMoved(point),
                    pointer_button(point, true),
                ],
            );
            frame(&mut rotation, vec![pointer_button(point, false)]);
            assert_eq!(rotation, angle);
        }
    }

    #[test]
    fn mouse_wheel_zooms_canvas_without_changing_screen_configuration() {
        let mut displays = screens();
        displays.truncate(1);
        let mut app = KanshiApp {
            state: crate::model::AppState {
                current_profile: Some(crate::model::Profile {
                    name: "Test".into(),
                    screens: displays,
                    raw_range: None,
                }),
                ..Default::default()
            },
            config_path: std::path::PathBuf::from("unused-test-config"),
        };
        let ctx = egui::Context::default();
        canvas_frame(&ctx, &mut app, vec![]);
        let before = canvas_frame(&ctx, &mut app, vec![])[0];
        let after = canvas_frame(
            &ctx,
            &mut app,
            vec![
                egui::Event::PointerMoved(before.center()),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: Vec2::new(0.0, 80.0),
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        )[0];
        assert!(after.width() > before.width());
        let restored = canvas_frame(
            &ctx,
            &mut app,
            vec![egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: Vec2::new(0.0, -80.0),
                modifiers: egui::Modifiers::NONE,
            }],
        )[0];
        assert!((restored.width() - before.width()).abs() < 0.1);
        let screen = &app.state.current_profile.as_ref().unwrap().screens[0];
        assert_eq!(screen.scale, 1.0);
        assert_eq!((screen.pos_x, screen.pos_y), (0, 0));
    }

    #[test]
    fn styled_main_window_keeps_controls_visible_and_uses_connector_labels() {
        let ctx = egui::Context::default();
        crate::theme::apply(&ctx);
        let mut displays = screens();
        displays.truncate(2);
        set_mirror_target(&mut displays, 1, 0);
        let mut app = KanshiApp {
            state: crate::model::AppState {
                current_profile: Some(crate::model::Profile {
                    name: "Test".into(),
                    screens: displays,
                    raw_range: None,
                }),
                ..Default::default()
            },
            config_path: std::path::PathBuf::from("unused-test-config"),
        };
        for size in [Vec2::new(1200.0, 896.0), Vec2::new(720.0, 480.0)] {
            let mut output = None;
            for _ in 0..3 {
                output = Some(ctx.run(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                        ..Default::default()
                    },
                    |ctx| render_main_ui(&mut app, ctx),
                ));
            }
            let output = output.unwrap();
            let text = dialog_text(&output.shapes);
            let toggles: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|shape| {
                    if let egui::Shape::Rect(rect) = &shape.shape
                        && (rect.rect.width() - 52.0).abs() < 0.1
                        && (rect.rect.height() - 28.0).abs() < 0.1
                    {
                        Some(rect.rect)
                    } else {
                        None
                    }
                })
                .collect();
            assert_eq!(toggles.len(), 2);
            assert!(
                (toggles[0].right() - toggles[1].right()).abs() < 0.1,
                "Display toggles must share the same right edge"
            );
            let cards: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|shape| {
                    if let egui::Shape::Rect(rect) = &shape.shape
                        && rect.fill == crate::theme::CARD
                        && rect.rect.width() > 300.0
                        && rect.rect.height() > 200.0
                    {
                        Some(rect.rect)
                    } else {
                        None
                    }
                })
                .collect();
            for (toggle, card) in toggles.iter().zip(cards.iter()) {
                assert!((card.right() - toggle.right() - 14.0).abs() < 0.1);
            }
            for label in ["Apply", "Identify Screens", "Rescan", "100%"] {
                let rect = text.iter().find(|t| t.0.trim() == label).expect(label).1;
                assert!(
                    Rect::from_min_size(Pos2::ZERO, size).contains_rect(rect),
                    "{label} outside {size:?}: {rect:?}"
                );
            }
            assert!(text.iter().all(|t| !t.0.contains("||")));
            let resolution = text.iter().find(|t| t.0 == "Resolution").unwrap().1;
            let scale = text.iter().find(|t| t.0 == "Scale").unwrap().1;
            assert!(resolution.top() < scale.top());
        }
    }

    #[test]
    fn confirmation_details_show_connectors_and_mirror_direction_not_internal_keys() {
        let mut screens = screens();
        screens[2].enabled = false;
        set_mirror_target(&mut screens, 1, 0);
        let profile = crate::model::Profile {
            name: "Auto - internal||keys".into(),
            screens,
            raw_range: None,
        };
        let displays = confirmation_displays(&profile);
        assert_eq!(displays[0].heading, "DP-1");
        assert!(displays[0].details.contains("1920 × 1080"));
        assert_eq!(displays[1].heading, "DP-2 mirrors DP-1");
        assert!(displays[1].details.contains("Mirror · Fit to screen"));
        assert_eq!(displays[2].details, "Disabled");
        assert!(
            displays
                .iter()
                .all(|d| !d.heading.contains("||") && !d.details.contains("||"))
        );
    }

    #[test]
    fn countdown_gives_the_entire_last_second_before_reverting() {
        use std::time::Duration;
        assert_eq!(countdown_seconds(Duration::from_secs(10)), 10);
        assert_eq!(countdown_seconds(Duration::from_millis(3100)), 4);
        assert_eq!(countdown_seconds(Duration::from_millis(100)), 1);
        assert_eq!(countdown_seconds(Duration::ZERO), 0);
    }

    fn confirmation_frame(
        ctx: &egui::Context,
        app: &mut KanshiApp,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        confirmation_frame_size(ctx, app, events, Vec2::new(800.0, 800.0))
    }

    fn confirmation_frame_size(
        ctx: &egui::Context,
        app: &mut KanshiApp,
        events: Vec<egui::Event>,
        size: Vec2,
    ) -> egui::FullOutput {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                events,
                ..Default::default()
            },
            |ctx| render_confirmation_dialog(app, ctx),
        )
    }

    fn dialog_text(shapes: &[egui::epaint::ClippedShape]) -> Vec<(String, Rect, f32)> {
        fn collect(shape: &egui::Shape, texts: &mut Vec<(String, Rect, f32)>) {
            match shape {
                egui::Shape::Vec(shapes) => {
                    for shape in shapes {
                        collect(shape, texts);
                    }
                }
                egui::Shape::Text(text) => texts.push((
                    text.galley.job.text.clone(),
                    text.galley.rect.translate(text.pos.to_vec2()),
                    text.galley
                        .job
                        .sections
                        .iter()
                        .map(|s| s.format.font_id.size)
                        .fold(0.0, f32::max),
                )),
                _ => {}
            }
        }
        let mut texts = Vec::new();
        for shape in shapes {
            collect(&shape.shape, &mut texts);
        }
        texts
    }

    #[test]
    fn confirmation_is_centered_readable_and_keep_stops_the_timer() {
        let mut screens = screens();
        screens.truncate(2);
        set_mirror_target(&mut screens, 1, 0);
        let name = "Auto - Internal display identifiers||DP-1+DP-2".to_string();
        let mut app = KanshiApp {
            state: crate::model::AppState {
                current_profile: Some(crate::model::Profile {
                    name: name.clone(),
                    screens,
                    raw_range: None,
                }),
                current_profile_name: name.clone(),
                pending_confirmation: true,
                confirm_deadline: Some(Instant::now() + std::time::Duration::from_secs(10)),
                previous_config_contents: Some("previous".into()),
                status: format!("Applied profile '{name}' (confirming...)"),
                ..Default::default()
            },
            config_path: std::path::PathBuf::from("unused-test-config"),
        };
        let ctx = egui::Context::default();
        confirmation_frame(&ctx, &mut app, vec![]);
        let output = confirmation_frame(&ctx, &mut app, vec![]);
        let texts = dialog_text(&output.shapes);
        let heading = texts
            .iter()
            .find(|t| t.0 == "Keep these display settings?")
            .unwrap();
        assert!(heading.2 >= 24.0);
        assert!(
            (heading.1.center().x - 400.0).abs() < 3.0,
            "{:?}",
            heading.1
        );
        assert!(texts.iter().any(|t| t.0 == "DP-2"));
        assert!(texts.iter().any(|t| t.0 == "DP-1"));
        assert!(texts.iter().all(|t| !t.0.contains('←')));
        fn has_left_arrow(shape: &egui::Shape) -> bool {
            match shape {
                egui::Shape::LineSegment { points, .. } => {
                    points[0].x > points[1].x && (points[0].y - points[1].y).abs() < 0.1
                }
                egui::Shape::Vec(shapes) => shapes.iter().any(has_left_arrow),
                _ => false,
            }
        }
        assert!(
            output.shapes.iter().any(|s| has_left_arrow(&s.shape)),
            "Mirror direction must be painted as an arrow, not a font glyph"
        );
        assert!(
            texts
                .iter()
                .all(|t| !t.0.contains("Internal display identifiers"))
        );
        let keep = texts
            .iter()
            .find(|t| t.0 == "Keep settings")
            .unwrap()
            .1
            .center();
        assert!(
            keep.y - heading.1.center().y < 400.0,
            "Dialog should not contain a large empty area"
        );
        confirmation_frame(
            &ctx,
            &mut app,
            vec![egui::Event::PointerMoved(keep), pointer_button(keep, true)],
        );
        confirmation_frame(&ctx, &mut app, vec![pointer_button(keep, false)]);
        assert!(!app.state.pending_confirmation);
        assert!(app.state.confirm_deadline.is_none());
        assert!(app.state.previous_config_contents.is_none());
    }

    #[test]
    fn confirmation_buttons_are_fully_visible_without_scrolling_on_short_windows() {
        fn button_rects(
            shape: &egui::Shape,
            clip: Rect,
            point: Pos2,
            output: &mut Vec<(Rect, Rect)>,
        ) {
            match shape {
                egui::Shape::Rect(rect)
                    if rect.rect.contains(point) && (38.0..=45.0).contains(&rect.rect.height()) =>
                {
                    output.push((rect.rect, clip))
                }
                egui::Shape::Vec(shapes) => {
                    for shape in shapes {
                        button_rects(shape, clip, point, output);
                    }
                }
                _ => {}
            }
        }
        for size in [
            Vec2::new(600.0, 433.0),
            Vec2::new(480.0, 360.0),
            Vec2::new(320.0, 300.0),
        ] {
            for count in [2, 10] {
                let base = screens()[0].clone();
                let screens = (0..count)
                    .map(|i| {
                        let mut screen = base.clone();
                        screen.connector_name = format!("DP-{i}");
                        screen
                    })
                    .collect();
                let mut app = KanshiApp {
                    state: crate::model::AppState {
                        current_profile: Some(crate::model::Profile {
                            name: "Custom".into(),
                            screens,
                            raw_range: None,
                        }),
                        current_profile_name: "A very long custom profile name ".repeat(10),
                        pending_confirmation: true,
                        confirm_deadline: Some(Instant::now() + std::time::Duration::from_secs(10)),
                        confirmation_warning: Some("Long verification details ".repeat(50)),
                        ..Default::default()
                    },
                    config_path: std::path::PathBuf::from("unused-test-config"),
                };
                let ctx = egui::Context::default();
                confirmation_frame_size(&ctx, &mut app, vec![], size);
                let output = confirmation_frame_size(&ctx, &mut app, vec![], size);
                let texts = dialog_text(&output.shapes);
                let title = texts
                    .iter()
                    .find(|t| t.0.starts_with("Keep these"))
                    .unwrap();
                assert!(title.1.top() >= 0.0, "Dialog title must remain visible");
                for label in ["Keep settings", "Revert"] {
                    let point = texts.iter().find(|t| t.0 == label).expect(label).1.center();
                    let mut rectangles = Vec::new();
                    for shape in &output.shapes {
                        button_rects(&shape.shape, shape.clip_rect, point, &mut rectangles);
                    }
                    assert!(!rectangles.is_empty(), "Missing button {label}");
                    for (rect, clip) in rectangles {
                        assert!(
                            Rect::from_min_size(Pos2::ZERO, size).contains_rect(rect),
                            "{size:?}, {count} displays: {label} offscreen at {rect:?}"
                        );
                        assert!(
                            clip.contains_rect(rect),
                            "{size:?}, {count} displays: {label} clipped at {rect:?}, clip {clip:?}"
                        );
                    }
                }
            }
        }
    }

    fn canvas_frame(
        ctx: &egui::Context,
        app: &mut KanshiApp,
        events: Vec<egui::Event>,
    ) -> Vec<Rect> {
        let mut canvas = Rect::NOTHING;
        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1024.0, 768.0))),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    canvas = Rect::from_min_size(ui.cursor().min, ui.available_size());
                    render_canvas(app, ui, true);
                });
            },
        );
        fn monitor_rects(shape: &egui::Shape, rects: &mut Vec<Rect>) {
            match shape {
                egui::Shape::Rect(rect) if rect.rect.height() > 100.0 && rect.fill.a() == 230 => {
                    rects.push(rect.rect);
                }
                egui::Shape::Vec(shapes) => {
                    for shape in shapes {
                        monitor_rects(shape, rects);
                    }
                }
                _ => {}
            }
        }
        let mut rects = Vec::new();
        for shape in &output.shapes {
            monitor_rects(&shape.shape, &mut rects);
        }
        rects
    }

    fn pointer_button(pos: Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    #[test]
    fn actual_canvas_drag_and_drop_mirrors_and_detaches_thumbnail() {
        let mut screens = screens();
        screens.truncate(2);
        screens[1].pos_x = 2400;
        let mut app = KanshiApp {
            state: crate::model::AppState {
                current_profile: Some(crate::model::Profile {
                    name: "Test".into(),
                    screens,
                    raw_range: None,
                }),
                ..Default::default()
            },
            config_path: std::path::PathBuf::from("unused-test-config"),
        };
        let ctx = egui::Context::default();
        canvas_frame(&ctx, &mut app, vec![]);
        let rects = canvas_frame(&ctx, &mut app, vec![]);
        let source = rects[0];
        let destination = rects[1];
        canvas_frame(
            &ctx,
            &mut app,
            vec![
                egui::Event::PointerMoved(destination.center()),
                pointer_button(destination.center(), true),
            ],
        );
        canvas_frame(
            &ctx,
            &mut app,
            vec![egui::Event::PointerMoved(source.center())],
        );
        canvas_frame(&ctx, &mut app, vec![pointer_button(source.center(), false)]);
        assert!(app.state.current_profile.as_ref().unwrap().screens[1].mirror);
        assert!(app.state.drag_anchor_screen.is_none());

        // Warm the new miniature's hit-test rectangle, then pull it into free space.
        canvas_frame(&ctx, &mut app, vec![]);
        let rects = canvas_frame(&ctx, &mut app, vec![]);
        let badge = mirror_badge_layout(rects[0], 1).slots[0].center();
        let free = Pos2::new(80.0, 420.0);
        canvas_frame(
            &ctx,
            &mut app,
            vec![
                egui::Event::PointerMoved(badge),
                pointer_button(badge, true),
            ],
        );
        canvas_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(free)]);
        assert_eq!(app.state.drag_mirror_screen, Some(1));
        canvas_frame(&ctx, &mut app, vec![pointer_button(free, false)]);
        let profile = app.state.current_profile.as_ref().unwrap();
        assert!(!profile.screens[1].mirror);
        assert!(profile.screens[1].mirror_target.is_none());
        assert_eq!((profile.screens[0].pos_x, profile.screens[0].pos_y), (0, 0));
        assert!(app.state.drag_mirror_screen.is_none());
        assert!(
            !app.state.pending_confirmation,
            "Dragging must not apply the config"
        );
    }

    fn screens() -> Vec<ScreenConfig> {
        (0..3)
            .map(|i| ScreenConfig {
                id: "Identical display".into(),
                connector_name: format!("DP-{}", i + 1),
                enabled: true,
                selected_mode: OutputMode {
                    width: 1920,
                    height: 1080,
                    refresh_hz: 60.0,
                },
                available_modes: vec![],
                scale: 1.0,
                rotation: 0,
                pos_x: i * 1920,
                pos_y: 0,
                mirror: false,
                mirror_target: None,
            })
            .collect()
    }

    #[test]
    fn badges_match_composite_source_and_ignore_disabled_mirrors() {
        let mut screens = screens();
        set_mirror_target(&mut screens, 1, 0);
        assert_eq!(mirror_destinations(&screens, &screens[0]), vec![1]);
        assert!(mirror_destinations(&screens, &screens[2]).is_empty());
        screens[1].enabled = false;
        assert!(mirror_destinations(&screens, &screens[0]).is_empty());
    }

    #[test]
    fn badge_layout_keeps_text_and_thumbnails_separate_and_inside_source() {
        for width in [20.0, 64.0, 120.0, 230.0, 600.0] {
            for height in [20.0, 64.0, 144.0, 300.0] {
                for count in [1, 2, 10] {
                    let rect =
                        Rect::from_min_size(Pos2::new(100.0, 200.0), Vec2::new(width, height));
                    let layout = mirror_badge_layout(rect, count);
                    assert!(rect.contains_rect(layout.text_rect));
                    assert!(rect.contains_rect(layout.footer));
                    assert!(layout.text_rect.bottom() <= layout.footer.top());
                    assert!(layout.shown_destinations <= count);
                    for slot in &layout.slots {
                        assert!(layout.footer.contains_rect(*slot));
                        assert!(slot.width() > 0.0 && slot.height() > 0.0);
                        assert!(
                            (slot.center().y - layout.footer.center().y).abs() < 0.1,
                            "Mirror miniatures must be vertically centered in the footer"
                        );
                    }
                    for pair in layout.slots.windows(2) {
                        assert!(pair[0].right() < pair[1].left());
                    }
                }
            }
        }
    }

    #[test]
    fn mirror_miniature_has_the_same_side_padding_as_the_footer_label() {
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(365.0, 228.0));
        let layout = mirror_badge_layout(rect, 1);
        let miniature = layout.slots[0];
        assert!((layout.footer.right() - miniature.right() - 14.0).abs() < 0.1);
        assert!((miniature.center().y - layout.footer.center().y).abs() < 0.1);
    }

    #[test]
    fn overflow_badge_counts_hidden_destinations() {
        let layout =
            mirror_badge_layout(Rect::from_min_size(Pos2::ZERO, Vec2::new(230.0, 144.0)), 10);
        assert_eq!(layout.slots.len(), 3);
        assert_eq!(layout.shown_destinations, 2);
        assert_eq!(10 - layout.shown_destinations, 8);
    }

    #[test]
    fn dropping_on_another_monitor_sets_mirror_without_changing_source() {
        let mut screens = screens();
        let source_before = screens[0].clone();
        let rects = [
            Rect::from_min_size(Pos2::ZERO, Vec2::new(200.0, 120.0)),
            Rect::from_min_size(Pos2::new(250.0, 0.0), Vec2::new(200.0, 120.0)),
        ];
        let target = mirror_drop_target(&screens, &[0, 1], &rects, 1, rects[0].center()).unwrap();
        set_mirror_target(&mut screens, 1, target);
        assert!(screens[1].mirror);
        assert_eq!(
            screens[1].mirror_target,
            Some(screens[0].screen_identifier())
        );
        assert_eq!(screens[0].pos_x, source_before.pos_x);
        assert_eq!(screens[0].scale, source_before.scale);
        assert!(mirror_drop_target(&screens, &[0, 1], &rects, 0, rects[1].center()).is_none());
    }

    #[test]
    fn edge_arrangement_is_not_treated_as_mirror_drop() {
        let screens = screens();
        let rects = [Rect::from_min_size(Pos2::ZERO, Vec2::new(200.0, 120.0))];
        assert!(mirror_drop_target(&screens, &[0], &rects, 1, Pos2::new(2.0, 60.0)).is_none());
        assert!(mirror_drop_target(&screens, &[0], &rects, 0, rects[0].center()).is_none());
    }

    #[test]
    fn dragging_miniature_out_restores_independent_output_at_drop_position() {
        let mut screens = screens();
        set_mirror_target(&mut screens, 1, 0);
        let canvas = Rect::from_min_size(Pos2::new(10.0, 20.0), Vec2::new(1000.0, 800.0));
        let pointer = Pos2::new(600.0, 500.0);
        detach_mirror(
            &mut screens[1],
            pointer,
            canvas,
            -100,
            50,
            PIXELS_PER_MODE_PIXEL,
        );
        assert!(!screens[1].mirror);
        assert!(screens[1].mirror_target.is_none());
        let restored =
            screen_rect_from_config(&screens[1], canvas, -100, 50, PIXELS_PER_MODE_PIXEL);
        assert!(restored.center().distance(pointer) < 0.2);
        assert!(mirror_destinations(&screens, &screens[0]).is_empty());
    }

    #[test]
    fn miniature_can_switch_sources_without_creating_a_mirror_chain() {
        let mut screens = screens();
        set_mirror_target(&mut screens, 1, 0);
        set_mirror_target(&mut screens, 1, 2);
        assert!(mirror_destinations(&screens, &screens[0]).is_empty());
        assert_eq!(mirror_destinations(&screens, &screens[2]), vec![1]);
        let profile = crate::model::Profile {
            name: "Test".into(),
            screens,
            raw_range: None,
        };
        assert!(crate::mirror::validate(&profile).is_ok());
    }
}
