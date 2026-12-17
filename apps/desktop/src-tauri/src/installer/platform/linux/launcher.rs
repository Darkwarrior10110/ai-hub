use crate::installer::platform::linux::desktop_entry::{is_executable_file, is_native_elf_binary};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub trait LinuxProcessChecker: Send + Sync + std::fmt::Debug {
    fn is_ai_hub_running(&self, expected_path: Option<&Path>) -> bool;
    fn spawn_detached(&self, exe_path: &Path) -> Result<u32, String>;
}

#[derive(Debug, Default)]
pub struct OsLinuxProcessChecker;

impl OsLinuxProcessChecker {
    pub fn new() -> Self {
        Self
    }
}

/// Builds argument vector to launch AI-Hub GUI cleanly under the original desktop user
/// when `ai-hub-installer` itself was invoked via `sudo` without `--no-launch`.
pub fn build_sudo_user_launch_args(
    sudo_user: &str,
    sudo_uid: Option<&str>,
    exe_path: &Path,
    wayland_display: Option<&str>,
    x11_display: Option<&str>,
) -> Vec<String> {
    let mut args = vec!["-u".to_string(), sudo_user.to_string(), "env".to_string()];
    if let Some(uid) = sudo_uid.filter(|u| !u.is_empty() && u.chars().all(|c| c.is_ascii_digit())) {
        args.push(format!("XDG_RUNTIME_DIR=/run/user/{uid}"));
    }
    if let Some(wd) = wayland_display.filter(|v| !v.is_empty()) {
        args.push(format!("WAYLAND_DISPLAY={wd}"));
        args.push("WEBKIT_DISABLE_DMABUF_RENDERER=1".to_string());
    }
    if let Some(disp) = x11_display.filter(|v| !v.is_empty()) {
        args.push(format!("DISPLAY={disp}"));
    }
    args.push(exe_path.to_string_lossy().to_string());
    args
}

impl LinuxProcessChecker for OsLinuxProcessChecker {
    fn is_ai_hub_running(&self, expected_path: Option<&Path>) -> bool {
        let Some(target) = expected_path else {
            return false;
        };

        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::MetadataExt;
            let my_uid = unsafe { libc::geteuid() as u32 };
            let target_canon = target.canonicalize().ok();
            let my_pid = std::process::id();
            let Ok(entries) = std::fs::read_dir("/proc") else {
                return false;
            };

            for entry in entries.flatten() {
                let name = entry.file_name();
                let Some(pid_str) = name.to_str() else {
                    continue;
                };
                let Ok(pid) = pid_str.parse::<u32>() else {
                    continue;
                };
                if pid == my_pid {
                    continue;
                }

                let proc_dir = entry.path();
                if let Ok(meta) = std::fs::metadata(&proc_dir) {
                    if meta.uid() != my_uid {
                        continue;
                    }
                }
                if let Ok(stat) = std::fs::read_to_string(proc_dir.join("stat")) {
                    if let Some(rparen) = stat.rfind(')') {
                        if let Some(state_ch) = stat
                            .get(rparen + 1..)
                            .and_then(|s| s.trim_start().chars().next())
                        {
                            if state_ch == 'Z' || state_ch == 'X' {
                                continue;
                            }
                        }
                    }
                }
                if let Ok(exe_path) = std::fs::read_link(proc_dir.join("exe")) {
                    let exe_name = exe_path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or_default();
                    if exe_name == "ai-hub-installer" || exe_name == "ai-hub-appimage" {
                        continue;
                    }
                    if let Some(canon) = &target_canon {
                        if let Ok(exe_canon) = exe_path.canonicalize() {
                            if &exe_canon == canon {
                                return true;
                            }
                        }
                    }
                    if exe_path == target {
                        return true;
                    }
                }
            }
            false
        }

        #[cfg(not(target_os = "linux"))]
        {
            let _ = target;
            false
        }
    }

    fn spawn_detached(&self, exe_path: &Path) -> Result<u32, String> {
        #[cfg(unix)]
        let is_root = unsafe { libc::geteuid() == 0 };
        #[cfg(not(unix))]
        let is_root = false;

        let sudo_user = std::env::var("SUDO_USER")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && s != "root");

        let mut cmd = if is_root {
            if let Some(ref target_user) = sudo_user {
                let sudo_uid = std::env::var("SUDO_UID").ok();
                let wayland = std::env::var("WAYLAND_DISPLAY").ok();
                let x11 = std::env::var("DISPLAY").ok();
                let args = build_sudo_user_launch_args(
                    target_user,
                    sudo_uid.as_deref(),
                    exe_path,
                    wayland.as_deref(),
                    x11.as_deref(),
                );
                let mut c = Command::new("sudo");
                c.args(args);
                c
            } else {
                return Err(
                    "Refusing to launch AI-Hub GUI as root user. Please run AI-Hub as a regular desktop user."
                        .to_string(),
                );
            }
        } else {
            let mut c = Command::new(exe_path);
            // Guard against WebKitGTK DMABUF blank/crash bugs on Wayland compositors such as KDE Plasma.
            if std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
                && std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none()
            {
                c.env("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
            }
            c
        };

        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        // Clear AppImage/bootstrapper environment variables so the installed native GUI runs
        // in a clean desktop session and never holds stale references to an unmounted $APPDIR.
        for var in [
            "APPDIR",
            "APPIMAGE",
            "ARGV0",
            "OWD",
            "AI_HUB_SPAWNED_TERMINAL",
            "AI_HUB_FORCE_TERMINAL",
            "AI_HUB_TERMINAL_HOLD_SECS",
            "AI_HUB_INSTALL_LOCK_PARENT_PID",
            "AI_HUB_INSTALL_LOCK_TOKEN",
            "AI_HUB_DRY_RUN_STATUS_FILE",
        ] {
            cmd.env_remove(var);
        }

        if let Some(home_dir) = std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute() && p.is_dir())
        {
            cmd.current_dir(home_dir);
        }

        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            let sys_max = unsafe { libc::sysconf(libc::_SC_OPEN_MAX) };
            let max_open_fd = if sys_max > 0 {
                sys_max.clamp(1024, 65536) as libc::c_int
            } else {
                4096
            };
            // Detach into a fresh session and mark FDs >= 3 FD_CLOEXEC so the GUI never inherits
            // AppImage FUSE keepalive/mount FDs or terminal emulator pipe duplicates, while leaving
            // Rust's own CLOEXEC exec-error pipe functional if spawn fails.
            unsafe {
                cmd.pre_exec(move || {
                    if libc::setsid() == -1 {
                        return Err(std::io::Error::last_os_error());
                    }
                    #[cfg(target_os = "linux")]
                    let close_range_ok = libc::syscall(
                        libc::SYS_close_range,
                        3 as libc::c_uint,
                        libc::c_uint::MAX,
                        4 as libc::c_uint, // CLOSE_RANGE_CLOEXEC
                    ) == 0;
                    #[cfg(not(target_os = "linux"))]
                    let close_range_ok = false;

                    if !close_range_ok {
                        for fd in 3..max_open_fd {
                            let flags = libc::fcntl(fd, libc::F_GETFD);
                            if flags >= 0 && (flags & libc::FD_CLOEXEC) == 0 {
                                let _ = libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC);
                            }
                        }
                    }
                    Ok(())
                });
            }
        }

        let mut child = cmd.spawn().map_err(|e| {
            format!(
                "Failed to spawn AI-Hub GUI binary '{}': {e}",
                exe_path.display()
            )
        })?;

        let pid = child.id();
        std::thread::sleep(std::time::Duration::from_millis(300));
        match child.try_wait() {
            Ok(Some(status)) => {
                if status.success() {
                    Ok(pid)
                } else {
                    Err(format!(
                        "AI-Hub binary '{}' exited immediately after launch with status {:?}",
                        exe_path.display(),
                        status.code()
                    ))
                }
            }
            Ok(None) => {
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
                Ok(pid)
            }
            Err(_) => Ok(pid),
        }
    }
}

/// Discovers and safely launches the Linux AI-Hub GUI binary.
pub struct LinuxAppLauncher {
    checker: Box<dyn LinuxProcessChecker>,
    candidate_paths: Vec<PathBuf>,
}

impl Default for LinuxAppLauncher {
    fn default() -> Self {
        Self::new()
    }
}

impl LinuxAppLauncher {
    pub fn new() -> Self {
        Self {
            checker: Box::new(OsLinuxProcessChecker::new()),
            candidate_paths: Self::default_candidates(),
        }
    }

    pub fn with_components(
        checker: Box<dyn LinuxProcessChecker>,
        candidate_paths: Vec<PathBuf>,
    ) -> Self {
        Self {
            checker,
            candidate_paths,
        }
    }

    pub fn default_candidates() -> Vec<PathBuf> {
        let in_appimage = std::env::var_os("APPDIR").is_some_and(|v| !v.is_empty());
        let curr_exe = std::env::current_exe().ok();
        let home = std::env::var("HOME").ok();
        Self::candidates_for_env(curr_exe.as_deref(), home.as_deref(), in_appimage)
    }

    pub fn candidates_for_env(
        curr_exe: Option<&Path>,
        home: Option<&str>,
        in_appimage: bool,
    ) -> Vec<PathBuf> {
        let mut paths = Vec::new();
        if in_appimage {
            if let Some(h) = home.filter(|s| !s.trim().is_empty()) {
                paths.push(PathBuf::from(h).join(".local/bin/ai-hub"));
            }
            paths.push(PathBuf::from("/usr/local/bin/ai-hub"));
            paths.push(PathBuf::from("/usr/bin/ai-hub"));
        }

        if let Some(exe) = curr_exe {
            if let Some(dir) = exe.parent() {
                paths.push(dir.join("app"));
                paths.push(dir.join("ai-hub"));
                if let Some(target_dir) = dir.parent() {
                    paths.push(target_dir.join("release/app"));
                    paths.push(target_dir.join("debug/app"));
                }
            }
        }

        if !in_appimage {
            if let Some(h) = home.filter(|s| !s.trim().is_empty()) {
                paths.push(PathBuf::from(h).join(".local/bin/ai-hub"));
            }
            paths.push(PathBuf::from("/usr/local/bin/ai-hub"));
            paths.push(PathBuf::from("/usr/bin/ai-hub"));
        }
        paths
    }

    pub fn find_ai_hub_binary(&self) -> Option<PathBuf> {
        for cand in &self.candidate_paths {
            if is_executable_file(cand) && is_native_elf_binary(cand) {
                let name = cand
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default();
                if name != "ai-hub-installer" && name != "ai-hub-appimage" {
                    return Some(cand.clone());
                }
            }
        }
        None
    }

    pub fn launch(&self) -> Result<String, String> {
        let Some(bin_path) = self.find_ai_hub_binary() else {
            return Err(
                "Could not locate a compiled AI-Hub Linux binary ('app' or 'ai-hub'). Build with 'cargo build --bins' or launch AI-Hub directly."
                    .to_string(),
            );
        };

        if self.checker.is_ai_hub_running(Some(&bin_path)) {
            return Ok(format!(
                "AI-Hub is already running ({})",
                bin_path.display()
            ));
        }

        let pid = self.checker.spawn_detached(&bin_path)?;
        Ok(format!(
            "Launched AI-Hub GUI (PID {pid}) from '{}'",
            bin_path.display()
        ))
    }
}
