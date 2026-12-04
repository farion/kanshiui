mod app;
mod colors;
mod compositor;
mod hyprland;
mod kanshi_config;
mod kanshi_restart;
mod mirror;
mod model;
mod notify;
mod output_backend;
mod overlay;
mod overlay_app;
mod sway;
mod theme;
mod ui;

use app::KanshiApp;
use eframe::egui;
use egui::Color32;
use overlay_app::{IdentifyOverlayApp, OverlayPayload};

fn arg_value(args: &[String], key: &str) -> Option<String> {
    let mut i = 0usize;
    while i + 1 < args.len() {
        if args[i] == key {
            return Some(args[i + 1].clone());
        }
        i += 1;
    }
    None
}

fn parse_color_arg(value: Option<String>) -> Option<Color32> {
    let value = value?;
    let mut parts = value.split(',');
    let r = parts.next()?.parse::<u8>().ok()?;
    let g = parts.next()?.parse::<u8>().ok()?;
    let b = parts.next()?.parse::<u8>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some(Color32::from_rgb(r, g, b))
}

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--sync-mirrors") {
        let result = (|| -> anyhow::Result<()> {
            let config = arg_value(&args, "--config")
                .ok_or_else(|| anyhow::anyhow!("--config is required"))?;
            let profile = arg_value(&args, "--profile")
                .ok_or_else(|| anyhow::anyhow!("--profile is required"))?;
            crate::mirror::sync_from_config(std::path::Path::new(&config), &profile)
        })();
        if let Err(err) = result {
            eprintln!("kanshi: mirror setup failed: {err:#}");
            std::process::exit(1);
        }
        return Ok(());
    }
    if args.iter().any(|a| a == "--identify-overlay") {
        let x = arg_value(&args, "--x")
            .and_then(|v| v.parse::<f32>().ok())
            .unwrap_or(0.0);
        let y = arg_value(&args, "--y")
            .and_then(|v| v.parse::<f32>().ok())
            .unwrap_or(0.0);
        let display_name =
            arg_value(&args, "--display-name").unwrap_or_else(|| "Unknown Display".to_string());
        let payload = OverlayPayload {
            connector: arg_value(&args, "--connector").unwrap_or_else(|| "unknown".to_string()),
            color: parse_color_arg(arg_value(&args, "--color-rgb"))
                .unwrap_or_else(|| crate::colors::color_for_id(&display_name)),
            display_name,
            scale: arg_value(&args, "--scale").unwrap_or_else(|| "1".to_string()),
            mode: arg_value(&args, "--mode").unwrap_or_else(|| "unknown mode".to_string()),
            rotation: arg_value(&args, "--rotation")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0),
        };

        let options = eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_title(format!("Identify {}", payload.display_name))
                .with_inner_size([500.0, 180.0])
                .with_transparent(true)
                .with_decorations(false)
                .with_resizable(false)
                .with_always_on_top()
                .with_position(egui::pos2(x + 24.0, y + 24.0))
                .with_mouse_passthrough(true),
            ..Default::default()
        };

        return eframe::run_native(
            &format!("Identify {}", payload.display_name),
            options,
            Box::new(|cc| {
                theme::apply(&cc.egui_ctx);
                Ok(Box::new(IdentifyOverlayApp::new(payload)))
            }),
        );
    }

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_app_id(crate::mirror::UI_APP_ID)
            .with_inner_size([1200.0, 896.0])
            .with_min_inner_size([720.0, 480.0]),
        ..Default::default()
    };
    eframe::run_native(
        "KanshiUI",
        options,
        Box::new(|cc| {
            theme::apply(&cc.egui_ctx);
            Ok(Box::new(KanshiApp::new()))
        }),
    )
}
