use super::{
    memory::parse_meminfo,
    snap::{is_snap_available, match_provider_against_snaps, query_installed_snaps},
    traits::RuntimePlatform,
};
use crate::domain::{
    discovery::{
        ApplicationSource, DiscoverySnapshot, DiscoveryStatus, InstalledApplication,
        MatchConfidence, ProviderDiscoveryResult,
    },
    error::RuntimeError,
    launch::{LaunchResult, LaunchStatus},
    lifecycle::{ProcessIdentity, ProcessOwnership},
    provider::{LaunchType, ProviderDefinition, ProviderId},
    ResourceSnapshot,
};
use crate::installer::platform::linux::{
    desktop_entry::{
        default_search_paths, default_xdg_application_dirs, find_desktop_entries_in_dirs,
        is_disallowed_non_gui_target, is_executable_file, is_native_elf_binary,
        validate_desktop_entry,
    },
    downloader::validate_elf64_appimage,
};
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProcessInspection {
    pub pid: u32,
    pub exists: bool,
    pub uid: Option<u32>,
    pub start_time_ticks: Option<u64>,
    pub comm: Option<String>,
    pub cmdline: Option<String>,
    pub exe_path: Option<String>,
    pub state: Option<char>,
    pub children: Vec<u32>,
}

pub fn parse_stat_starttime(stat_content: &str) -> Option<u64> {
    let rparen_idx = stat_content.rfind(')')?;
    let remainder = stat_content.get(rparen_idx + 1..)?.trim_start();
    // remainder tokens start at field 3 (state)
    // token 19 is field 22 (starttime)
    let tokens: Vec<&str> = remainder.split_whitespace().collect();
    if tokens.len() > 19 {
        tokens[19].parse::<u64>().ok()
    } else {
        None
    }
}

pub fn parse_stat_state(stat_content: &str) -> Option<char> {
    let rparen_idx = stat_content.rfind(')')?;
    let remainder = stat_content.get(rparen_idx + 1..)?.trim_start();
    remainder.chars().next()
}

pub trait ProcessLauncher: Send + Sync + std::fmt::Debug {
    fn spawn(&self, executable: &str, args: &[String]) -> Result<u32, RuntimeError>;
    fn is_running(&self, pid: u32) -> bool {
        if pid == 0 || pid > 4_194_304 {
            return false;
        }

        #[cfg(unix)]
        {
            let mut status: libc::c_int = 0;
            let res = unsafe { libc::waitpid(pid as libc::pid_t, &mut status, libc::WNOHANG) };
            if res == pid as libc::pid_t {
                return false;
            }
        }

        let proc_path = format!("/proc/{pid}");
        if !Path::new(&proc_path).exists() {
            return false;
        }

        if let Ok(stat) = std::fs::read_to_string(format!("{proc_path}/stat")) {
            if let Some(state) = parse_stat_state(&stat) {
                if state == 'Z' || state == 'X' {
                    return false;
                }
            }
        }

        true
    }
    fn inspect_process(&self, pid: u32) -> Result<ProcessInspection, RuntimeError>;
    fn read_snap_env_name(&self, _pid: u32) -> Option<String> {
        None
    }
    fn send_signal(&self, pid: u32, signal: i32) -> Result<(), RuntimeError>;
    fn get_current_uid(&self) -> u32;
    fn read_meminfo(&self) -> Result<String, RuntimeError>;
}

#[derive(Debug, Default)]
pub struct OsProcessLauncher;

impl ProcessLauncher for OsProcessLauncher {
    fn spawn(&self, executable: &str, args: &[String]) -> Result<u32, RuntimeError> {
        let mut cmd = std::process::Command::new(executable);
        cmd.args(args);
        cmd.stdin(std::process::Stdio::null());
        cmd.stdout(std::process::Stdio::null());
        cmd.stderr(std::process::Stdio::null());

        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            // Start each desktop app in its own session (setsid) with no controlling terminal so
            // apps that spawn interactive subshells (e.g. Claude Desktop's `/bin/bash -l -i`)
            // cannot trigger SIGTTIN/SIGTTOU job-control stops (`State: T`).
            // Safety: libc::setsid() is async-signal-safe between fork and exec.
            unsafe {
                cmd.pre_exec(|| {
                    if libc::setsid() == -1 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
        }

        let mut child = cmd.spawn().map_err(|e| {
            RuntimeError::LaunchFailed(format!("Failed to spawn process '{executable}': {e}"))
        })?;
        let pid = child.id();

        // Reap exited child handles asynchronously so stopped/closed apps do not persist as zombies.
        std::thread::spawn(move || {
            let _ = child.wait();
        });

        Ok(pid)
    }

    fn is_running(&self, pid: u32) -> bool {
        if pid == 0 || pid > 4_194_304 {
            return false;
        }

        #[cfg(unix)]
        {
            let mut status: libc::c_int = 0;
            let res = unsafe { libc::waitpid(pid as libc::pid_t, &mut status, libc::WNOHANG) };
            if res == pid as libc::pid_t {
                return false;
            }
        }

        let proc_path = format!("/proc/{pid}");
        if !Path::new(&proc_path).exists() {
            return false;
        }

        if let Ok(stat) = std::fs::read_to_string(format!("{proc_path}/stat")) {
            if let Some(state) = parse_stat_state(&stat) {
                if state == 'Z' || state == 'X' {
                    return false;
                }
            }
        }

        true
    }

    fn inspect_process(&self, pid: u32) -> Result<ProcessInspection, RuntimeError> {
        let proc_path = format!("/proc/{pid}");
        if !Path::new(&proc_path).exists() {
            return Ok(ProcessInspection {
                pid,
                exists: false,
                ..Default::default()
            });
        }

        #[cfg(unix)]
        let uid = std::fs::metadata(&proc_path)
            .map(|m| std::os::unix::fs::MetadataExt::uid(&m))
            .ok();
        #[cfg(not(unix))]
        let uid = None;

        let comm = std::fs::read_to_string(format!("{proc_path}/comm"))
            .map(|s| s.trim().to_string())
            .ok();

        let cmdline = std::fs::read(format!("{proc_path}/cmdline"))
            .map(|bytes| {
                String::from_utf8_lossy(&bytes)
                    .replace('\0', " ")
                    .trim()
                    .to_string()
            })
            .ok();

        let exe_path = std::fs::read_link(format!("{proc_path}/exe"))
            .map(|p| p.to_string_lossy().to_string())
            .ok();

        let stat_content = std::fs::read_to_string(format!("{proc_path}/stat")).ok();
        let start_time_ticks = stat_content.as_deref().and_then(parse_stat_starttime);
        let state = stat_content.as_deref().and_then(parse_stat_state);

        let mut children = Vec::new();
        if let Ok(children_str) =
            std::fs::read_to_string(format!("{proc_path}/task/{pid}/children"))
        {
            for tok in children_str.split_whitespace() {
                if let Ok(child_pid) = tok.parse::<u32>() {
                    children.push(child_pid);
                }
            }
        }

        Ok(ProcessInspection {
            pid,
            exists: true,
            uid,
            start_time_ticks,
            comm,
            cmdline,
            exe_path,
            state,
            children,
        })
    }

    fn read_snap_env_name(&self, pid: u32) -> Option<String> {
        let bytes = std::fs::read(format!("/proc/{pid}/environ")).ok()?;
        let mut snap_name = None;
        for entry in bytes.split(|&b| b == 0) {
            let s = String::from_utf8_lossy(entry);
            if let Some(val) = s.strip_prefix("SNAP_INSTANCE_NAME=") {
                if !val.is_empty() {
                    return Some(val.to_string());
                }
            } else if let Some(val) = s.strip_prefix("SNAP_NAME=") {
                if !val.is_empty() {
                    snap_name = Some(val.to_string());
                }
            }
        }
        snap_name
    }

    fn send_signal(&self, pid: u32, _signal: i32) -> Result<(), RuntimeError> {
        if pid == 0 || pid > 4_194_304 {
            return Err(RuntimeError::Internal(format!(
                "Refusing to signal invalid process PID {pid}"
            )));
        }

        #[cfg(unix)]
        {
            let ret = unsafe { libc::kill(pid as libc::pid_t, _signal) };
            if ret == 0 {
                // If the process is a leader of its own process group, deliver signal to group as well
                let pgrp = unsafe { libc::getpgid(pid as libc::pid_t) };
                let my_pgrp = unsafe { libc::getpgrp() };
                if pgrp == pid as libc::pid_t && pgrp != my_pgrp {
                    unsafe { libc::kill(-pgrp, _signal) };
                }
                Ok(())
            } else {
                let err = std::io::Error::last_os_error();
                if err.raw_os_error() == Some(libc::ESRCH) {
                    // Process already terminated
                    Ok(())
                } else {
                    Err(RuntimeError::ShutdownFailed(format!(
                        "Failed to send signal {_signal} to PID {pid}: {err}"
                    )))
                }
            }
        }
        #[cfg(not(unix))]
        {
            Err(RuntimeError::PlatformNotSupported(
                "Signal delivery is only supported on Unix systems".to_string(),
            ))
        }
    }

    fn get_current_uid(&self) -> u32 {
        #[cfg(unix)]
        {
            unsafe { libc::getuid() }
        }
        #[cfg(not(unix))]
        {
            0
        }
    }

    fn read_meminfo(&self) -> Result<String, RuntimeError> {
        std::fs::read_to_string("/proc/meminfo")
            .map_err(|e| RuntimeError::Internal(format!("Failed to read /proc/meminfo: {e}")))
    }
}

pub struct LinuxRuntime {
    launcher: Box<dyn ProcessLauncher>,
}

impl LinuxRuntime {
    pub fn new() -> Self {
        Self {
            launcher: Box::new(OsProcessLauncher),
        }
    }

    pub fn with_launcher(launcher: Box<dyn ProcessLauncher>) -> Self {
        Self { launcher }
    }

    fn resume_if_job_stopped(&self, pid: u32) {
        let is_stopped = self
            .launcher
            .inspect_process(pid)
            .ok()
            .and_then(|i| i.state)
            .is_some_and(|s| s == 'T' || s == 't');
        if is_stopped {
            #[cfg(unix)]
            let _ = self.launcher.send_signal(pid, libc::SIGCONT);
            #[cfg(not(unix))]
            let _ = self.launcher.send_signal(pid, 18);
        }
    }

    fn force_kill_and_wait(&self, pid: u32) -> Result<bool, RuntimeError> {
        self.resume_if_job_stopped(pid);
        #[cfg(unix)]
        self.launcher.send_signal(pid, libc::SIGKILL)?;
        #[cfg(not(unix))]
        self.launcher.send_signal(pid, 9)?;

        let force_deadline = Duration::from_secs(3);
        let force_start = Instant::now();
        while force_start.elapsed() < force_deadline {
            if !self.launcher.is_running(pid) {
                return Ok(false);
            }
            std::thread::sleep(Duration::from_millis(50));
        }

        if !self.launcher.is_running(pid) {
            Ok(false)
        } else {
            Err(RuntimeError::ShutdownTimeout(format!(
                "Process PID {pid} did not terminate within force-kill timeout after SIGKILL"
            )))
        }
    }
}

impl Default for LinuxRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for LinuxRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LinuxRuntime")
            .field("launcher", &self.launcher)
            .finish()
    }
}

impl RuntimePlatform for LinuxRuntime {
    fn name(&self) -> &'static str {
        "linux"
    }

    fn discover_all_applications(
        &self,
        providers: &[ProviderDefinition],
    ) -> Result<DiscoverySnapshot, RuntimeError> {
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);

        if !is_snap_available() {
            let results = providers
                .iter()
                .map(|p| {
                    if let Some((_app, disc)) = discover_non_snap_provider(p) {
                        disc
                    } else {
                        ProviderDiscoveryResult {
                            provider_id: p.id,
                            status: DiscoveryStatus::Unavailable,
                            match_confidence: MatchConfidence::None,
                            source: None,
                            matched_package: None,
                            version: None,
                            executable_path: None,
                            details: Some(
                                "Snap command-line tooling is not installed or available on this system"
                                    .to_string(),
                            ),
                        }
                    }
                })
                .collect();

            return Ok(DiscoverySnapshot {
                is_snap_available: false,
                scanned_at_ms: now_ms,
                total_packages_scanned: 0,
                results,
                diagnostics: Some("Snap tooling unavailable in PATH".to_string()),
                platform: Some("linux".to_string()),
            });
        }

        // Query Snap metadata with bounded timeout (15s to tolerate system load on constrained hosts)
        match query_installed_snaps(Duration::from_secs(15)) {
            Ok(packages) => {
                let results = providers
                    .iter()
                    .map(|p| {
                        let snap_res = match_provider_against_snaps(p, &packages);
                        if matches!(
                            snap_res.status,
                            DiscoveryStatus::Confirmed | DiscoveryStatus::Ambiguous
                        ) {
                            snap_res
                        } else if let Some((_app, non_snap_res)) = discover_non_snap_provider(p) {
                            non_snap_res
                        } else {
                            snap_res
                        }
                    })
                    .collect();

                Ok(DiscoverySnapshot {
                    is_snap_available: true,
                    scanned_at_ms: now_ms,
                    total_packages_scanned: packages.len(),
                    results,
                    diagnostics: None,
                    platform: Some("linux".to_string()),
                })
            }
            Err(e) => {
                let error_desc = e.to_string();
                let results = providers
                    .iter()
                    .map(|p| {
                        if let Some((_app, non_snap_res)) = discover_non_snap_provider(p) {
                            non_snap_res
                        } else {
                            ProviderDiscoveryResult {
                                provider_id: p.id,
                                status: DiscoveryStatus::Failed,
                                match_confidence: MatchConfidence::None,
                                source: None,
                                matched_package: None,
                                version: None,
                                executable_path: None,
                                details: Some(format!("Snap discovery query failed: {error_desc}")),
                            }
                        }
                    })
                    .collect();

                Ok(DiscoverySnapshot {
                    is_snap_available: true,
                    scanned_at_ms: now_ms,
                    total_packages_scanned: 0,
                    results,
                    diagnostics: Some(error_desc),
                    platform: Some("linux".to_string()),
                })
            }
        }
    }

    fn detect_application(
        &self,
        provider: &ProviderDefinition,
    ) -> Result<Option<InstalledApplication>, RuntimeError> {
        // First, check Snap metadata if snap is available
        if is_snap_available() {
            if let Ok(packages) = query_installed_snaps(Duration::from_secs(15)) {
                let match_result = match_provider_against_snaps(provider, &packages);
                if match_result.status == DiscoveryStatus::Confirmed {
                    if let Some(pkg_name) = match_result.matched_package {
                        let exe_path = match_result
                            .executable_path
                            .unwrap_or_else(|| format!("/snap/bin/{pkg_name}"));

                        return Ok(Some(InstalledApplication {
                            provider_id: provider.id,
                            display_name: provider.name.clone(),
                            version: match_result.version,
                            launch_type: LaunchType::Snap,
                            executable_path: exe_path,
                            launch_args: Vec::new(),
                            icon_path: None,
                            package_id: Some(pkg_name),
                        }));
                    }
                } else if match_result.status == DiscoveryStatus::Ambiguous {
                    return Err(RuntimeError::AmbiguousMatch(format!(
                        "Ambiguous snap package match for {}: {:?}",
                        provider.name, match_result.matched_package
                    )));
                }
            }
        }

        // Next, discover installed non-Snap GUI apps (.desktop entries, Claude Desktop APT/ELF, Kimi AppImage)
        if let Some((app, _disc)) = discover_non_snap_provider(provider) {
            return Ok(Some(app));
        }

        // Fallback: check candidate executables directly (only absolute non-CLI paths to prevent CWD/CLI hijacking)
        for exe in &provider.candidate_executables {
            let p = Path::new(exe);
            if p.is_absolute()
                && p.exists()
                && !is_disallowed_non_gui_target(exe, Some(p), provider.id)
            {
                return Ok(Some(InstalledApplication {
                    provider_id: provider.id,
                    display_name: provider.name.clone(),
                    version: None,
                    launch_type: if exe.starts_with("/snap/") {
                        LaunchType::Snap
                    } else {
                        LaunchType::Executable
                    },
                    executable_path: exe.clone(),
                    launch_args: Vec::new(),
                    icon_path: None,
                    package_id: provider.candidate_snap_names.first().cloned(),
                }));
            }
        }

        Ok(None)
    }

    fn launch_application(&self, app: &InstalledApplication) -> Result<LaunchResult, RuntimeError> {
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);

        // Security check: executable path must be absolute
        let exe_path = Path::new(&app.executable_path);
        if !exe_path.is_absolute() {
            return Err(RuntimeError::InvalidLaunchTarget(format!(
                "Executable path must be absolute: {}",
                app.executable_path
            )));
        }

        // Safety allowlist based on launch type
        match app.launch_type {
            LaunchType::Snap => {
                if !app.executable_path.starts_with("/snap/") {
                    return Err(RuntimeError::InvalidLaunchTarget(format!(
                        "Snap executable path must reside under /snap/: {}",
                        app.executable_path
                    )));
                }
            }
            LaunchType::Executable | LaunchType::AppImage | LaunchType::DesktopEntry => {
                // Ensure no shell command injection in executable path
                if app.executable_path.contains(';')
                    || app.executable_path.contains('|')
                    || app.executable_path.contains('&')
                    || app.executable_path.contains('`')
                    || app.executable_path.contains('$')
                {
                    return Err(RuntimeError::InvalidLaunchTarget(format!(
                        "Executable path contains invalid characters: {}",
                        app.executable_path
                    )));
                }
            }
            LaunchType::WindowsApp => {
                return Err(RuntimeError::PlatformNotSupported(
                    "Windows applications cannot be launched on Linux runtime".to_string(),
                ));
            }
        }

        if !exe_path.exists() {
            return Err(RuntimeError::LaunchFailed(format!(
                "Target executable not found on filesystem: {}",
                app.executable_path
            )));
        }

        // Spawn child process through launcher
        let pid = self
            .launcher
            .spawn(&app.executable_path, &app.launch_args)?;

        let inspection = self.launcher.inspect_process(pid).ok();
        let start_time_ticks = inspection.as_ref().and_then(|i| i.start_time_ticks);

        let proc_name = exe_path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| app.executable_path.clone());

        let proc_identity = ProcessIdentity {
            pid,
            process_name: proc_name,
            start_time_ms: Some(now_ms),
            start_time_ticks,
            executable_path: Some(app.executable_path.clone()),
            ownership: ProcessOwnership::StartedByAIHub,
        };

        // Check whether process is alive
        let status = if self.launcher.is_running(pid) {
            LaunchStatus::Running
        } else {
            LaunchStatus::LaunchRequested
        };

        Ok(LaunchResult {
            provider_id: app.provider_id,
            status,
            process: Some(proc_identity),
            details: Some(format!(
                "Application successfully spawned via {} with PID {}",
                match app.launch_type {
                    LaunchType::Snap => "Snap",
                    LaunchType::AppImage => "AppImage",
                    LaunchType::DesktopEntry => "Desktop Launcher",
                    LaunchType::Executable => "Native Executable",
                    LaunchType::WindowsApp => "OS Launcher",
                },
                pid
            )),
            launched_at_ms: now_ms,
        })
    }

    fn is_process_running(&self, process: &ProcessIdentity) -> Result<bool, RuntimeError> {
        if !self.launcher.is_running(process.pid) {
            return Ok(false);
        }
        if let Some(recorded_ticks) = process.start_time_ticks {
            if let Ok(inspection) = self.launcher.inspect_process(process.pid) {
                if inspection.start_time_ticks != Some(recorded_ticks) {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    fn stop_process(
        &self,
        process: &ProcessIdentity,
        graceful_timeout_secs: u32,
        allow_force: bool,
    ) -> Result<bool, RuntimeError> {
        if !process.ownership.can_terminate() {
            return Err(RuntimeError::ProcessOwnershipUnknown(format!(
                "Cannot stop process PID {}: ownership {:?} is not authorized for termination",
                process.pid, process.ownership
            )));
        }

        if !self.launcher.is_running(process.pid) {
            return Ok(true);
        }

        if graceful_timeout_secs == 0 && allow_force {
            return self.force_kill_and_wait(process.pid);
        }

        // Phase 1: Resume any job-control-stopped process (`State: T`) so termination signals are
        // delivered immediately instead of remaining queued, then send SIGTERM (signal 15).
        self.resume_if_job_stopped(process.pid);
        self.launcher.send_signal(process.pid, 15)?;

        let start = Instant::now();
        // Allocate up to 75% of graceful timeout for Phase 1 (SIGTERM), reserving at least 1.5s
        let total_secs = graceful_timeout_secs.max(3) as u64;
        let phase1_ms = ((total_secs * 1000) * 3 / 4).max(1500);
        let phase1_timeout = Duration::from_millis(phase1_ms);

        while start.elapsed() < phase1_timeout {
            if !self.launcher.is_running(process.pid) {
                return Ok(true);
            }
            std::thread::sleep(Duration::from_millis(100));
        }

        // Phase 2: If still running, the application (e.g. Electron apps that intercept window close
        // with preventDefault to minimize to tray) did not exit on SIGTERM.
        // Deliver SIGQUIT (signal 3) for graceful quit without SIGKILL.
        if self.launcher.is_running(process.pid) {
            self.resume_if_job_stopped(process.pid);
            let _ = self.launcher.send_signal(process.pid, 3);
        }

        let total_timeout = Duration::from_secs(total_secs);
        while start.elapsed() < total_timeout {
            if !self.launcher.is_running(process.pid) {
                return Ok(true);
            }
            std::thread::sleep(Duration::from_millis(100));
        }

        if !self.launcher.is_running(process.pid) {
            return Ok(true);
        }

        if allow_force {
            return self.force_kill_and_wait(process.pid);
        }

        Err(RuntimeError::ShutdownTimeout(format!(
            "Process PID {} did not terminate within {} seconds after graceful termination signals",
            process.pid, graceful_timeout_secs
        )))
    }

    fn validate_process(
        &self,
        process: &ProcessIdentity,
        provider: &ProviderDefinition,
    ) -> Result<bool, RuntimeError> {
        if !self.launcher.is_running(process.pid) {
            return Ok(false);
        }

        let inspection = self.launcher.inspect_process(process.pid)?;
        if !inspection.exists {
            return Ok(false);
        }

        // 1. UID verification: must match current user UID
        let current_uid = self.launcher.get_current_uid();
        if inspection.uid != Some(current_uid) {
            return Err(RuntimeError::ProcessVerificationFailed(format!(
                "Process PID {} has UID {:?}, which does not match current user UID {}",
                process.pid, inspection.uid, current_uid
            )));
        }

        // 2. Start time verification: detect PID recycling
        if let Some(expected_ticks) = process.start_time_ticks {
            if inspection.start_time_ticks != Some(expected_ticks) {
                return Err(RuntimeError::ProcessVerificationFailed(format!(
                    "Process PID {} start time ticks ({:?}) do not match recorded ticks ({}) - PID reuse detected",
                    process.pid, inspection.start_time_ticks, expected_ticks
                )));
            }
        }

        // 3. Provider identity matching
        let matches =
            is_process_matching_provider(&inspection, provider, process.executable_path.as_deref());

        if !matches {
            let is_tracked_snap = process
                .executable_path
                .as_deref()
                .is_some_and(|p| p.starts_with("/snap/"));
            let is_bootstrap_exe = inspection.exe_path.is_none()
                || inspection
                    .exe_path
                    .as_deref()
                    .and_then(|p| Path::new(p).file_name().and_then(|n| n.to_str()))
                    .is_some_and(|n| {
                        matches!(
                            n.to_lowercase().as_str(),
                            "snap"
                                | "snap-confine"
                                | "snap-exec"
                                | "snapctl"
                                | "snapd"
                                | "bash"
                                | "sh"
                                | "dash"
                        )
                    });

            if is_tracked_snap && is_bootstrap_exe && process.start_time_ticks.is_some() {
                if let Some(env_snap) = self.launcher.read_snap_env_name(process.pid) {
                    if provider
                        .candidate_snap_names
                        .iter()
                        .any(|cand| cand.eq_ignore_ascii_case(&env_snap))
                    {
                        return Ok(true);
                    }
                }

                // During kernel execve (e.g. snap-exec -> bash command-chain), /proc/<pid>/cmdline
                // and environ can briefly appear empty. Because UID and creation ticks already passed,
                // report Unresolved (Internal) instead of hard IdentityMismatch so state isn't corrupted.
                if inspection
                    .cmdline
                    .as_deref()
                    .map(str::trim)
                    .unwrap_or("")
                    .is_empty()
                {
                    return Err(RuntimeError::Internal(format!(
                        "Process PID {} cmdline temporarily unavailable during Snap execve transition",
                        process.pid
                    )));
                }
            }

            return Err(RuntimeError::ProcessVerificationFailed(format!(
                "Process PID {} (comm: {:?}, exe: {:?}) does not match provider definition {}",
                process.pid,
                inspection.comm,
                inspection.exe_path,
                provider.id.as_str()
            )));
        }

        Ok(true)
    }

    fn get_system_resources(&self) -> Result<ResourceSnapshot, RuntimeError> {
        let meminfo_text = self.launcher.read_meminfo()?;
        let sys_mem = parse_meminfo(&meminfo_text)?;

        let total_mb = sys_mem.total_bytes / (1024 * 1024);
        let available_mb = sys_mem.available_bytes / (1024 * 1024);
        let _used_mb = sys_mem.used_bytes / (1024 * 1024);
        let used_pct = if sys_mem.total_bytes > 0 {
            (sys_mem.used_bytes as f64 / sys_mem.total_bytes as f64) * 100.0
        } else {
            0.0
        };

        let (warning, message) = if available_mb < 512 || used_pct >= 85.0 {
            (
                true,
                Some(format!(
                    "Resource Saver advisory: memory pressure detected ({:.1}% used, {} MB available of {} MB total)",
                    used_pct, available_mb, total_mb
                )),
            )
        } else {
            (false, None)
        };

        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);

        Ok(ResourceSnapshot {
            is_available: true,
            diagnostics: Some("System memory parsed from /proc/meminfo".to_string()),
            system_memory: Some(sys_mem),
            memory_pressure_warning: warning,
            memory_pressure_message: message,
            platform: Some("linux".to_string()),
            timestamp_ms: now_ms,
            ..Default::default()
        })
    }
}

fn query_dpkg_version(package: &str) -> Option<String> {
    let output = std::process::Command::new("dpkg-query")
        .args(["-W", "-f=${Status}\t${Version}\n", package])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let (status, ver) = stdout.trim().split_once('\t')?;
    if status.contains("install ok installed") && !ver.is_empty() {
        Some(ver.to_string())
    } else {
        None
    }
}

fn kimi_user_appimage_dir() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
        let trimmed = xdg.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join("ai-hub/apps/kimi");
        }
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
    PathBuf::from(home).join(".local/share/ai-hub/apps/kimi")
}

/// Discovers Linux desktop applications installed outside Snap (.desktop launchers,
/// official Anthropic Claude Desktop APT/ELF binary, and per-user Kimi AppImage bundles).
pub fn discover_non_snap_provider(
    provider: &ProviderDefinition,
) -> Option<(InstalledApplication, ProviderDiscoveryResult)> {
    let search_paths = default_search_paths();
    let app_dirs = default_xdg_application_dirs();
    let desktop_entries = find_desktop_entries_in_dirs(&provider.candidate_desktop_ids, &app_dirs);

    for entry in desktop_entries {
        if let Ok(resolved) = validate_desktop_entry(&entry, &search_paths, provider.id) {
            // Skip Snap desktop entries here so Snap packages keep Snap metadata precedence when active.
            let path_str = entry.path.to_string_lossy();
            let res_str = resolved.to_string_lossy();
            if path_str.contains("/snapd/desktop/applications/") || res_str.starts_with("/snap/") {
                continue;
            }

            if provider.id == ProviderId::Claude && !is_native_elf_binary(&resolved) {
                continue;
            }

            let is_appimage = res_str.to_lowercase().ends_with(".appimage");
            if is_appimage
                && validate_elf64_appimage(&resolved, std::env::consts::ARCH, 64).is_err()
            {
                continue;
            }

            let (launch_type, source) = if is_appimage {
                (LaunchType::AppImage, ApplicationSource::AppImage)
            } else {
                (LaunchType::DesktopEntry, ApplicationSource::DesktopEntry)
            };

            let version = entry.version.clone().or_else(|| {
                if provider.id == ProviderId::Claude {
                    query_dpkg_version("claude-desktop")
                } else {
                    None
                }
            });

            let matched_package = if provider.id == ProviderId::Claude {
                Some("claude-desktop".to_string())
            } else if is_appimage {
                resolved
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(|s| s.to_string())
                    .or_else(|| Some(entry.desktop_id.clone()))
            } else {
                Some(entry.desktop_id.clone())
            };

            let exe_string = resolved.to_string_lossy().to_string();
            let details = format!(
                "Detected {} GUI via desktop entry '{}'",
                provider.name,
                entry.path.display()
            );

            let app = InstalledApplication {
                provider_id: provider.id,
                display_name: provider.name.clone(),
                version: version.clone(),
                launch_type,
                executable_path: exe_string.clone(),
                launch_args: Vec::new(),
                icon_path: entry.icon.clone(),
                package_id: matched_package.clone(),
            };

            let disc = ProviderDiscoveryResult {
                provider_id: provider.id,
                status: DiscoveryStatus::Confirmed,
                match_confidence: MatchConfidence::Confirmed,
                source: Some(source),
                matched_package,
                version,
                executable_path: Some(exe_string),
                details: Some(details),
            };

            return Some((app, disc));
        }
    }

    // Fallback direct path checks for Claude Desktop official APT binary & Kimi per-user AppImage.
    if provider.id == ProviderId::Claude {
        for cand in [
            "/usr/bin/claude-desktop",
            "/usr/lib/claude-desktop/claude-desktop",
            "/usr/local/bin/claude-desktop",
        ] {
            let p = Path::new(cand);
            if is_executable_file(p) && is_native_elf_binary(p) {
                let exe_string = p.to_string_lossy().to_string();
                let version = query_dpkg_version("claude-desktop");
                let pkg = Some("claude-desktop".to_string());
                let details = format!("Detected Claude Desktop native binary at {exe_string}");
                return Some((
                    InstalledApplication {
                        provider_id: ProviderId::Claude,
                        display_name: provider.name.clone(),
                        version: version.clone(),
                        launch_type: LaunchType::DesktopEntry,
                        executable_path: exe_string.clone(),
                        launch_args: Vec::new(),
                        icon_path: None,
                        package_id: pkg.clone(),
                    },
                    ProviderDiscoveryResult {
                        provider_id: ProviderId::Claude,
                        status: DiscoveryStatus::Confirmed,
                        match_confidence: MatchConfidence::Confirmed,
                        source: Some(ApplicationSource::DesktopEntry),
                        matched_package: pkg,
                        version,
                        executable_path: Some(exe_string),
                        details: Some(details),
                    },
                ));
            }
        }
    } else if provider.id == ProviderId::Kimi {
        let dir = kimi_user_appimage_dir();
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                let name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default();
                if !name.starts_with('.')
                    && name.to_lowercase().ends_with(".appimage")
                    && is_executable_file(&path)
                    && validate_elf64_appimage(&path, std::env::consts::ARCH, 64).is_ok()
                {
                    let exe_string = path.to_string_lossy().to_string();
                    let pkg = Some(name.to_string());
                    let details = format!("Detected Kimi AppImage at {exe_string}");
                    return Some((
                        InstalledApplication {
                            provider_id: ProviderId::Kimi,
                            display_name: provider.name.clone(),
                            version: Some("0.1.4".to_string()),
                            launch_type: LaunchType::AppImage,
                            executable_path: exe_string.clone(),
                            launch_args: Vec::new(),
                            icon_path: None,
                            package_id: pkg.clone(),
                        },
                        ProviderDiscoveryResult {
                            provider_id: ProviderId::Kimi,
                            status: DiscoveryStatus::Confirmed,
                            match_confidence: MatchConfidence::Confirmed,
                            source: Some(ApplicationSource::AppImage),
                            matched_package: pkg,
                            version: Some("0.1.4".to_string()),
                            executable_path: Some(exe_string),
                            details: Some(details),
                        },
                    ));
                }
            }
        }
    }

    None
}

fn is_cli_or_non_desktop_process(inspection: &ProcessInspection, provider_id: ProviderId) -> bool {
    let exe_lower = inspection
        .exe_path
        .as_deref()
        .map(str::to_lowercase)
        .unwrap_or_default();
    let cmd_lower = inspection
        .cmdline
        .as_deref()
        .map(str::to_lowercase)
        .unwrap_or_default();
    let comm_lower = inspection
        .comm
        .as_deref()
        .map(str::to_lowercase)
        .unwrap_or_default();

    let is_node_cli = exe_lower.contains("/.nvm/")
        || exe_lower.contains("/node_modules/")
        || cmd_lower.contains("/.nvm/")
        || cmd_lower.contains("/node_modules/")
        || cmd_lower.contains("@anthropic-ai/claude-code")
        || cmd_lower.contains("@google/gemini-cli");

    if is_node_cli
        && !exe_lower.contains("/snap/")
        && !exe_lower.contains("/usr/lib/claude-desktop/")
        && !exe_lower.ends_with(".appimage")
    {
        return true;
    }

    if provider_id == ProviderId::Claude {
        let is_claude_desktop = exe_lower.contains("claude-desktop")
            || exe_lower.contains("/usr/lib/claude-desktop/")
            || cmd_lower.contains("claude-desktop")
            || cmd_lower.contains("com.anthropic.claude")
            || comm_lower == "claude-desktop";
        if !is_claude_desktop && (comm_lower == "claude" || exe_lower.ends_with("/claude")) {
            return true;
        }
    }

    if provider_id == ProviderId::Gemini {
        let is_gemini_desktop = exe_lower.contains("/snap/gemini-desktop")
            || exe_lower.contains("gemini-desktop")
            || cmd_lower.contains("gemini-desktop")
            || comm_lower == "gemini-desktop";
        if !is_gemini_desktop && (comm_lower == "gemini" || exe_lower.ends_with("/gemini")) {
            return true;
        }
    }

    false
}

pub fn is_process_matching_provider(
    inspection: &ProcessInspection,
    provider: &ProviderDefinition,
    recorded_exe_path: Option<&str>,
) -> bool {
    if is_cli_or_non_desktop_process(inspection, provider.id) {
        return false;
    }

    let mut candidates = Vec::new();
    for snap in &provider.candidate_snap_names {
        candidates.push(snap.to_lowercase());
    }
    for exe in &provider.candidate_executables {
        let lower = exe.to_lowercase();
        if (provider.id == ProviderId::Claude && lower == "claude")
            || (provider.id == ProviderId::Gemini && lower == "gemini")
        {
            continue;
        }
        candidates.push(lower);
    }
    match provider.id {
        ProviderId::Claude => {
            candidates.push("claude-desktop".to_string());
            candidates.push("com.anthropic.claude".to_string());
        }
        ProviderId::Kimi => {
            candidates.push("kimi-desktop-linux".to_string());
            candidates.push("kimi_0.1.4_amd64.appimage".to_string());
        }
        ProviderId::ChatGPT => {
            candidates.push("chatgpt-desktop-linux".to_string());
        }
        _ => {}
    }
    if provider.id != ProviderId::Claude && provider.id != ProviderId::Gemini {
        candidates.push(provider.id.as_str().to_lowercase());
    }

    // 1. Check comm
    if let Some(comm) = &inspection.comm {
        let comm_lower = comm.to_lowercase();
        for cand in &candidates {
            if comm_lower == *cand || (comm_lower.len() == 15 && cand.starts_with(&comm_lower)) {
                return true;
            }
        }
    }

    // 2. Check exe_path
    if let Some(exe_str) = &inspection.exe_path {
        let exe_lower = exe_str.to_lowercase();
        let exe_path = Path::new(exe_str);
        if let Some(file_name) = exe_path.file_name().and_then(|f| f.to_str()) {
            let file_lower = file_name.to_lowercase();
            for cand in &candidates {
                if file_lower == *cand {
                    return true;
                }
            }
            if provider.id == ProviderId::Kimi
                && file_lower.contains("kimi")
                && file_lower.ends_with(".appimage")
            {
                return true;
            }
        }
        for snap in &provider.candidate_snap_names {
            let snap_marker = format!("/snap/{}/", snap.to_lowercase());
            let snap_bin_marker = format!("/snap/bin/{}", snap.to_lowercase());
            if exe_lower.contains(&snap_marker) || exe_lower.contains(&snap_bin_marker) {
                return true;
            }
        }
        if provider.id == ProviderId::Claude && exe_lower.contains("/usr/lib/claude-desktop/") {
            return true;
        }
        if provider.id == ProviderId::Kimi && exe_lower.contains("/.mount_kimi") {
            return true;
        }
        if let Some(recorded) = recorded_exe_path {
            if exe_str == recorded {
                return true;
            }
        }
    }

    // 3. Check cmdline
    if let Some(cmdline) = &inspection.cmdline {
        let cmdline_lower = cmdline.to_lowercase();
        if provider.id == ProviderId::Claude
            && (cmdline_lower.contains("/usr/lib/claude-desktop/")
                || cmdline_lower.contains("com.anthropic.claude"))
        {
            return true;
        }
        if provider.id == ProviderId::Kimi && cmdline_lower.contains("/.mount_kimi") {
            return true;
        }
        for snap in &provider.candidate_snap_names {
            let snap_marker = format!("/snap/{}/", snap.to_lowercase());
            let snap_bin_marker = format!("/snap/bin/{}", snap.to_lowercase());
            if cmdline_lower.contains(&snap_marker) || cmdline_lower.contains(&snap_bin_marker) {
                return true;
            }
        }
        for cand in &candidates {
            let tokens = cmdline_lower.split_whitespace();
            for tok in tokens {
                let tok_path = Path::new(tok);
                if let Some(name) = tok_path.file_name().and_then(|n| n.to_str()) {
                    if name == cand {
                        return true;
                    }
                }
            }
        }

        // Match Snap confinement/execution bootstrap stages (snap -> snap-confine -> snap-exec)
        // where /proc/<pid>/exe may be unreadable (setuid snap-confine) or point to snapctl/snapd
        // and cmdline passes the snap security tag / app identifier (e.g. snap.<name>.<app>).
        let is_snap_launcher_comm = matches!(
            inspection.comm.as_deref().map(str::to_lowercase).as_deref(),
            Some("snap" | "snap-confine" | "snap-exec")
        );
        let is_snap_launcher_exe = inspection
            .exe_path
            .as_deref()
            .and_then(|p| Path::new(p).file_name().and_then(|n| n.to_str()))
            .map(|n| {
                matches!(
                    n.to_lowercase().as_str(),
                    "snap" | "snap-confine" | "snap-exec" | "snapctl" | "snapd"
                )
            })
            .unwrap_or(false);
        let mut cmd_tokens = cmdline_lower.split_whitespace();
        let first_cmd_tok_is_snap = cmd_tokens
            .next()
            .and_then(|t| Path::new(t).file_name().and_then(|n| n.to_str()))
            .map(|n| {
                matches!(n, "snap" | "snap-confine" | "snap-exec")
                    || provider
                        .candidate_snap_names
                        .iter()
                        .any(|s| s.eq_ignore_ascii_case(n))
            })
            .unwrap_or(false);

        if (is_snap_launcher_comm || is_snap_launcher_exe) && first_cmd_tok_is_snap {
            for tok in cmd_tokens {
                for snap in &provider.candidate_snap_names {
                    let snap_lower = snap.to_lowercase();
                    let snap_tag = format!("snap.{snap_lower}");
                    let snap_tag_prefix = format!("snap.{snap_lower}.");
                    let app_prefix = format!("{snap_lower}.");
                    if tok == snap_tag
                        || tok.starts_with(&snap_tag_prefix)
                        || tok == snap_lower
                        || tok.starts_with(&app_prefix)
                    {
                        return true;
                    }
                }
            }
        }
    }

    false
}
