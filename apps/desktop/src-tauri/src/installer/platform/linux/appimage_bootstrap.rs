use crate::installer::{
    platform::linux::{
        appimage_state::{
            current_epoch_secs, install_desktop_integration, install_gui_binary_atomically,
            lock_file_matches, normalize_arch_token, verify_installation, write_state_atomically,
            InstallLockError, InstallLockGuard, InstallationPhase, InstallationStateMetadata,
            InstallationVerifyStatus, LinuxAppImagePaths, DEFAULT_MIN_GUI_BINARY_BYTES,
            INSTALLATION_STATE_SCHEMA_VERSION,
        },
        detector::{LinuxDetector, LinuxSystemQuery, OsLinuxSystemQuery},
        launcher::{LinuxAppLauncher, LinuxProcessChecker, OsLinuxProcessChecker},
        privilege::{
            is_permission_failure, pre_authenticate_sudo, LinuxCommandRunner, OsLinuxCommandRunner,
        },
    },
    report::{InstallStatus, InstallationReport},
};
use std::io::{self, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const INTERNAL_FIRST_RUN_FLAG: &str = "--internal-first-run";
const ENV_SPAWNED_TERMINAL: &str = "AI_HUB_SPAWNED_TERMINAL";
const ENV_LOCK_HELD_PID: &str = "AI_HUB_INSTALL_LOCK_PARENT_PID";
const ENV_LOCK_TOKEN: &str = "AI_HUB_INSTALL_LOCK_TOKEN";
const ENV_DRY_RUN_STATUS_FILE: &str = "AI_HUB_DRY_RUN_STATUS_FILE";
const ENV_TERMINAL_HOLD_SECS: &str = "AI_HUB_TERMINAL_HOLD_SECS";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppImagePayload {
    pub appdir: PathBuf,
    pub gui_binary: PathBuf,
    pub installer_binary: PathBuf,
    pub icon_path: Option<PathBuf>,
}

impl AppImagePayload {
    pub fn locate() -> Result<Self, String> {
        let mut search_roots = Vec::new();
        if let Ok(appdir) = std::env::var("APPDIR") {
            let trimmed = appdir.trim();
            if !trimmed.is_empty() {
                search_roots.push(PathBuf::from(trimmed));
            }
        }
        if let Ok(curr) = std::env::current_exe() {
            if let Some(bin_dir) = curr.parent() {
                if let Some(usr_dir) = bin_dir.parent() {
                    if let Some(root) = usr_dir.parent() {
                        search_roots.push(root.to_path_buf());
                    }
                }
                search_roots.push(bin_dir.to_path_buf());
            }
        }

        for root in search_roots {
            let gui_candidates = [
                root.join("usr/bin/ai-hub"),
                root.join("usr/bin/app"),
                root.join("ai-hub"),
                root.join("app"),
            ];
            let installer_candidates = [
                root.join("usr/bin/ai-hub-installer"),
                root.join("ai-hub-installer"),
            ];

            let gui_binary = gui_candidates.into_iter().find(|p| p.is_file());
            let installer_binary = installer_candidates.into_iter().find(|p| p.is_file());

            if let (Some(gui), Some(inst)) = (gui_binary, installer_binary) {
                let icon_candidates = [
                    root.join("usr/share/icons/hicolor/128x128/apps/ai-hub.png"),
                    root.join("ai-hub.png"),
                    root.join("icons/128x128.png"),
                ];
                let icon_path = icon_candidates.into_iter().find(|p| p.is_file());
                return Ok(Self {
                    appdir: root,
                    gui_binary: gui,
                    installer_binary: inst,
                    icon_path,
                });
            }
        }

        Err("Could not locate bundled AI-Hub GUI and installer binaries inside AppImage payload (expected usr/bin/ai-hub and usr/bin/ai-hub-installer)".to_string())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StdioContext {
    pub stdin_is_tty: bool,
    pub stdout_is_tty: bool,
    pub stdin_is_fifo: bool,
    pub has_display: bool,
}

impl StdioContext {
    pub fn detect() -> Self {
        let stdin_is_tty = io::stdin().is_terminal();
        let stdout_is_tty = io::stdout().is_terminal();
        let stdin_is_fifo = is_stdin_fifo();
        let has_display = std::env::var_os("DISPLAY").is_some_and(|v| !v.is_empty())
            || std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());

        Self {
            stdin_is_tty,
            stdout_is_tty,
            stdin_is_fifo,
            has_display,
        }
    }
}

fn is_stdin_fifo() -> bool {
    #[cfg(unix)]
    {
        let mut stat: libc::stat = unsafe { std::mem::zeroed() };
        let rc = unsafe { libc::fstat(0, &mut stat) };
        rc == 0 && (stat.st_mode & libc::S_IFMT) == libc::S_IFIFO
    }
    #[cfg(not(unix))]
    {
        false
    }
}

pub fn needs_terminal_window(
    ctx: &StdioContext,
    force_terminal: bool,
    inside_spawned_terminal: bool,
) -> bool {
    if inside_spawned_terminal {
        return false;
    }
    if force_terminal {
        return true;
    }
    if ctx.stdin_is_tty && ctx.stdout_is_tty {
        return false;
    }
    if ctx.stdin_is_fifo {
        return false;
    }
    true
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalCommandSpec {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub terminal_kind: String,
}

/// Builds non-forking foreground terminal invocation arguments for supported Linux terminal emulators.
pub fn build_terminal_command_spec(
    terminal_bin: &Path,
    resolved_name: &str,
    target_exe: &Path,
    target_args: &[String],
) -> Option<TerminalCommandSpec> {
    let lower = resolved_name.trim().to_lowercase();
    let exe_str = target_exe.to_string_lossy().to_string();
    let mut args = Vec::new();

    match lower.as_str() {
        "konsole" => {
            args.push("--separate".to_string());
            args.push("-e".to_string());
            args.push(exe_str);
            args.extend(target_args.iter().cloned());
        }
        "gnome-terminal"
        | "gnome-terminal.real"
        | "gnome-terminal.wrapper"
        | "gnome-terminal-wrapper" => {
            if lower.ends_with(".wrapper") {
                args.push("-e".to_string());
            } else {
                args.push("--wait".to_string());
                args.push("--title=AI-Hub First-Run Installer".to_string());
                args.push("--".to_string());
            }
            args.push(exe_str);
            args.extend(target_args.iter().cloned());
        }
        "xfce4-terminal" => {
            args.push("--disable-server".to_string());
            args.push("--title=AI-Hub First-Run Installer".to_string());
            args.push("-x".to_string());
            args.push(exe_str);
            args.extend(target_args.iter().cloned());
        }
        "mate-terminal" => {
            args.push("--disable-factory".to_string());
            args.push("--title=AI-Hub First-Run Installer".to_string());
            args.push("-x".to_string());
            args.push(exe_str);
            args.extend(target_args.iter().cloned());
        }
        "xfce4-terminal.wrapper" | "mate-terminal.wrapper" => {
            args.push("-e".to_string());
            args.push(exe_str);
            args.extend(target_args.iter().cloned());
        }
        "kitty" => {
            args.push("--title".to_string());
            args.push("AI-Hub First-Run Installer".to_string());
            args.push("--".to_string());
            args.push(exe_str);
            args.extend(target_args.iter().cloned());
        }
        "alacritty" => {
            args.push("--title".to_string());
            args.push("AI-Hub First-Run Installer".to_string());
            args.push("-e".to_string());
            args.push(exe_str);
            args.extend(target_args.iter().cloned());
        }
        "zutty" | "xterm" | "uxterm" => {
            args.push("-title".to_string());
            args.push("AI-Hub First-Run Installer".to_string());
            args.push("-e".to_string());
            args.push(exe_str);
            args.extend(target_args.iter().cloned());
        }
        "terminator" => {
            args.push("-x".to_string());
            args.push(exe_str);
            args.extend(target_args.iter().cloned());
        }
        "qterminal" | "tilix" => {
            args.push("-e".to_string());
            args.push(exe_str);
            args.extend(target_args.iter().cloned());
        }
        _ => return None,
    }

    Some(TerminalCommandSpec {
        program: terminal_bin.to_path_buf(),
        args,
        terminal_kind: lower,
    })
}

pub trait TerminalLauncher: Send + Sync + std::fmt::Debug {
    fn launch_and_wait(
        &self,
        target_exe: &Path,
        target_args: &[String],
        extra_env: &[(String, String)],
    ) -> Result<i32, String>;
}

#[derive(Debug, Default)]
pub struct OsTerminalLauncher;

impl OsTerminalLauncher {
    pub fn find_terminal_spec(
        &self,
        runner: &dyn LinuxCommandRunner,
        target_exe: &Path,
        target_args: &[String],
    ) -> Option<TerminalCommandSpec> {
        let desktop = std::env::var("XDG_CURRENT_DESKTOP")
            .unwrap_or_default()
            .to_uppercase();

        let mut preferred: Vec<&str> = Vec::new();
        if desktop.contains("KDE") {
            preferred.extend(["konsole", "x-terminal-emulator"]);
        } else if desktop.contains("GNOME") {
            preferred.extend(["gnome-terminal", "x-terminal-emulator"]);
        } else if desktop.contains("XFCE") {
            preferred.extend(["xfce4-terminal", "x-terminal-emulator"]);
        } else if desktop.contains("MATE") {
            preferred.extend(["mate-terminal", "x-terminal-emulator"]);
        } else {
            preferred.push("x-terminal-emulator");
        }

        for fallback in [
            "konsole",
            "gnome-terminal",
            "xfce4-terminal",
            "mate-terminal",
            "kitty",
            "alacritty",
            "qterminal",
            "terminator",
            "tilix",
            "zutty",
            "xterm",
            "uxterm",
        ] {
            if !preferred.contains(&fallback) {
                preferred.push(fallback);
            }
        }

        for cand in preferred {
            if let Some(bin_path) = runner.command_exists(cand) {
                let resolved_name = std::fs::canonicalize(&bin_path)
                    .ok()
                    .and_then(|p| p.file_name().and_then(|n| n.to_str()).map(str::to_string))
                    .unwrap_or_else(|| cand.to_string());

                // On Debian/Ubuntu/Parrot, x-terminal-emulator often resolves to `<term>.wrapper`
                // Perl/Python wrappers; prefer the underlying native binary so non-forking wait flags work.
                if let Some(base_name) = resolved_name.strip_suffix(".wrapper") {
                    if let Some(base_bin) = runner.command_exists(base_name) {
                        if let Some(spec) = build_terminal_command_spec(
                            &base_bin,
                            base_name,
                            target_exe,
                            target_args,
                        ) {
                            return Some(spec);
                        }
                    }
                }

                if let Some(spec) =
                    build_terminal_command_spec(&bin_path, &resolved_name, target_exe, target_args)
                {
                    return Some(spec);
                }
            }
        }

        None
    }
}

impl TerminalLauncher for OsTerminalLauncher {
    fn launch_and_wait(
        &self,
        target_exe: &Path,
        target_args: &[String],
        extra_env: &[(String, String)],
    ) -> Result<i32, String> {
        let runner = OsLinuxCommandRunner::new();
        let Some(spec) = self.find_terminal_spec(&runner, target_exe, target_args) else {
            return Err("No supported Linux terminal emulator found (tried konsole, gnome-terminal, xfce4-terminal, mate-terminal, kitty, alacritty, qterminal, terminator, tilix, zutty, xterm)".to_string());
        };

        let mut cmd = Command::new(&spec.program);
        cmd.args(&spec.args);
        cmd.env(ENV_SPAWNED_TERMINAL, "1");
        for (k, v) in extra_env {
            cmd.env(k, v);
        }

        let status = cmd.status().map_err(|e| {
            format!(
                "Failed to launch first-run terminal '{}' ({}): {e}",
                spec.program.display(),
                spec.terminal_kind
            )
        })?;

        Ok(status.code().unwrap_or(1))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DependencyStatus {
    pub missing_libraries: Vec<String>,
    pub missing_tools: Vec<String>,
}

impl DependencyStatus {
    pub fn is_satisfied(&self) -> bool {
        self.missing_libraries.is_empty() && self.missing_tools.is_empty()
    }
}

pub fn parse_ldd_missing_libraries(ldd_stdout: &str) -> Vec<String> {
    let mut missing = Vec::new();
    for line in ldd_stdout.lines() {
        let trimmed = line.trim();
        if let Some((lib, rest)) = trimmed.split_once("=>") {
            if rest.trim().starts_with("not found") {
                let lib_name = lib.trim().to_string();
                if !lib_name.is_empty() && !missing.contains(&lib_name) {
                    missing.push(lib_name);
                }
            }
        }
    }
    missing
}

pub fn map_missing_dependencies_to_apt_packages(
    missing_libs: &[String],
    missing_tools: &[String],
    prefer_t64: bool,
) -> Result<Vec<String>, String> {
    let mut packages = Vec::new();
    for lib in missing_libs {
        let pkg = match lib.as_str() {
            "libwebkit2gtk-4.1.so.0" => "libwebkit2gtk-4.1-0",
            "libjavascriptcoregtk-4.1.so.0" => "libjavascriptcoregtk-4.1-0",
            "libsoup-3.0.so.0" => "libsoup-3.0-0",
            "libgtk-3.so.0" | "libgdk-3.so.0" => {
                if prefer_t64 {
                    "libgtk-3-0t64"
                } else {
                    "libgtk-3-0"
                }
            }
            "libglib-2.0.so.0"
            | "libgio-2.0.so.0"
            | "libgobject-2.0.so.0"
            | "libgmodule-2.0.so.0" => {
                if prefer_t64 {
                    "libglib2.0-0t64"
                } else {
                    "libglib2.0-0"
                }
            }
            "libgdk_pixbuf-2.0.so.0" => "libgdk-pixbuf-2.0-0",
            "libcairo.so.2" => "libcairo2",
            "libcairo-gobject.so.2" => "libcairo-gobject2",
            "libpango-1.0.so.0" => "libpango-1.0-0",
            "libpangocairo-1.0.so.0" => "libpangocairo-1.0-0",
            "libdbus-1.so.3" => "libdbus-1-3",
            "libssl.so.3" => {
                if prefer_t64 {
                    "libssl3t64"
                } else {
                    "libssl3"
                }
            }
            other => {
                return Err(format!(
                    "Unmapped missing shared library '{other}' required by AI-Hub GUI"
                ));
            }
        };
        if !packages.iter().any(|p| p == pkg) {
            packages.push(pkg.to_string());
        }
    }

    for tool in missing_tools {
        let pkg = match tool.as_str() {
            "curl" => "curl",
            "gpg" => "gnupg",
            other => {
                return Err(format!(
                    "Unmapped missing system tool '{other}' required by AI-Hub installer"
                ));
            }
        };
        if !packages.iter().any(|p| p == pkg) {
            packages.push(pkg.to_string());
        }
    }

    Ok(packages)
}

pub trait RuntimeDependencyChecker: Send + Sync + std::fmt::Debug {
    fn ensure_dependencies(&self, gui_binary: &Path) -> Result<(), String>;
}

#[derive(Debug)]
pub struct OsRuntimeDependencyChecker {
    runner: Arc<dyn LinuxCommandRunner>,
    system_query: Arc<dyn LinuxSystemQuery>,
}

impl OsRuntimeDependencyChecker {
    pub fn new(
        runner: Arc<dyn LinuxCommandRunner>,
        system_query: Arc<dyn LinuxSystemQuery>,
    ) -> Self {
        Self {
            runner,
            system_query,
        }
    }

    pub fn inspect(&self, gui_binary: &Path) -> Result<DependencyStatus, String> {
        let mut missing_libraries = Vec::new();
        if self.runner.command_exists("ldd").is_some() {
            let gui_str = gui_binary.to_string_lossy();
            let out = self
                .runner
                .run("ldd", &[gui_str.as_ref()], Duration::from_secs(15));
            if out.success {
                missing_libraries = parse_ldd_missing_libraries(&out.stdout);
            }
        }

        let mut missing_tools = Vec::new();
        for tool in ["curl", "gpg"] {
            if self.runner.command_exists(tool).is_none() {
                missing_tools.push(tool.to_string());
            }
        }

        Ok(DependencyStatus {
            missing_libraries,
            missing_tools,
        })
    }
}

impl RuntimeDependencyChecker for OsRuntimeDependencyChecker {
    fn ensure_dependencies(&self, gui_binary: &Path) -> Result<(), String> {
        let initial = self.inspect(gui_binary)?;
        if initial.is_satisfied() {
            return Ok(());
        }

        let os_info = self.system_query.query_os_info();
        if !os_info.has_apt || !os_info.has_dpkg {
            return Err(format!(
                "Missing required system dependencies (libraries: {:?}, tools: {:?}) and automatic APT installation is unavailable on distribution '{}'",
                initial.missing_libraries, initial.missing_tools, os_info.id
            ));
        }

        // Validate all missing dependencies can be mapped before requesting sudo authentication.
        let initial_check_packages = map_missing_dependencies_to_apt_packages(
            &initial.missing_libraries,
            &initial.missing_tools,
            true,
        )?;
        if initial_check_packages.is_empty() {
            return Ok(());
        }

        println!("Missing AI-Hub runtime dependencies detected; preparing APT installation...");
        let _ = io::stdout().flush();

        pre_authenticate_sudo(
            self.runner.as_ref(),
            "Administrator (sudo) authentication is required to install missing runtime dependencies:",
        )
        .map_err(|out| format!("Authentication failed while installing dependencies: {}", out.combined_summary()))?;

        let update_out = self
            .runner
            .run_elevated("apt-get", &["update"], Duration::from_secs(120));
        if !update_out.success {
            let detail = update_out.combined_summary();
            if is_permission_failure(&update_out) {
                return Err(format!(
                    "Authentication cancelled or permission denied during 'apt-get update': {detail}"
                ));
            }
            return Err(format!("Failed to refresh APT package lists: {detail}"));
        }

        let prefer_t64 = self
            .runner
            .run(
                "apt-cache",
                &["show", "libgtk-3-0t64"],
                Duration::from_secs(10),
            )
            .success;
        let apt_packages = map_missing_dependencies_to_apt_packages(
            &initial.missing_libraries,
            &initial.missing_tools,
            prefer_t64,
        )?;

        println!(
            "Installing missing AI-Hub runtime dependencies via APT: {}",
            apt_packages.join(", ")
        );
        let _ = io::stdout().flush();

        let mut install_args = vec!["DEBIAN_FRONTEND=noninteractive", "apt-get", "install", "-y"];
        for pkg in &apt_packages {
            install_args.push(pkg.as_str());
        }
        let install_out = self
            .runner
            .run_elevated("env", &install_args, Duration::from_secs(300));
        if !install_out.success {
            let detail = install_out.combined_summary();
            if is_permission_failure(&install_out) {
                return Err(format!(
                    "Authentication cancelled or permission denied installing dependencies: {detail}"
                ));
            }
            return Err(format!(
                "Failed to install required runtime dependencies ({}): {detail}",
                apt_packages.join(", ")
            ));
        }

        let after = self.inspect(gui_binary)?;
        if !after.is_satisfied() {
            return Err(format!(
                "Runtime dependencies are still missing after installation (libraries: {:?}, tools: {:?})",
                after.missing_libraries, after.missing_tools
            ));
        }

        Ok(())
    }
}

pub trait InstallerExecutor: Send + Sync + std::fmt::Debug {
    fn execute_installer(
        &self,
        installer_binary: &Path,
        args: &[String],
        report_json_path: &Path,
    ) -> Result<i32, String>;
}

#[derive(Debug, Default)]
pub struct OsInstallerExecutor;

impl InstallerExecutor for OsInstallerExecutor {
    fn execute_installer(
        &self,
        installer_binary: &Path,
        args: &[String],
        report_json_path: &Path,
    ) -> Result<i32, String> {
        let mut cmd = Command::new(installer_binary);
        cmd.arg("--no-launch");
        cmd.arg("--report-json");
        cmd.arg(report_json_path);
        for arg in args {
            cmd.arg(arg);
        }
        cmd.stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit());

        let status = cmd.status().map_err(|e| {
            format!(
                "Failed to launch AI-Hub installer '{}': {e}",
                installer_binary.display()
            )
        })?;

        Ok(status.code().unwrap_or(1))
    }
}

pub fn filter_forwarded_installer_args(raw_args: &[String]) -> (Vec<String>, bool) {
    let mut forwarded = Vec::new();
    let mut is_dry_run = false;
    let mut i = 0;
    while i < raw_args.len() {
        let arg = &raw_args[i];
        if arg == INTERNAL_FIRST_RUN_FLAG {
            i += 1;
            continue;
        }
        if arg == "--dry-run" || arg == "-dry-run" {
            is_dry_run = true;
            forwarded.push(arg.clone());
        } else if matches!(
            arg.as_str(),
            "-a" | "--all" | "-all" | "-y" | "--yes" | "-yes"
        ) || arg.starts_with("--providers=")
            || arg.starts_with("-providers=")
            || arg.starts_with("-p=")
            || arg.starts_with("--confirm-unverified=")
            || arg.starts_with("-confirm-unverified=")
        {
            forwarded.push(arg.clone());
        } else if matches!(arg.as_str(), "--confirm-unverified" | "-confirm-unverified") {
            forwarded.push(arg.clone());
            if i + 1 < raw_args.len() && !raw_args[i + 1].starts_with('-') {
                i += 1;
                forwarded.push(raw_args[i].clone());
            }
        } else if matches!(arg.as_str(), "-p" | "--providers" | "-providers") {
            forwarded.push(arg.clone());
            if i + 1 < raw_args.len() {
                i += 1;
                forwarded.push(raw_args[i].clone());
            }
        }
        i += 1;
    }
    (forwarded, is_dry_run)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BootstrapOutcome {
    LaunchedExisting(String),
    InstalledAndLaunched(String),
    DryRunCompleted,
}

pub struct AppImageBootstrapDeps {
    pub paths: LinuxAppImagePaths,
    pub payload: AppImagePayload,
    pub arch: String,
    pub app_version: String,
    pub min_gui_bytes: u64,
    pub runner: Arc<dyn LinuxCommandRunner>,
    pub dep_checker: Arc<dyn RuntimeDependencyChecker>,
    pub terminal_launcher: Arc<dyn TerminalLauncher>,
    pub installer_executor: Arc<dyn InstallerExecutor>,
    pub process_checker: Box<dyn LinuxProcessChecker>,
    pub stdio: StdioContext,
    pub force_terminal: bool,
    pub inside_spawned_terminal: bool,
    pub parent_lock_pid: Option<u32>,
    pub parent_lock_token: Option<String>,
    pub dry_run_status_file: Option<PathBuf>,
    pub current_exe: PathBuf,
    pub terminal_hold_secs_on_error: u64,
}

fn is_pid_alive(pid: u32) -> bool {
    #[cfg(unix)]
    {
        if pid == 0 {
            return false;
        }
        let rc = unsafe { libc::kill(pid as libc::pid_t, 0) };
        rc == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        false
    }
}

fn wait_briefly_for_terminal_exit(hold_secs: u64) {
    if hold_secs == 0 || !io::stdin().is_terminal() {
        return;
    }
    println!();
    println!(
        "Press Enter to close this window (auto-closing in {}s)...",
        hold_secs
    );
    let _ = io::stdout().flush();

    #[cfg(unix)]
    {
        let mut pfd = libc::pollfd {
            fd: 0,
            events: libc::POLLIN,
            revents: 0,
        };
        let timeout_ms = (hold_secs.min(120) as i32) * 1000;
        let rc = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
        if rc > 0 {
            let mut buf = [0u8; 64];
            let _ = io::stdin().read(&mut buf);
        }
    }
    #[cfg(not(unix))]
    {
        std::thread::sleep(Duration::from_secs(hold_secs.min(5)));
    }
}

pub fn run_bootstrap(
    mut deps: AppImageBootstrapDeps,
    raw_args: &[String],
) -> Result<BootstrapOutcome, String> {
    if deps.runner.effective_uid() == 0 {
        return Err(
            "AI-Hub cannot run as root. Please launch AI-Hub.AppImage as your regular desktop user (sudo will be requested automatically only when required)."
                .to_string(),
        );
    }

    // 1. Reliable installation state verification (metadata + binary ELF/SHA-256 + desktop entry)
    let verify_res = verify_installation(&deps.paths, &deps.arch, deps.min_gui_bytes);
    if let InstallationVerifyStatus::Valid(_meta) = verify_res {
        // Subsequent launch: directly launch installed AI-Hub GUI with NO terminal, NO installer, NO sudo.
        let launcher = LinuxAppLauncher::with_components(
            deps.process_checker,
            vec![deps.paths.bin_path.clone()],
        );
        let msg = launcher.launch()?;
        return Ok(BootstrapOutcome::LaunchedExisting(msg));
    }

    let (needs_reason, has_existing_valid_binary) = match verify_res {
        InstallationVerifyStatus::NeedsInstall {
            reason,
            has_existing_valid_binary,
        } => (reason, has_existing_valid_binary),
        InstallationVerifyStatus::Valid(_) => unreachable!(),
    };

    // 2. Acquire exclusive per-user installation lock (unless parent AppRun already holds it for spawned terminal)
    let parent_holds_lock = deps.inside_spawned_terminal
        && deps.parent_lock_pid.is_some_and(|pid| {
            is_pid_alive(pid)
                && lock_file_matches(
                    &deps.paths.lock_file,
                    pid,
                    deps.parent_lock_token.as_deref(),
                )
        });
    let lock_token = format!(
        "{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    );
    let _lock_guard = if parent_holds_lock {
        None
    } else {
        match InstallLockGuard::try_acquire_with_token(&deps.paths.lock_file, Some(&lock_token)) {
            Ok(g) => Some(g),
            Err(InstallLockError::AlreadyLocked(p)) => {
                return Err(format!(
                    "Another AI-Hub first-run installation is already in progress (lock: '{}'). Complete or close the active installer before trying again.",
                    p.display()
                ));
            }
            Err(e) => return Err(e.to_string()),
        }
    };

    // Re-check installation state after acquiring lock in case another process just completed.
    if let InstallationVerifyStatus::Valid(_) =
        verify_installation(&deps.paths, &deps.arch, deps.min_gui_bytes)
    {
        let launcher = LinuxAppLauncher::with_components(
            deps.process_checker,
            vec![deps.paths.bin_path.clone()],
        );
        let msg = launcher.launch()?;
        return Ok(BootstrapOutcome::LaunchedExisting(msg));
    }

    let (_, is_dry_run) = filter_forwarded_installer_args(raw_args);

    // 3. Open a visible terminal session on first launch when started from file manager / non-TTY.
    if needs_terminal_window(
        &deps.stdio,
        deps.force_terminal,
        deps.inside_spawned_terminal,
    ) {
        if !deps.stdio.has_display {
            return Err(format!(
                "AI-Hub first-run installation is required ({needs_reason}), but neither an interactive terminal nor a graphical display (DISPLAY/WAYLAND_DISPLAY) is available."
            ));
        }

        let mut child_args = vec![INTERNAL_FIRST_RUN_FLAG.to_string()];
        child_args.extend(raw_args.iter().cloned());

        let mut extra_env = vec![
            (
                ENV_LOCK_HELD_PID.to_string(),
                std::process::id().to_string(),
            ),
            (ENV_LOCK_TOKEN.to_string(), lock_token),
            (
                "APPDIR".to_string(),
                deps.payload.appdir.to_string_lossy().to_string(),
            ),
        ];

        let dry_run_status_path = if is_dry_run {
            let _ = std::fs::create_dir_all(&deps.paths.state_dir);
            let p = deps
                .paths
                .state_dir
                .join(format!(".dry-run-status.{}.txt", std::process::id()));
            let _ = std::fs::remove_file(&p);
            extra_env.push((
                ENV_DRY_RUN_STATUS_FILE.to_string(),
                p.to_string_lossy().to_string(),
            ));
            Some(p)
        } else {
            None
        };

        let exit_code =
            deps.terminal_launcher
                .launch_and_wait(&deps.current_exe, &child_args, &extra_env)?;

        if let Some(ref dry_path) = dry_run_status_path {
            let marker = std::fs::read_to_string(dry_path).ok();
            let _ = std::fs::remove_file(dry_path);
            if exit_code == 0 && marker.as_deref().map(str::trim) == Some("OK") {
                return Ok(BootstrapOutcome::DryRunCompleted);
            }
            return Err(format!(
                "AI-Hub dry-run in terminal did not complete cleanly (exit code {exit_code})."
            ));
        }

        if exit_code != 0 {
            return Err(format!(
                "AI-Hub first-run installation did not complete (installer terminal exited with code {exit_code})."
            ));
        }

        // Verify installation state after terminal closes!
        match verify_installation(&deps.paths, &deps.arch, deps.min_gui_bytes) {
            InstallationVerifyStatus::Valid(meta) => {
                return Ok(BootstrapOutcome::InstalledAndLaunched(format!(
                    "AI-Hub v{} installed and verified ({})",
                    meta.app_version, meta.executable_path
                )));
            }
            InstallationVerifyStatus::NeedsInstall { reason, .. } => {
                return Err(format!(
                    "Installer terminal closed before installation completed cleanly: {reason}"
                ));
            }
        }
    }

    // 4. Inside visible terminal session: execute first-run verification, dependency check,
    //    existing Linux installer, atomic GUI install, atomic state write, and regular-user GUI launch.
    let result = run_first_launch_in_terminal(
        &mut deps,
        raw_args,
        &needs_reason,
        has_existing_valid_binary,
    );

    if let Err(ref err) = result {
        eprintln!();
        eprintln!("====================================================================");
        eprintln!("[AI-HUB INSTALLER] First-run setup did NOT complete:");
        eprintln!("  {err}");
        eprintln!("  No completion marker was recorded. Run AI-Hub.AppImage again to retry.");
        eprintln!("====================================================================");
        let _ = io::stderr().flush();
        if deps.inside_spawned_terminal {
            wait_briefly_for_terminal_exit(deps.terminal_hold_secs_on_error);
        }
    }

    result
}

fn record_phase_if_no_existing(
    paths: &LinuxAppImagePaths,
    arch: &str,
    app_version: &str,
    has_existing_valid_binary: bool,
    phase: InstallationPhase,
    err_msg: Option<&str>,
) {
    if has_existing_valid_binary {
        // Do not overwrite/corrupt existing binary state metadata on failed repair/retry.
        return;
    }
    let meta = InstallationStateMetadata {
        schema_version: INSTALLATION_STATE_SCHEMA_VERSION,
        status: phase,
        app_version: app_version.to_string(),
        arch: normalize_arch_token(arch).to_string(),
        executable_path: paths.bin_path.to_string_lossy().to_string(),
        executable_sha256: String::new(),
        executable_size: 0,
        desktop_entry_path: paths.desktop_path.to_string_lossy().to_string(),
        installed_providers: Vec::new(),
        completed_at_epoch_secs: current_epoch_secs(),
        last_error: err_msg.map(str::to_string),
    };
    let _ = write_state_atomically(&paths.state_file, &meta);
}

fn record_failed_state_if_no_existing(
    paths: &LinuxAppImagePaths,
    arch: &str,
    app_version: &str,
    has_existing_valid_binary: bool,
    err_msg: &str,
) {
    record_phase_if_no_existing(
        paths,
        arch,
        app_version,
        has_existing_valid_binary,
        InstallationPhase::Failed,
        Some(err_msg),
    );
}

fn run_first_launch_in_terminal(
    deps: &mut AppImageBootstrapDeps,
    raw_args: &[String],
    needs_reason: &str,
    has_existing_valid_binary: bool,
) -> Result<BootstrapOutcome, String> {
    println!();
    println!("╔════════════════════════════════════════════════════════════════════╗");
    println!("║              AI-HUB LINUX FIRST-RUN SETUP & INSTALLER              ║");
    println!("╚════════════════════════════════════════════════════════════════════╝");
    println!("  Setup reason: {needs_reason}");
    println!("  Target arch:  {}", deps.arch);
    println!();

    // Ensure host architecture matches Linux x86_64/aarch64 expectations.
    if normalize_arch_token(&deps.arch) == "unsupported" {
        let msg = format!("Unsupported Linux architecture '{}'", deps.arch);
        record_failed_state_if_no_existing(
            &deps.paths,
            &deps.arch,
            &deps.app_version,
            has_existing_valid_binary,
            &msg,
        );
        return Err(msg);
    }

    let (forwarded_args, is_dry_run) = filter_forwarded_installer_args(raw_args);

    if !is_dry_run {
        record_phase_if_no_existing(
            &deps.paths,
            &deps.arch,
            &deps.app_version,
            has_existing_valid_binary,
            InstallationPhase::InProgress,
            None,
        );

        // Ensure runtime dependencies before executing installer / GUI
        println!("[1/4] Checking AI-Hub runtime dependencies...");
        let _ = io::stdout().flush();
        if let Err(e) = deps
            .dep_checker
            .ensure_dependencies(&deps.payload.gui_binary)
        {
            record_failed_state_if_no_existing(
                &deps.paths,
                &deps.arch,
                &deps.app_version,
                has_existing_valid_binary,
                &e,
            );
            return Err(e);
        }
        println!("[✓] Runtime dependencies verified.");
        println!();
    }

    // Create state directory for temp report (while NOT marking complete)
    std::fs::create_dir_all(&deps.paths.state_dir).map_err(|e| {
        format!(
            "Failed to create per-user state directory '{}': {e}",
            deps.paths.state_dir.display()
        )
    })?;
    let report_path = deps
        .paths
        .state_dir
        .join(format!(".installer-report.{}.json", std::process::id()));
    let _ = std::fs::remove_file(&report_path);

    println!("[2/4] Launching AI-Hub provider installer...");
    let _ = io::stdout().flush();
    let exit_code = deps.installer_executor.execute_installer(
        &deps.payload.installer_binary,
        &forwarded_args,
        &report_path,
    );

    let report_raw = std::fs::read_to_string(&report_path).ok();
    let _ = std::fs::remove_file(&report_path);

    let code = match exit_code {
        Ok(c) => c,
        Err(e) => {
            record_failed_state_if_no_existing(
                &deps.paths,
                &deps.arch,
                &deps.app_version,
                has_existing_valid_binary,
                &e,
            );
            return Err(e);
        }
    };

    if is_dry_run {
        if code != 0 {
            return Err(format!("Installer dry-run exited with code {code}"));
        }
        if let Some(ref dry_path) = deps.dry_run_status_file {
            if let Some(parent) = dry_path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::write(dry_path, b"OK\n");
        }
        return Ok(BootstrapOutcome::DryRunCompleted);
    }

    if code != 0 {
        let parsed_failures: Vec<String> = report_raw
            .as_deref()
            .and_then(|s| serde_json::from_str::<InstallationReport>(s).ok())
            .map(|r| {
                r.outcomes
                    .into_iter()
                    .filter(|o| o.status == InstallStatus::Failed)
                    .map(|o| format!("{}: {}", o.display_name, o.message))
                    .collect()
            })
            .unwrap_or_default();

        let detail = if code == 130 {
            "Installation was cancelled by the user".to_string()
        } else if code == 126 {
            if parsed_failures.is_empty() {
                "Administrator authentication was cancelled or failed".to_string()
            } else {
                format!(
                    "Administrator authentication was cancelled or failed ({})",
                    parsed_failures.join("; ")
                )
            }
        } else if code == 2 {
            "No AI providers were selected for installation".to_string()
        } else if !parsed_failures.is_empty() {
            format!(
                "AI-Hub installer failed (code {code}): {}",
                parsed_failures.join("; ")
            )
        } else {
            format!("AI-Hub installer failed with exit code {code}")
        };
        record_failed_state_if_no_existing(
            &deps.paths,
            &deps.arch,
            &deps.app_version,
            has_existing_valid_binary,
            &detail,
        );
        return Err(detail);
    }

    let report: InstallationReport = match report_raw
        .as_deref()
        .ok_or_else(|| "Installer did not produce a verification report".to_string())
        .and_then(|s| {
            serde_json::from_str(s)
                .map_err(|e| format!("Failed to parse installer verification report: {e}"))
        }) {
        Ok(r) => r,
        Err(e) => {
            record_failed_state_if_no_existing(
                &deps.paths,
                &deps.arch,
                &deps.app_version,
                has_existing_valid_binary,
                &e,
            );
            return Err(e);
        }
    };

    let failed_providers: Vec<String> = report
        .outcomes
        .iter()
        .filter(|o| o.status == InstallStatus::Failed)
        .map(|o| format!("{}: {}", o.display_name, o.message))
        .collect();
    if !failed_providers.is_empty() {
        let msg = format!(
            "One or more providers failed verification/installation: {}",
            failed_providers.join("; ")
        );
        record_failed_state_if_no_existing(
            &deps.paths,
            &deps.arch,
            &deps.app_version,
            has_existing_valid_binary,
            &msg,
        );
        return Err(msg);
    }

    let installed_providers: Vec<String> = report
        .outcomes
        .iter()
        .filter(|o| {
            matches!(
                o.status,
                InstallStatus::Success | InstallStatus::AlreadyInstalled
            )
        })
        .map(|o| o.provider_id.as_str().to_string())
        .collect();

    if installed_providers.is_empty() {
        let msg = "No AI providers were installed or verified".to_string();
        record_failed_state_if_no_existing(
            &deps.paths,
            &deps.arch,
            &deps.app_version,
            has_existing_valid_binary,
            &msg,
        );
        return Err(msg);
    }

    // 5. Atomically install AI-Hub GUI binary & desktop launcher for the regular user.
    println!();
    println!("[3/4] Installing AI-Hub GUI and desktop integration...");
    let _ = io::stdout().flush();

    let (bin_size, bin_sha256) = install_gui_binary_atomically(
        &deps.payload.gui_binary,
        &deps.paths.bin_path,
        &deps.arch,
        deps.min_gui_bytes,
    )
    .inspect_err(|e| {
        record_failed_state_if_no_existing(
            &deps.paths,
            &deps.arch,
            &deps.app_version,
            has_existing_valid_binary,
            e,
        );
    })?;

    install_desktop_integration(
        &deps.paths,
        deps.payload.icon_path.as_deref(),
        &deps.app_version,
    )
    .inspect_err(|e| {
        record_failed_state_if_no_existing(
            &deps.paths,
            &deps.arch,
            &deps.app_version,
            has_existing_valid_binary,
            e,
        );
    })?;

    if deps
        .runner
        .command_exists("desktop-file-validate")
        .is_some()
    {
        if let Some(d_str) = deps.paths.desktop_path.to_str() {
            let val = deps
                .runner
                .run("desktop-file-validate", &[d_str], Duration::from_secs(5));
            if !val.success {
                let msg = format!(
                    "desktop-file-validate failed for '{}': {}",
                    deps.paths.desktop_path.display(),
                    val.combined_summary()
                );
                record_failed_state_if_no_existing(
                    &deps.paths,
                    &deps.arch,
                    &deps.app_version,
                    has_existing_valid_binary,
                    &msg,
                );
                return Err(msg);
            }
        }
    }

    if deps
        .runner
        .command_exists("update-desktop-database")
        .is_some()
    {
        if let Some(dir_str) = deps.paths.desktop_path.parent().and_then(|p| p.to_str()) {
            let _ = deps.runner.run(
                "update-desktop-database",
                &[dir_str],
                Duration::from_secs(5),
            );
        }
    }

    // 6. Atomically record verified installation state metadata and re-verify.
    println!("[4/4] Recording and verifying installation metadata...");
    let _ = io::stdout().flush();

    let completed_meta = InstallationStateMetadata {
        schema_version: INSTALLATION_STATE_SCHEMA_VERSION,
        status: InstallationPhase::Completed,
        app_version: deps.app_version.clone(),
        arch: normalize_arch_token(&deps.arch).to_string(),
        executable_path: deps.paths.bin_path.to_string_lossy().to_string(),
        executable_sha256: bin_sha256,
        executable_size: bin_size,
        desktop_entry_path: deps.paths.desktop_path.to_string_lossy().to_string(),
        installed_providers,
        completed_at_epoch_secs: current_epoch_secs(),
        last_error: None,
    };
    write_state_atomically(&deps.paths.state_file, &completed_meta)?;

    match verify_installation(&deps.paths, &deps.arch, deps.min_gui_bytes) {
        InstallationVerifyStatus::Valid(_) => {}
        InstallationVerifyStatus::NeedsInstall { reason, .. } => {
            return Err(format!(
                "Post-install integrity verification failed: {reason}"
            ));
        }
    }

    // 7. Clearly report success before launching GUI as regular user!
    println!();
    println!("====================================================================");
    println!("✓ AI-Hub installation completed and verified successfully!");
    println!("  Executable: {}", deps.paths.bin_path.display());
    println!("  Desktop:    {}", deps.paths.desktop_path.display());
    println!("  State:      {}", deps.paths.state_file.display());
    println!("  Launching AI-Hub GUI as regular user...");
    println!("====================================================================");
    let _ = io::stdout().flush();

    let checker = std::mem::replace(
        &mut deps.process_checker,
        Box::new(OsLinuxProcessChecker::new()),
    );
    let launcher = LinuxAppLauncher::with_components(checker, vec![deps.paths.bin_path.clone()]);
    let launch_msg = launcher.launch()?;
    println!("✓ {launch_msg}");
    let _ = io::stdout().flush();

    if deps.inside_spawned_terminal && io::stdin().is_terminal() {
        std::thread::sleep(Duration::from_millis(1200));
    }

    Ok(BootstrapOutcome::InstalledAndLaunched(launch_msg))
}

pub fn print_appimage_help() {
    println!("AI-Hub Desktop Gateway (Linux AppImage)");
    println!();
    println!("USAGE:");
    println!("    AI-Hub.AppImage [OPTIONS]");
    println!();
    println!("BEHAVIOR:");
    println!("    • First launch:      Opens a terminal, checks dependencies, runs the");
    println!("                         AI-Hub Linux installer (requesting sudo only when");
    println!("                         required), installs AI-Hub, and launches the GUI.");
    println!("    • Subsequent launch: Directly launches the installed AI-Hub GUI without");
    println!("                         opening a terminal, requesting sudo, or re-installing.");
    println!();
    println!("OPTIONS:");
    println!("    -h, --help           Show this help message");
    println!("    -v, --version        Show version");
    println!("    --check-install      Verify installation state without launching");
    println!("    First-run installer flags (-a/--all, -p/--providers, -y/--yes,");
    println!("    --confirm-unverified, --dry-run) are forwarded on initial setup.");
}

pub fn main_entry() -> i32 {
    let raw_args: Vec<String> = std::env::args().skip(1).collect();

    if raw_args.iter().any(|a| a == "--help" || a == "-h")
        && !raw_args.iter().any(|a| a == INTERNAL_FIRST_RUN_FLAG)
    {
        print_appimage_help();
        return 0;
    }
    if raw_args.iter().any(|a| a == "--version" || a == "-v") {
        println!("AI-Hub {}", env!("CARGO_PKG_VERSION"));
        return 0;
    }

    let paths = match LinuxAppImagePaths::from_env() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("[AI-HUB] {e}");
            return 1;
        }
    };

    if raw_args.iter().any(|a| a == "--check-install") {
        match verify_installation(&paths, std::env::consts::ARCH, DEFAULT_MIN_GUI_BINARY_BYTES) {
            InstallationVerifyStatus::Valid(meta) => {
                println!(
                    "INSTALLED: AI-Hub v{} ({}) at {}",
                    meta.app_version, meta.arch, meta.executable_path
                );
                return 0;
            }
            InstallationVerifyStatus::NeedsInstall { reason, .. } => {
                println!("NOT INSTALLED: {reason}");
                return 1;
            }
        }
    }

    // Drop privileges immediately if invoked via `sudo AI-Hub.AppImage` by a desktop user,
    // or refuse cleanly if executed as literal root without SUDO_USER.
    let runner: Arc<dyn LinuxCommandRunner> = Arc::new(OsLinuxCommandRunner::new());
    if runner.effective_uid() == 0 {
        let sudo_user = std::env::var("SUDO_USER")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && s != "root");
        if let Some(user) = sudo_user {
            eprintln!(
                "[AI-HUB] Refusing to run AI-Hub AppImage as root; please invoke as regular user '{user}' (sudo will be requested automatically only for privileged package installs)."
            );
        } else {
            eprintln!(
                "[AI-HUB] Refusing to run AI-Hub GUI or per-user setup as root. Please run as a regular desktop user."
            );
        }
        return 1;
    }

    let payload = match AppImagePayload::locate() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("[AI-HUB] {e}");
            return 1;
        }
    };

    let current_exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("ai-hub-appimage"));
    let system_query: Arc<dyn LinuxSystemQuery> =
        Arc::new(OsLinuxSystemQuery::with_runner(runner.clone()));
    let dep_checker = Arc::new(OsRuntimeDependencyChecker::new(
        runner.clone(),
        system_query,
    ));

    let inside_spawned_terminal = raw_args.iter().any(|a| a == INTERNAL_FIRST_RUN_FLAG)
        || std::env::var_os(ENV_SPAWNED_TERMINAL).is_some_and(|v| !v.is_empty());
    let force_terminal = std::env::var_os("AI_HUB_FORCE_TERMINAL").is_some_and(|v| !v.is_empty());
    let parent_lock_pid = std::env::var(ENV_LOCK_HELD_PID)
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok());
    let parent_lock_token = if inside_spawned_terminal {
        Some(std::env::var(ENV_LOCK_TOKEN).unwrap_or_default())
    } else {
        None
    };
    let dry_run_status_file = std::env::var_os(ENV_DRY_RUN_STATUS_FILE)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let hold_secs = std::env::var(ENV_TERMINAL_HOLD_SECS)
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(15);

    let deps = AppImageBootstrapDeps {
        paths,
        payload,
        arch: std::env::consts::ARCH.to_string(),
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        min_gui_bytes: DEFAULT_MIN_GUI_BINARY_BYTES,
        runner,
        dep_checker,
        terminal_launcher: Arc::new(OsTerminalLauncher),
        installer_executor: Arc::new(OsInstallerExecutor),
        process_checker: Box::new(OsLinuxProcessChecker::new()),
        stdio: StdioContext::detect(),
        force_terminal,
        inside_spawned_terminal,
        parent_lock_pid,
        parent_lock_token,
        dry_run_status_file,
        current_exe,
        terminal_hold_secs_on_error: hold_secs,
    };

    match run_bootstrap(deps, &raw_args) {
        Ok(BootstrapOutcome::LaunchedExisting(_))
        | Ok(BootstrapOutcome::InstalledAndLaunched(_))
        | Ok(BootstrapOutcome::DryRunCompleted) => 0,
        Err(e) => {
            eprintln!("[AI-HUB] {e}");
            1
        }
    }
}

/// Convenience helper checking whether any selected Linux provider requires root privileges.
pub fn plan_requires_root_on_linux(
    spec_sources: &[Option<crate::installer::catalog::InstallSource>],
) -> bool {
    spec_sources.iter().any(|src| {
        matches!(
            src,
            Some(crate::installer::catalog::InstallSource::LinuxPackage { .. })
        )
    })
}

/// Ensures `LinuxDetector` dependency remains linked cleanly from `appimage_bootstrap`.
pub fn _linux_detector_available() -> LinuxDetector {
    LinuxDetector::new()
}
