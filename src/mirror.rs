use std::fs::{self, OpenOptions};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

use crate::model::{Profile, RuntimeOutput, ScreenConfig};

const WINDOW_TITLE: &str = "KanshiUI Mirror";
pub const UI_APP_ID: &str = "de.kanshiui.KanshiUI";

#[derive(Debug)]
struct SwayWindow {
    id: i64,
    pid: i32,
    output: String,
    focused: bool,
    is_ui: bool,
    fullscreen: bool,
}

fn sway_windows(tree: &swayipc::Node) -> Vec<SwayWindow> {
    fn visit(node: &swayipc::Node, output: Option<&str>, windows: &mut Vec<SwayWindow>) {
        let output = if node.node_type == swayipc::NodeType::Output {
            node.name.as_deref()
        } else {
            output
        };
        if let Some(pid) = node.pid
            && let Some(output) = output
        {
            windows.push(SwayWindow {
                id: node.id,
                pid,
                output: output.to_string(),
                focused: node.focused,
                is_ui: node.app_id.as_deref() == Some(UI_APP_ID)
                    || node.name.as_deref() == Some("KanshiUI"),
                fullscreen: node.fullscreen_mode == Some(1),
            });
        }
        for child in node.nodes.iter().chain(&node.floating_nodes) {
            visit(child, output, windows);
        }
    }
    let mut windows = Vec::new();
    visit(tree, None, &mut windows);
    windows
}

#[derive(Debug, PartialEq, Eq)]
enum SwayFocus {
    Window(i64),
    Output(String),
}

fn sway_focus_plan(windows: &[SwayWindow], requests: &[MirrorRequest]) -> Option<SwayFocus> {
    let focused = windows.iter().find(|window| window.focused)?;
    if let Some(request) = requests.iter().find(|r| r.destination == focused.output)
        && !focused.is_ui
    {
        // Never restore another application's focus on a mirror destination:
        // that can disable fullscreen. Do not move unrelated applications.
        return Some(SwayFocus::Output(request.source.clone()));
    }
    Some(SwayFocus::Window(focused.id))
}

fn sway_quote(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

fn sway_command(connection: &mut swayipc::Connection, command: &str) -> Result<()> {
    for result in connection
        .run_command(command)
        .with_context(|| format!("failed to send Sway command: {command}"))?
    {
        result.with_context(|| format!("Sway rejected command: {command}"))?;
    }
    Ok(())
}

fn prepare_sway_windows(
    connection: &mut swayipc::Connection,
    requests: &[MirrorRequest],
) -> Result<Option<SwayFocus>> {
    let windows = sway_windows(&connection.get_tree()?);
    let focus = sway_focus_plan(&windows, requests);
    for window in windows.iter().filter(|w| w.is_ui) {
        if let Some(request) = requests.iter().find(|r| r.destination == window.output) {
            // Move only KanshiUI, not the entire workspace. Its confirmation
            // dialog must remain accessible without covering the mirror.
            sway_command(
                connection,
                &format!(
                    "[con_id={}] move container to output {}",
                    window.id,
                    sway_quote(&request.source),
                ),
            )?;
        }
    }
    Ok(focus)
}

fn sway_mirrors_ready(windows: &[SwayWindow], mirrors: &[(u32, &MirrorRequest)]) -> bool {
    mirrors.iter().all(|(pid, request)| {
        windows
            .iter()
            .any(|w| w.pid == *pid as i32 && w.output == request.destination && w.fullscreen)
    })
}

fn ensure_sway_fullscreen(
    connection: &mut swayipc::Connection,
    mirrors: &[(u32, &MirrorRequest)],
) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let windows = sway_windows(&connection.get_tree()?);
        if sway_mirrors_ready(&windows, mirrors) {
            return Ok(());
        }
        for (pid, request) in mirrors {
            if let Some(window) = windows.iter().find(|w| w.pid == *pid as i32)
                && (window.output != request.destination || !window.fullscreen)
            {
                sway_command(
                    connection,
                    &format!(
                        "[con_id={}] move container to output {}, fullscreen enable",
                        window.id,
                        sway_quote(&request.destination),
                    ),
                )?;
            }
        }
        if Instant::now() >= deadline {
            bail!("Mirror windows did not become fullscreen on their destination outputs");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct MirrorRequest {
    pub source: String,
    pub destination: String,
}

pub fn validate(profile: &Profile) -> Result<()> {
    for screen in &profile.screens {
        if !screen.scale.is_finite() || screen.scale <= 0.0 {
            bail!("Invalid scale for {}", screen.connector_name);
        }
        if !screen.enabled || !screen.mirror {
            continue;
        }
        let target = profile
            .screens
            .iter()
            .find(|target| {
                Some(target.screen_identifier()).as_ref() == screen.mirror_target.as_ref()
            })
            .with_context(|| format!("No mirror source for {}", screen.connector_name))?;
        if !target.enabled
            || target.mirror
            || target.screen_identifier() == screen.screen_identifier()
        {
            bail!(
                "Mirror source for {} must be enabled and must not itself be mirrored",
                screen.connector_name
            );
        }
    }
    Ok(())
}

fn logical_size(screen: &ScreenConfig) -> (f64, f64) {
    let (width, height) = if screen.rotation % 180 == 0 {
        (screen.selected_mode.width, screen.selected_mode.height)
    } else {
        (screen.selected_mode.height, screen.selected_mode.width)
    };
    (width as f64 / screen.scale, height as f64 / screen.scale)
}

/// Keep all ordinary outputs unchanged. Allocate separate space for mirror
/// windows, so layer surfaces (e.g. Waybar) cannot overlap the source output.
pub fn output_layout(profile: &Profile) -> Profile {
    let mut layout = profile.clone();
    let mut right = profile
        .screens
        .iter()
        .filter(|s| s.enabled && !s.mirror)
        .map(|s| s.pos_x as f64 + logical_size(s).0.ceil())
        .fold(f64::NEG_INFINITY, f64::max);
    if !right.is_finite() {
        right = 0.0;
    }
    for screen in layout.screens.iter_mut().filter(|s| s.enabled && s.mirror) {
        let y = profile
            .screens
            .iter()
            .find(|s| Some(s.screen_identifier()).as_ref() == screen.mirror_target.as_ref())
            .map_or(0, |s| s.pos_y);
        screen.pos_x = (right + 40.0) as i32;
        screen.pos_y = y;
        right = screen.pos_x as f64 + logical_size(screen).0.ceil();
    }
    layout
}

fn resolve_output<'a>(screen: &ScreenConfig, outputs: &'a [RuntimeOutput]) -> Result<&'a str> {
    // EDID selectors survive connector renumbering. When an EDID is duplicated,
    // use the connector, just like the generated kanshi configuration does.
    let by_id: Vec<_> = outputs
        .iter()
        .filter(|o| o.display_id() == screen.id)
        .collect();
    let output = if by_id.len() == 1 {
        Some(by_id[0])
    } else if by_id.is_empty() && screen.id == screen.connector_name {
        outputs
            .iter()
            .find(|o| o.connector_name == screen.connector_name)
    } else {
        by_id
            .into_iter()
            .find(|o| o.connector_name == screen.connector_name)
    }
    .with_context(|| format!("Mirror output {} is not connected", screen.connector_name))?;
    if !output.active {
        bail!("Mirror output {} is disabled", output.connector_name);
    }
    Ok(&output.connector_name)
}

pub fn requests(profile: &Profile, outputs: &[RuntimeOutput]) -> Result<Vec<MirrorRequest>> {
    validate(profile)?;
    profile
        .screens
        .iter()
        .filter(|s| s.enabled && s.mirror)
        .map(|screen| {
            let source = profile
                .screens
                .iter()
                .find(|s| Some(s.screen_identifier()).as_ref() == screen.mirror_target.as_ref())
                .context("missing mirror source")?;
            let source = resolve_output(source, outputs)?.to_string();
            let destination = resolve_output(screen, outputs)?.to_string();
            if source == destination {
                bail!("Mirror source and destination resolve to the same output: {source}");
            }
            Ok(MirrorRequest {
                source,
                destination,
            })
        })
        .collect()
}

fn arguments(request: &MirrorRequest) -> Vec<String> {
    vec![
        "--title".into(),
        WINDOW_TITLE.into(),
        "--scaling".into(),
        "fit".into(),
        "--fullscreen-output".into(),
        request.destination.clone(),
        request.source.clone(),
    ]
}

pub fn preflight(profile: &Profile) -> Result<()> {
    preflight_program(profile, Path::new("wl-mirror"))
}

fn preflight_program(profile: &Profile, program: &Path) -> Result<()> {
    validate(profile)?;
    if profile.screens.iter().any(|s| s.enabled && s.mirror) {
        let output = Command::new(program).arg("--help").output().context(
            "Mirroring requires wl-mirror. Install it first: sudo apt install wl-mirror",
        )?;
        let help = String::from_utf8_lossy(&output.stdout);
        if !output.status.success()
            || !["--fullscreen-output", "--scaling", "--title"]
                .iter()
                .all(|flag| help.contains(flag))
        {
            bail!(
                "wl-mirror does not support the required fullscreen/scaling options; please update it"
            );
        }
    }
    Ok(())
}

pub fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

/// scfg consumes quotes and kanshi re-escapes whitespace, but not shell control
/// operators such as ||. Transport the complete shell script as octal bytes.
/// The first shell only runs a fixed printf pipeline; the second shell receives
/// the original, properly shell-quoted command. No external decoder is needed.
pub fn config_exec(command: &str) -> String {
    let encoded: String = command
        .as_bytes()
        .iter()
        .map(|b| format!("\\\\{b:03o}"))
        .collect();
    format!("  exec printf \"{encoded}\" | sh\n")
}

pub fn config_hook(executable: &Path, config: &Path, profile: &str) -> String {
    config_exec(&format!(
        "exec {} --sync-mirrors --config {} --profile {}",
        shell_quote(&executable.to_string_lossy()),
        shell_quote(&config.to_string_lossy()),
        shell_quote(profile),
    ))
}

fn managed_instances() -> Result<Vec<(u32, Vec<String>)>> {
    let uid = fs::metadata("/proc/self")?.uid();
    let wayland = std::env::var("WAYLAND_DISPLAY").context("WAYLAND_DISPLAY is missing")?;
    let expected_display = format!("WAYLAND_DISPLAY={wayland}");
    let runtime = std::env::var("XDG_RUNTIME_DIR").context("XDG_RUNTIME_DIR is missing")?;
    let expected_runtime = format!("XDG_RUNTIME_DIR={runtime}");
    let mut found = Vec::new();
    for entry in fs::read_dir("/proc")? {
        let entry = entry?;
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        let path = entry.path();
        if !fs::metadata(&path).is_ok_and(|m| m.uid() == uid)
            || !fs::read_to_string(path.join("comm")).is_ok_and(|s| s.trim() == "wl-mirror")
        {
            continue;
        }
        let Ok(bytes) = fs::read(path.join("cmdline")) else {
            continue;
        };
        let args: Vec<_> = bytes
            .split(|b| *b == 0)
            .filter(|s| !s.is_empty())
            .map(|s| String::from_utf8_lossy(s).into_owned())
            .collect();
        let own_title = args
            .windows(2)
            .any(|p| p[0] == "--title" && p[1] == WINDOW_TITLE);
        let same_display = fs::read(path.join("environ")).is_ok_and(|env| {
            env.split(|b| *b == 0)
                .any(|s| s == expected_display.as_bytes())
                && env
                    .split(|b| *b == 0)
                    .any(|s| s == expected_runtime.as_bytes())
        });
        if own_title && same_display {
            found.push((pid, args));
        }
    }
    Ok(found)
}

pub fn stop_managed() -> Result<()> {
    for (pid, _) in managed_instances()? {
        let status = Command::new("kill")
            .args(["-TERM", &pid.to_string()])
            .status()?;
        if !status.success() && managed_instances()?.iter().any(|(p, _)| *p == pid) {
            bail!("Could not stop KanshiUI mirror process {pid}");
        }
    }
    let deadline = Instant::now() + Duration::from_secs(2);
    while !managed_instances()?.is_empty() {
        if Instant::now() >= deadline {
            bail!("Previous KanshiUI mirror windows did not exit");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

/// Called by kanshi after applying every newly saved profile, including normal
/// profiles. The headless helper supervises windows independently of the UI.
pub fn sync_from_config(config: &Path, name: &str) -> Result<()> {
    let runtime = dirs::runtime_dir().context("XDG_RUNTIME_DIR is missing")?;
    let mut hash = DefaultHasher::new();
    std::env::var_os("WAYLAND_DISPLAY").hash(&mut hash);
    let basename = format!("kanshiui-mirrors-{:x}", hash.finish());
    let generation_path = runtime.join(format!("{basename}.generation"));
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(runtime.join(format!("{basename}.lock")))?;
    lock.lock().context("failed to lock mirror controller")?;
    let (_, profiles) = crate::kanshi_config::load_profiles(config)?;
    let profile = profiles
        .iter()
        .find(|p| p.name == name)
        .with_context(|| format!("Mirror profile '{name}' no longer exists"))?;
    preflight(profile)?;
    let outputs = crate::output_backend::rescan_outputs()?;
    let desired = requests(profile, &outputs)?;
    // Let a previous controller retire its own child handles. The short-lived
    // file lock serializes setup, not the whole lifetime of a mirror profile.
    let generation = std::process::id().to_string();
    fs::write(&generation_path, &generation)?;
    stop_managed()?;
    let mut sway = if !desired.is_empty()
        && crate::compositor::detect_compositor() != crate::compositor::Compositor::Hyprland
    {
        Some(swayipc::Connection::new().context("failed to connect to Sway for mirror placement")?)
    } else {
        None
    };
    let focus = match &mut sway {
        Some(connection) => prepare_sway_windows(connection, &desired)?,
        None => None,
    };
    let mut children: Vec<Child> = Vec::new();
    let result = (|| -> Result<()> {
        for request in &desired {
            eprintln!(
                "kanshi: mirroring {} onto {} (fit)",
                request.source, request.destination
            );
            children.push(
                Command::new("wl-mirror")
                    .args(arguments(request))
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::inherit())
                    .spawn()
                    .context("failed to start wl-mirror")?,
            );
        }
        if !children.is_empty() {
            std::thread::sleep(Duration::from_millis(400));
        }
        for child in &mut children {
            if let Some(status) = child.try_wait()? {
                bail!(
                    "wl-mirror exited ({status}); check capture protocol support and kanshi logs"
                );
            }
        }
        if let Some(connection) = &mut sway {
            let mirrors: Vec<_> = children
                .iter()
                .zip(&desired)
                .map(|(child, request)| (child.id(), request))
                .collect();
            ensure_sway_fullscreen(connection, &mirrors)?;
            match focus {
                Some(SwayFocus::Window(id)) => {
                    sway_command(connection, &format!("[con_id={id}] focus"))?
                }
                Some(SwayFocus::Output(ref output)) => {
                    sway_command(connection, &format!("focus output {}", sway_quote(output)))?
                }
                None => {}
            }
            // Check the mirror node itself, after restoring safe focus.
            ensure_sway_fullscreen(connection, &mirrors)?;
        }
        Ok(())
    })();
    if result.is_err() {
        for child in &mut children {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
    drop(lock);
    result?;
    if children.is_empty() {
        return Ok(());
    }

    // A disconnected destination can cause a compositor to move the fullscreen
    // mirror onto the source. Stop it instead of creating a recursive capture.
    let monitoring = (|| -> Result<()> {
        loop {
            if fs::read_to_string(&generation_path).ok().as_deref() != Some(&generation) {
                return Ok(());
            }
            if children
                .iter_mut()
                .any(|child| !matches!(child.try_wait(), Ok(None)))
            {
                bail!("A wl-mirror window exited; stopping this mirror profile");
            }
            let outputs = crate::output_backend::rescan_outputs()?;
            if requests(profile, &outputs).ok().as_ref() != Some(&desired) {
                eprintln!("kanshi: mirror outputs changed/disconnected; stopping mirror windows");
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    })();
    for child in &mut children {
        let _ = child.kill();
        let _ = child.wait();
    }
    monitoring
}

pub fn verify_running(profile: &Profile) -> Result<()> {
    let outputs = crate::output_backend::rescan_outputs()?;
    let desired = requests(profile, &outputs)?;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let running = managed_instances()?;
        let processes_ready = running.len() == desired.len()
            && desired.iter().all(|request| {
                let expected = arguments(request);
                running
                    .iter()
                    .any(|(_, args)| args.get(1..) == Some(expected.as_slice()))
            });
        let fullscreen_ready = if processes_ready
            && !desired.is_empty()
            && crate::compositor::detect_compositor() != crate::compositor::Compositor::Hyprland
        {
            let windows = sway_windows(&swayipc::Connection::new()?.get_tree()?);
            let mirrors: Vec<_> = desired
                .iter()
                .filter_map(|request| {
                    let expected = arguments(request);
                    running
                        .iter()
                        .find(|(_, args)| args.get(1..) == Some(expected.as_slice()))
                        .map(|(pid, _)| (*pid, request))
                })
                .collect();
            sway_mirrors_ready(&windows, &mirrors)
        } else {
            processes_ready
        };
        if processes_ready && fullscreen_ready {
            return Ok(());
        }
        if Instant::now() >= deadline {
            bail!(
                "Mirror windows did not start correctly. Check journalctl --user -u kanshi.service"
            );
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::OutputMode;
    use std::os::unix::fs::PermissionsExt;

    struct TestProcess(Child);

    impl Drop for TestProcess {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn headless_sway(outputs: u32) -> (tempfile::TempDir, TestProcess, std::ffi::OsString) {
        use std::os::unix::fs::FileTypeExt;
        let directory = tempfile::tempdir().unwrap();
        fs::set_permissions(directory.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let sway_config = directory.path().join("sway.conf");
        let output_config: String = (1..=outputs)
            .map(|n| format!("output HEADLESS-{n} mode 1280x720\n"))
            .collect();
        fs::write(&sway_config, output_config).unwrap();
        let log_path = directory.path().join("sway.log");
        let mut sway = TestProcess(
            Command::new("sway")
                .args(["--unsupported-gpu", "--config"])
                .arg(&sway_config)
                .env("XDG_RUNTIME_DIR", directory.path())
                .env("WLR_BACKENDS", "headless")
                .env("WLR_RENDERER", "pixman")
                .env("WLR_HEADLESS_OUTPUTS", outputs.to_string())
                .env_remove("WAYLAND_DISPLAY")
                .env_remove("SWAYSOCK")
                .env_remove("I3SOCK")
                .env_remove("DISPLAY")
                .env_remove("DBUS_SESSION_BUS_ADDRESS")
                .stdout(Stdio::null())
                .stderr(fs::File::create(&log_path).unwrap())
                .spawn()
                .expect("sway must be installed"),
        );
        let deadline = Instant::now() + Duration::from_secs(8);
        let display = loop {
            let socket = fs::read_dir(directory.path())
                .unwrap()
                .filter_map(|e| e.ok())
                .find(|e| {
                    e.file_name().to_string_lossy().starts_with("wayland-")
                        && e.file_type().is_ok_and(|t| t.is_socket())
                });
            if let Some(socket) = socket {
                break socket.file_name();
            }
            assert!(
                sway.0.try_wait().unwrap().is_none() && Instant::now() < deadline,
                "Headless sway failed: {}",
                fs::read_to_string(&log_path).unwrap()
            );
            std::thread::sleep(Duration::from_millis(50));
        };
        (directory, sway, display)
    }

    #[test]
    #[ignore = "requires installed sway and kanshi; runs on an isolated headless compositor"]
    fn kanshi_exec_preserves_arguments_through_real_parser() {
        let (directory, _sway, display) = headless_sway(1);
        let probe = directory.path().join("argument probe");
        let captured = directory.path().join("captured-args");
        fs::write(
            &probe,
            "#!/bin/sh\nprintf '%s\\0' \"$@\" > \"$KANSHIUI_TEST_ARGS\"\n",
        )
        .unwrap();
        fs::set_permissions(&probe, fs::Permissions::from_mode(0o700)).unwrap();
        let config = directory.path().join("config 'quote' $dollar || test");
        let name = "Auto - Samsung Display Corp. 0x4202 Unknown||eDP-1+Samsung Electric Company SAMSUNG H1AK500000||DVI-I-3 'quote' \"double\" $HOME ; false";
        fs::write(
            &config,
            format!(
                "profile \"Integration\" {{\n  output HEADLESS-1 enable\n{}}}\n",
                config_hook(&probe, &config, name)
            ),
        )
        .unwrap();
        let kanshi_log = directory.path().join("kanshi.log");
        let mut kanshi = TestProcess(
            Command::new("kanshi")
                .arg("--config")
                .arg(&config)
                .env("XDG_RUNTIME_DIR", directory.path())
                .env("WAYLAND_DISPLAY", display)
                .env("KANSHIUI_TEST_ARGS", &captured)
                .stdout(Stdio::null())
                .stderr(fs::File::create(&kanshi_log).unwrap())
                .spawn()
                .expect("kanshi must be installed"),
        );
        let deadline = Instant::now() + Duration::from_secs(5);
        let expected = [
            "--sync-mirrors",
            "--config",
            config.to_str().unwrap(),
            "--profile",
            name,
        ];
        let mut expected_bytes = Vec::new();
        for arg in expected {
            expected_bytes.extend_from_slice(arg.as_bytes());
            expected_bytes.push(0);
        }
        loop {
            if fs::read(&captured).ok().as_deref() == Some(expected_bytes.as_slice()) {
                break;
            }
            assert!(
                kanshi.0.try_wait().unwrap().is_none() && Instant::now() < deadline,
                "Arguments were changed by kanshi: {:?}\n{}",
                fs::read(&captured).ok(),
                fs::read_to_string(&kanshi_log).unwrap()
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    #[ignore = "requires sway, kanshi, wl-mirror and KANSHIUI_TEST_BINARY pointing to a built app"]
    fn real_wl_mirror_starts_via_kanshi_on_isolated_outputs() {
        real_mirror_case(false);
    }

    #[test]
    #[ignore = "requires sway, kanshi, wl-mirror and KANSHIUI_TEST_BINARY pointing to a built app"]
    fn mirror_stays_fullscreen_when_ui_started_on_destination() {
        real_mirror_case(true);
    }

    fn test_tree(socket: &Path) -> swayipc::Node {
        let output = Command::new("swaymsg")
            .arg("-s")
            .arg(socket)
            .args(["-t", "get_tree", "-r"])
            .output()
            .unwrap();
        assert!(output.status.success());
        serde_json::from_slice(&output.stdout).unwrap()
    }

    fn real_mirror_case(ui_on_destination: bool) {
        let binary = std::env::var_os("KANSHIUI_TEST_BINARY")
            .expect("set KANSHIUI_TEST_BINARY to a built KanshiUI executable");
        let (directory, _sway, display) = headless_sway(2);
        let socket = fs::read_dir(directory.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .find(|e| e.file_name().to_string_lossy().starts_with("sway-ipc."))
            .expect("headless IPC socket")
            .path();
        let ui_window = ui_on_destination.then(|| {
            // A real Wayland window with the legacy UI title exercises the
            // exact focus/placement case without launching the whole editor.
            let mut window = TestProcess(
                Command::new("wl-mirror")
                    .args(["--title", "KanshiUI", "--no-fullscreen", "HEADLESS-1"])
                    .env("XDG_RUNTIME_DIR", directory.path())
                    .env("WAYLAND_DISPLAY", &display)
                    .env("SWAYSOCK", &socket)
                    .env("I3SOCK", &socket)
                    .env("LIBGL_ALWAYS_SOFTWARE", "1")
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .unwrap(),
            );
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                if sway_windows(&test_tree(&socket))
                    .iter()
                    .any(|w| w.pid == window.0.id() as i32)
                {
                    break;
                }
                assert!(
                    window.0.try_wait().unwrap().is_none() && Instant::now() < deadline,
                    "Test UI window did not appear"
                );
                std::thread::sleep(Duration::from_millis(50));
            }
            let command = format!(
                "[pid={}] move container to output HEADLESS-2, focus",
                window.0.id()
            );
            let result = Command::new("swaymsg")
                .arg("-s")
                .arg(&socket)
                .arg(command)
                .output()
                .unwrap();
            assert!(result.status.success());
            let windows = sway_windows(&test_tree(&socket));
            let ui = windows
                .iter()
                .find(|w| w.pid == window.0.id() as i32)
                .unwrap();
            assert_eq!(ui.output, "HEADLESS-2");
            assert!(ui.focused);
            window
        });
        let config = directory.path().join("mirror config");
        let mut profile = profile();
        profile.name = "Auto - Test||HEADLESS-1+External||HEADLESS-2".into();
        for (index, screen) in profile.screens.iter_mut().enumerate() {
            screen.connector_name = format!("HEADLESS-{}", index + 1);
            screen.id = screen.connector_name.clone();
            screen.selected_mode = OutputMode {
                width: 1280,
                height: 720,
                refresh_hz: 60.0,
            };
            screen.scale = 1.0;
            screen.pos_x = 0;
            screen.pos_y = 0;
        }
        profile.screens[1].mirror_target = Some(profile.screens[0].screen_identifier());
        let original_hook = config_hook(
            &std::env::current_exe().unwrap(),
            &crate::kanshi_config::kanshi_config_path().unwrap(),
            &profile.name,
        );
        let helper_hook = config_hook(Path::new(&binary), &config, &profile.name);
        let generated = crate::kanshi_config::generate_profile(&profile);
        assert!(generated.contains(&original_hook));
        let generated = generated
            .replace(&original_hook, &helper_hook)
            .replace(
                &config_exec(&format!("notify-send {}", shell_quote(&profile.name))),
                "",
            )
            // Headless wlroots outputs have custom modes, not an advertised
            // mode list. Keep the 1280x720 mode set by the isolated sway config.
            .replace(" mode 1280x720@60Hz", "");
        fs::write(&config, generated).unwrap();
        let log = directory.path().join("kanshi.log");
        let mut kanshi = TestProcess(
            Command::new("kanshi")
                .arg("--config")
                .arg(&config)
                .env("XDG_RUNTIME_DIR", directory.path())
                .env("WAYLAND_DISPLAY", &display)
                .env("SWAYSOCK", &socket)
                .env("I3SOCK", &socket)
                .env("XDG_CURRENT_DESKTOP", "sway")
                .env_remove("HYPRLAND_INSTANCE_SIGNATURE")
                .env_remove("DBUS_SESSION_BUS_ADDRESS")
                .env("LIBGL_ALWAYS_SOFTWARE", "1")
                .stdout(Stdio::null())
                .stderr(fs::File::create(&log).unwrap())
                .spawn()
                .unwrap(),
        );
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            let tree = test_tree(&socket);
            let windows = sway_windows(&tree);
            let mirror_fullscreen = windows
                .iter()
                .any(|w| !w.is_ui && w.output == "HEADLESS-2" && w.fullscreen);
            if mirror_fullscreen {
                // Verify it stays alive beyond the controller's initial checks.
                std::thread::sleep(Duration::from_secs(1));
                let windows = sway_windows(&test_tree(&socket));
                assert!(
                    windows
                        .iter()
                        .any(|w| !w.is_ui && w.output == "HEADLESS-2" && w.fullscreen),
                    "Mirror lost fullscreen after restoring focus"
                );
                if let Some(window) = &ui_window {
                    let ui = windows
                        .iter()
                        .find(|w| w.pid == window.0.id() as i32)
                        .unwrap();
                    assert_eq!(ui.output, "HEADLESS-1", "UI must move to the source");
                    assert!(ui.focused, "Confirmation must remain accessible");
                }
                let log_contents = fs::read_to_string(&log).unwrap();
                assert!(log_contents.contains("mirroring HEADLESS-1 onto HEADLESS-2 (fit)"));
                assert!(
                    !log_contents.contains("mirror setup failed"),
                    "{log_contents}"
                );
                break;
            }
            assert!(
                kanshi.0.try_wait().unwrap().is_none() && Instant::now() < deadline,
                "No fullscreen mirror appeared: {}",
                fs::read_to_string(&log).unwrap()
            );
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn profile() -> Profile {
        let screen = ScreenConfig {
            id: "Laptop".into(),
            connector_name: "eDP-1".into(),
            enabled: true,
            selected_mode: OutputMode {
                width: 3840,
                height: 2400,
                refresh_hz: 120.0,
            },
            available_modes: vec![],
            scale: 2.0,
            pos_x: -1920,
            pos_y: 100,
            mirror: false,
            mirror_target: None,
            rotation: 0,
        };
        let mut destination = screen.clone();
        destination.id = "External".into();
        destination.connector_name = "HDMI-A-1".into();
        destination.mirror = true;
        destination.mirror_target = Some(screen.screen_identifier());
        Profile {
            name: "Test".into(),
            screens: vec![screen, destination],
            raw_range: None,
        }
    }

    #[test]
    fn restoring_focus_never_targets_an_unmoved_window_on_mirror_destination() {
        let mut window = SwayWindow {
            id: 42,
            pid: 123,
            output: "HDMI-A-1".into(),
            focused: true,
            is_ui: false,
            fullscreen: false,
        };
        let requests = [MirrorRequest {
            source: "eDP-1".into(),
            destination: "HDMI-A-1".into(),
        }];
        assert_eq!(
            sway_focus_plan(std::slice::from_ref(&window), &requests),
            Some(SwayFocus::Output("eDP-1".into()))
        );
        window.is_ui = true;
        // KanshiUI is moved before focus restoration, so retaining its ID is safe.
        assert_eq!(
            sway_focus_plan(std::slice::from_ref(&window), &requests),
            Some(SwayFocus::Window(42))
        );
        window.is_ui = false;
        window.output = "eDP-1".into();
        assert_eq!(
            sway_focus_plan(&[window], &requests),
            Some(SwayFocus::Window(42))
        );
    }

    #[test]
    fn fullscreen_readiness_checks_window_not_workspace_and_correct_output() {
        let request = MirrorRequest {
            source: "eDP-1".into(),
            destination: "HDMI-A-1".into(),
        };
        let mirrors = [(123, &request)];
        let mut window = SwayWindow {
            id: 42,
            pid: 123,
            output: "HDMI-A-1".into(),
            focused: false,
            is_ui: false,
            fullscreen: false,
        };
        assert!(!sway_mirrors_ready(std::slice::from_ref(&window), &mirrors));
        window.fullscreen = true;
        assert!(sway_mirrors_ready(std::slice::from_ref(&window), &mirrors));
        window.output = "eDP-1".into();
        assert!(!sway_mirrors_ready(&[window], &mirrors));
    }

    #[test]
    fn uses_real_fit_fullscreen_on_destination_and_captures_source() {
        let args = arguments(&MirrorRequest {
            source: "eDP-1".into(),
            destination: "HDMI-A-1".into(),
        });
        assert_eq!(
            args,
            [
                "--title",
                "KanshiUI Mirror",
                "--scaling",
                "fit",
                "--fullscreen-output",
                "HDMI-A-1",
                "eDP-1",
            ]
        );
    }

    #[test]
    fn rejects_missing_self_disabled_and_recursive_sources() {
        assert!(validate(&profile()).is_ok());
        let mut missing = profile();
        missing.screens[1].mirror_target = Some("missing".into());
        assert!(validate(&missing).is_err());
        let mut self_mirror = profile();
        self_mirror.screens[1].mirror_target = Some(self_mirror.screens[1].screen_identifier());
        assert!(validate(&self_mirror).is_err());
        let mut disabled = profile();
        disabled.screens[0].enabled = false;
        assert!(validate(&disabled).is_err());
        let mut recursive = profile();
        recursive.screens[0].mirror = true;
        recursive.screens[0].mirror_target = Some(recursive.screens[1].screen_identifier());
        assert!(validate(&recursive).is_err());
    }

    #[test]
    fn multiple_mirrors_do_not_overlap_any_desktop_output() {
        let mut profile = profile();
        let mut ordinary = profile.screens[0].clone();
        ordinary.id = "Desktop".into();
        ordinary.connector_name = "DP-1".into();
        ordinary.pos_x = 0;
        ordinary.scale = 1.0;
        ordinary.rotation = 90;
        profile.screens.push(ordinary.clone());
        let mut other_mirror = profile.screens[1].clone();
        other_mirror.id = "Projector".into();
        other_mirror.connector_name = "DP-2".into();
        profile.screens.push(other_mirror);
        let layout = output_layout(&profile);
        assert_eq!(layout.screens[0].pos_x, -1920);
        assert_eq!(layout.screens[2].pos_x, ordinary.pos_x);
        assert!(layout.screens[1].pos_x >= 2400);
        assert!(
            layout.screens[3].pos_x as f64
                >= layout.screens[1].pos_x as f64 + logical_size(&layout.screens[1]).0
        );
    }

    #[test]
    fn helper_hook_quotes_paths_and_profile_without_shell_expansion() {
        let value = "/tmp/config a 'quote' $HOME; echo oops";
        let result = Command::new("sh")
            .args(["-c", &format!("printf '%s' {}", shell_quote(value))])
            .output()
            .unwrap();
        assert!(result.status.success());
        assert_eq!(result.stdout, value.as_bytes());
        let hook = config_hook(
            Path::new("/app path/KanshiUI"),
            Path::new(value),
            "Desk's screen",
        );
        assert_eq!(
            hook,
            config_exec(&format!(
                "exec {} --sync-mirrors --config {} --profile {}",
                shell_quote("/app path/KanshiUI"),
                shell_quote(value),
                shell_quote("Desk's screen"),
            ))
        );
        assert!(hook.starts_with("  exec printf \""));
        assert!(hook.ends_with("\" | sh\n"));
        assert!(!hook.contains("$HOME"));
    }

    #[test]
    fn missing_dependency_fails_only_for_enabled_mirrors() {
        let directory = tempfile::tempdir().unwrap();
        let missing = directory.path().join("not-installed");
        let mut profile = profile();
        let err = preflight_program(&profile, &missing).unwrap_err();
        assert!(format!("{err:#}").contains("sudo apt install wl-mirror"));
        profile.screens[1].enabled = false;
        assert!(preflight_program(&profile, &missing).is_ok());
        profile.screens[1].enabled = true;
        profile.screens[1].mirror = false;
        assert!(preflight_program(&profile, &missing).is_ok());
    }

    #[test]
    fn checks_installed_mirror_capabilities_without_opening_a_window() {
        let directory = tempfile::tempdir().unwrap();
        let program = directory.path().join("fake-wl-mirror");
        fs::write(&program, "#!/bin/sh\n[ \"$1\" = '--help' ] || exit 1\nprintf '%s\\n' '--fullscreen-output --scaling --title'\n").unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(preflight_program(&profile(), &program).is_ok());
        fs::write(&program, "#!/bin/sh\nprintf '%s\\n' 'old version'\n").unwrap();
        assert!(preflight_program(&profile(), &program).is_err());
    }

    #[test]
    fn resolves_renumbered_connector_using_unique_display_identity() {
        let profile = profile();
        let runtime = RuntimeOutput {
            connector_name: "DVI-I-3".into(),
            make: Some("External".into()),
            model: None,
            serial: None,
            active: true,
            current_scale: 1.0,
            current_mode: None,
            current_rotation: 0,
            available_modes: vec![],
            layout_x: 0,
            layout_y: 0,
            layout_width: 1920,
            layout_height: 1080,
        };
        assert_eq!(
            resolve_output(&profile.screens[1], std::slice::from_ref(&runtime)).unwrap(),
            "DVI-I-3"
        );
        let mut wrong_monitor = runtime;
        wrong_monitor.connector_name = profile.screens[1].connector_name.clone();
        wrong_monitor.make = Some("Unrelated monitor".into());
        assert!(resolve_output(&profile.screens[1], &[wrong_monitor]).is_err());
    }
}
