use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

use crate::kanshi_config::kanshi_config_path;

pub fn restart_kanshi() -> Result<()> {
    let config = kanshi_config_path()?;
    // Also stop UI-owned mirror windows when the previous/legacy profile has
    // no mirror helper hook, or when running without systemd cgroup cleanup.
    crate::mirror::stop_managed()?;
    // Never restart an existing unit before correcting its ExecStart.
    if systemd_available() {
        ensure_kanshi_user_service()?;
        systemctl(&["stop", "kanshi.service"])?;
        stop_remaining_instances()?;
        systemctl(&["restart", "kanshi.service"])?;
        verify_instance(&config)
    } else {
        stop_remaining_instances()?;
        restart_fallback(&config)
    }
}

fn systemd_available() -> bool {
    Command::new("systemctl")
        .args(["--user", "show-environment"])
        .output()
        .is_ok_and(|out| out.status.success())
}

fn systemctl(args: &[&str]) -> Result<()> {
    let out = Command::new("systemctl")
        .arg("--user")
        .args(args)
        .output()
        .context("failed to run systemctl --user")?;
    if !out.status.success() {
        bail!(
            "systemctl --user {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}

fn restart_fallback(config: &Path) -> Result<()> {
    let mut child = Command::new("kanshi")
        .arg("--config")
        .arg(config)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn()
        .context("failed to spawn kanshi fallback process")?;
    std::thread::sleep(Duration::from_millis(200));
    if let Some(status) = child.try_wait()? {
        bail!("kanshi exited immediately ({status}); check the configuration");
    }
    verify_instance(config)
}

// Only touch kanshi processes owned by the current user, not other sessions'
// users or unrelated display tools.
fn instances() -> Result<Vec<(u32, Vec<u8>)>> {
    let uid = fs::metadata("/proc/self")?.uid();
    let mut found = Vec::new();
    for entry in fs::read_dir("/proc")? {
        let entry = entry?;
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        let path = entry.path();
        if fs::metadata(&path).is_ok_and(|m| m.uid() == uid)
            && fs::read_to_string(path.join("comm")).is_ok_and(|s| s.trim() == "kanshi")
        {
            // Zombies no longer control outputs.
            if let Ok(cmdline) = fs::read(path.join("cmdline"))
                && !cmdline.is_empty()
            {
                found.push((pid, cmdline));
            }
        }
    }
    Ok(found)
}

fn stop_remaining_instances() -> Result<()> {
    let running = instances()?;
    if running.is_empty() {
        return Ok(());
    }
    eprintln!(
        "kanshi: removing {} competing instance(s) before applying UI configuration",
        running.len()
    );
    for (pid, _) in running {
        let status = Command::new("kill")
            .args(["-TERM", &pid.to_string()])
            .status()
            .context("failed to terminate competing kanshi")?;
        if !status.success() && instances()?.iter().any(|(p, _)| *p == pid) {
            bail!("unable to stop competing kanshi process {pid}");
        }
    }
    let deadline = Instant::now() + Duration::from_secs(2);
    while !instances()?.is_empty() {
        if Instant::now() >= deadline {
            bail!(
                "another kanshi instance is still running or being respawned; disable its autostart"
            );
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

fn uses_config(cmdline: &[u8], config: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let args: Vec<_> = cmdline.split(|b| *b == 0).collect();
    args.windows(2).any(|pair| {
        (pair[0] == b"--config" || pair[0] == b"-c") && pair[1] == config.as_os_str().as_bytes()
    })
}

fn verify_instance(config: &Path) -> Result<()> {
    // Starting a process/unit successfully isn't proof that kanshi stays alive.
    std::thread::sleep(Duration::from_millis(200));
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let running = instances()?;
        if running.len() == 1 && uses_config(&running[0].1, config) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            let actual: Vec<_> = running
                .iter()
                .map(|(pid, cmdline)| {
                    format!(
                        "PID {pid}: {}",
                        String::from_utf8_lossy(cmdline).replace('\0', " ").trim()
                    )
                })
                .collect();
            bail!(
                "expected exactly one kanshi using {}; found {} instance(s): {}. Check service overrides, autostart and kanshi logs",
                config.display(),
                running.len(),
                actual.join("; ")
            );
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn override_filename(other_names: &[String]) -> String {
    let default = "zz-kanshiui.conf";
    match other_names.iter().max() {
        Some(last) if last.as_str() >= default => format!("{last}.kanshiui.conf"),
        _ => default.to_string(),
    }
}

fn systemd_quote(path: &Path) -> Result<String> {
    let value = path.to_str().context("systemd path is not valid UTF-8")?;
    if value.contains(['\n', '\r', '\0']) {
        bail!("invalid newline or NUL in systemd path");
    }
    Ok(format!(
        "\"{}\"",
        value
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('%', "%%")
            .replace('$', "$$")
    ))
}

fn write_if_changed(path: &Path, desired: &str) -> Result<bool> {
    if fs::read_to_string(path).ok().as_deref() == Some(desired) {
        return Ok(false);
    }
    if path.exists() {
        // A unique backup avoids losing previous versions on rapid saves.
        let mut backup = tempfile::Builder::new()
            .prefix("kanshiui-backup-")
            .tempfile_in(path.parent().context("missing service directory")?)?;
        std::io::copy(&mut fs::File::open(path)?, &mut backup)?;
        backup.keep()?;
    }
    fs::write(path, desired).with_context(|| format!("failed to write {}", path.display()))?;
    Ok(true)
}

/// Prepare the service without starting it or changing displays on UI startup.
pub fn ensure_kanshi_user_service() -> Result<()> {
    if !systemd_available() {
        return Ok(());
    }
    let config = kanshi_config_path()?;
    let config_home = config.parent().context("missing config directory")?;
    let user_systemd_dir = config_home.join("systemd/user");
    fs::create_dir_all(&user_systemd_dir)?;
    let service_path: PathBuf = user_systemd_dir.join("kanshi.service");
    let mut changed = false;
    if !service_path.exists() {
        changed |= write_if_changed(
            &service_path,
            "[Unit]\nDescription=Kanshi output profile daemon\nAfter=graphical-session.target\n\n[Service]\nType=simple\nExecStart=kanshi\nRestart=on-failure\n\n[Install]\nWantedBy=default.target\n",
        )?;
    }
    // Drop-ins are applied by filename, across all systemd directories. A
    // numeric prefix such as 99- does NOT beat resume-test.conf. Find the last
    // unmanaged drop-in and put our ExecStart reset after it, preserving every
    // unrelated setting in the other drop-ins.
    let dropin_dir = user_systemd_dir.join("kanshi.service.d");
    fs::create_dir_all(&dropin_dir)?;
    systemctl(&["daemon-reload"])?;
    let dropins = Command::new("systemctl")
        .args([
            "--user",
            "show",
            "kanshi.service",
            "--property=DropInPaths",
            "--value",
        ])
        .output()
        .context("failed to query kanshi service drop-ins")?;
    if !dropins.status.success() {
        bail!(
            "failed to query kanshi service drop-ins: {}",
            String::from_utf8_lossy(&dropins.stderr)
        );
    }
    let marker = "# Managed by KanshiUI\n";
    let mut other_names = Vec::new();
    for path in String::from_utf8_lossy(&dropins.stdout).split_whitespace() {
        let path = Path::new(path);
        if fs::read_to_string(path).is_ok_and(|text| text.starts_with(marker)) {
            continue;
        }
        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            other_names.push(name.to_string());
        }
    }
    let filename = override_filename(&other_names);
    let desired = format!(
        "{marker}[Service]\nExecStart=\nExecStart=kanshi --config {}\n",
        systemd_quote(&config)?
    );
    changed |= write_if_changed(&dropin_dir.join(&filename), &desired)?;
    eprintln!(
        "kanshi: service config override: {}",
        dropin_dir.join(filename).display()
    );
    if changed {
        systemctl(&["daemon-reload"])?;
    }
    systemctl(&["enable", "kanshi.service"])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn managed_override_sorts_after_resume_test_and_even_later_names() {
        for names in [
            vec![
                "99-kanshiui.conf".to_string(),
                "resume-test.conf".to_string(),
            ],
            vec!["zzzz-local.conf".to_string()],
            vec![],
        ] {
            let managed = override_filename(&names);
            assert!(names.iter().all(|other| other < &managed));
            assert!(managed.ends_with(".conf"));
            assert_eq!(managed, override_filename(&names));
        }
    }

    #[test]
    fn quotes_systemd_paths_and_specifiers() {
        assert_eq!(
            systemd_quote(Path::new("/home/test/a b/%x/$test/\"cfg")).unwrap(),
            "\"/home/test/a b/%%x/$$test/\\\"cfg\""
        );
        assert!(systemd_quote(Path::new("/tmp/bad\npath")).is_err());
    }

    #[test]
    fn detects_wrong_config_and_accepts_both_flags() {
        let config = Path::new("/home/test/.config/kanshiui");
        assert!(uses_config(
            b"kanshi\0--config\0/home/test/.config/kanshiui\0",
            config
        ));
        assert!(uses_config(
            b"kanshi\0-c\0/home/test/.config/kanshiui\0",
            config
        ));
        assert!(!uses_config(b"kanshi\0", config));
        assert!(!uses_config(b"kanshi\0-c\0/other/config\0", config));
    }

    #[test]
    fn unchanged_service_is_not_backed_up_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("override.conf");
        assert!(write_if_changed(&path, "old").unwrap());
        assert!(!write_if_changed(&path, "old").unwrap());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        assert!(write_if_changed(&path, "new").unwrap());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
        assert_eq!(fs::read_to_string(path).unwrap(), "new");
    }
}
