use crate::installer::{
    platform::linux::desktop_entry::default_search_paths, ui::spinner::SpinnerPauseGuard,
};
use std::io::{IsTerminal, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

/// Captured result of running an external Linux system command cleanly via argument vectors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutput {
    pub status_code: Option<i32>,
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
    pub error: Option<String>,
}

impl CommandOutput {
    pub fn failure(code: Option<i32>, message: impl Into<String>) -> Self {
        let msg = message.into();
        Self {
            status_code: code,
            success: false,
            stdout: String::new(),
            stderr: msg.clone(),
            timed_out: false,
            error: Some(msg),
        }
    }

    pub fn combined_summary(&self) -> String {
        let mut parts = Vec::new();
        if let Some(err) = &self.error {
            parts.push(err.trim().to_string());
        }
        let stderr = self.stderr.trim();
        if !stderr.is_empty() && !parts.iter().any(|p| p == stderr) {
            parts.push(stderr.to_string());
        }
        let stdout = self.stdout.trim();
        if parts.is_empty() && !stdout.is_empty() {
            parts.push(stdout.to_string());
        }
        parts.join("; ")
    }
}

/// Checks whether a command output failed due to missing permissions or cancelled authentication.
pub fn is_permission_failure(output: &CommandOutput) -> bool {
    if matches!(output.status_code, Some(126) | Some(127))
        && output.stderr.to_lowercase().contains("permission")
    {
        return true;
    }

    let combined = format!(
        "{} {} {}",
        output.error.as_deref().unwrap_or(""),
        output.stderr,
        output.stdout
    )
    .to_lowercase();

    const MARKERS: &[&str] = &[
        "permission denied",
        "a password is required",
        "incorrect password attempts",
        "sorry, try again",
        "may not run sudo",
        "not in the sudoers",
        "authentication is required",
        "authentication failed",
        "authentication dismissed",
        "authentication was cancelled",
        "not authorized",
        "polkit",
        "root privileges are required",
        "operation not permitted",
        "access denied",
    ];

    MARKERS.iter().any(|m| combined.contains(m))
        || (output.status_code == Some(126)
            && (combined.contains("dismiss") || combined.contains("cancel")))
        || (output.status_code == Some(127) && combined.contains("dismiss"))
        || (output.status_code == Some(130) && combined.contains("authentication"))
}

/// Abstraction over argument-based command execution and privilege escalation for unit testing.
pub trait LinuxCommandRunner: Send + Sync + std::fmt::Debug {
    fn run(&self, program: &str, args: &[&str], timeout: Duration) -> CommandOutput;
    fn run_elevated(&self, program: &str, args: &[&str], timeout: Duration) -> CommandOutput;
    fn effective_uid(&self) -> u32;
    fn command_exists(&self, program: &str) -> Option<PathBuf>;
}

#[derive(Debug, Default)]
pub struct OsLinuxCommandRunner;

impl OsLinuxCommandRunner {
    pub fn new() -> Self {
        Self
    }

    fn execute_with_timeout(
        program: &str,
        args: &[&str],
        timeout: Duration,
        inherit_stdin: bool,
    ) -> CommandOutput {
        let mut cmd = Command::new(program);
        cmd.args(args).stdout(Stdio::piped()).stderr(Stdio::piped());
        if inherit_stdin {
            cmd.stdin(Stdio::inherit());
        } else {
            cmd.stdin(Stdio::null());
        }

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                return CommandOutput::failure(None, format!("Failed to execute '{program}': {e}"));
            }
        };

        let stdout_handle = child.stdout.take();
        let stderr_handle = child.stderr.take();

        let stdout_thread = std::thread::spawn(move || {
            let mut out = Vec::new();
            if let Some(mut stream) = stdout_handle {
                let _ = std::io::Read::read_to_end(&mut stream, &mut out);
            }
            out
        });
        let stderr_thread = std::thread::spawn(move || {
            let mut err = Vec::new();
            if let Some(mut stream) = stderr_handle {
                let _ = std::io::Read::read_to_end(&mut stream, &mut err);
            }
            err
        });

        let start = std::time::Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    let stdout_bytes = stdout_thread.join().unwrap_or_default();
                    let stderr_bytes = stderr_thread.join().unwrap_or_default();
                    return CommandOutput {
                        status_code: status.code(),
                        success: status.success(),
                        stdout: String::from_utf8_lossy(&stdout_bytes).to_string(),
                        stderr: String::from_utf8_lossy(&stderr_bytes).to_string(),
                        timed_out: false,
                        error: None,
                    };
                }
                Ok(None) => {
                    if start.elapsed() >= timeout {
                        let _ = child.kill();
                        let _ = child.wait();
                        let stdout_bytes = stdout_thread.join().unwrap_or_default();
                        let stderr_bytes = stderr_thread.join().unwrap_or_default();
                        return CommandOutput {
                            status_code: None,
                            success: false,
                            stdout: String::from_utf8_lossy(&stdout_bytes).to_string(),
                            stderr: String::from_utf8_lossy(&stderr_bytes).to_string(),
                            timed_out: true,
                            error: Some(format!(
                                "Command '{program}' timed out after {} seconds",
                                timeout.as_secs()
                            )),
                        };
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(e) => {
                    return CommandOutput::failure(
                        None,
                        format!("Error waiting for '{program}': {e}"),
                    );
                }
            }
        }
    }
}

impl LinuxCommandRunner for OsLinuxCommandRunner {
    fn run(&self, program: &str, args: &[&str], timeout: Duration) -> CommandOutput {
        Self::execute_with_timeout(program, args, timeout, false)
    }

    fn run_elevated(&self, program: &str, args: &[&str], timeout: Duration) -> CommandOutput {
        if self.effective_uid() == 0 {
            return Self::execute_with_timeout(program, args, timeout, false);
        }

        let has_sudo = self.command_exists("sudo").is_some();
        if has_sudo {
            // Non-interactive probe first so cached sudo or NOPASSWD succeeds without prompting.
            let probe =
                Self::execute_with_timeout("sudo", &["-n", "true"], Duration::from_secs(5), false);
            if probe.success {
                let mut full_args = Vec::with_capacity(args.len() + 2);
                full_args.push("-n");
                full_args.push(program);
                full_args.extend_from_slice(args);
                return Self::execute_with_timeout("sudo", &full_args, timeout, false);
            }

            if std::io::stdin().is_terminal() && std::io::stdout().is_terminal() {
                let _pause = SpinnerPauseGuard::new();
                std::thread::sleep(Duration::from_millis(90));
                let mut full_args = Vec::with_capacity(args.len() + 1);
                full_args.push(program);
                full_args.extend_from_slice(args);
                return Self::execute_with_timeout("sudo", &full_args, timeout, true);
            }
        }

        let has_graphical_session = std::env::var_os("DISPLAY").is_some_and(|v| !v.is_empty())
            || std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());

        if has_graphical_session && self.command_exists("pkexec").is_some() {
            let _pause = SpinnerPauseGuard::new();
            let mut full_args = Vec::with_capacity(args.len() + 1);
            full_args.push(program);
            full_args.extend_from_slice(args);
            let mut out = Self::execute_with_timeout("pkexec", &full_args, timeout, false);
            if !out.success && out.status_code == Some(126) && !is_permission_failure(&out) {
                out.error = Some(
                    "Graphical authentication via pkexec was dismissed or cancelled (exit 126)"
                        .to_string(),
                );
            }
            return out;
        }

        CommandOutput::failure(
            Some(126),
            format!(
                "Permission denied: root privileges are required to run '{program}' (run from an interactive terminal with sudo or approve a graphical authentication prompt)"
            ),
        )
    }

    fn effective_uid(&self) -> u32 {
        #[cfg(unix)]
        {
            unsafe { libc::geteuid() as u32 }
        }
        #[cfg(not(unix))]
        {
            1000
        }
    }

    fn command_exists(&self, program: &str) -> Option<PathBuf> {
        crate::installer::platform::linux::desktop_entry::resolve_executable_path(
            program,
            &default_search_paths(),
        )
    }
}

/// Pre-authenticates `sudo -v` cleanly in an interactive terminal before background spinners start,
/// avoiding password prompt visual collisions. Returns `Ok(())` when already root, sudo is cached,
/// or graphical `pkexec` fallback will be used.
pub fn pre_authenticate_sudo(
    runner: &dyn LinuxCommandRunner,
    reason: &str,
) -> Result<(), CommandOutput> {
    if runner.effective_uid() == 0 {
        return Ok(());
    }

    if runner.command_exists("sudo").is_some() {
        let probe = runner.run("sudo", &["-n", "true"], Duration::from_secs(5));
        if probe.success {
            return Ok(());
        }

        if std::io::stdin().is_terminal() && std::io::stdout().is_terminal() {
            let _pause = SpinnerPauseGuard::new();
            std::thread::sleep(Duration::from_millis(90));
            if !reason.trim().is_empty() {
                println!("{reason}");
                let _ = std::io::stdout().flush();
            }
            match Command::new("sudo")
                .arg("-v")
                .stdin(Stdio::inherit())
                .stdout(Stdio::inherit())
                .stderr(Stdio::inherit())
                .status()
            {
                Ok(status) if status.success() => return Ok(()),
                Ok(status) => {
                    return Err(CommandOutput::failure(
                        status.code().or(Some(126)),
                        "Administrator authentication was cancelled or failed",
                    ));
                }
                Err(e) => {
                    return Err(CommandOutput::failure(
                        Some(126),
                        format!("Failed to execute 'sudo -v': {e}"),
                    ));
                }
            }
        }
    }

    let has_graphical_session = std::env::var_os("DISPLAY").is_some_and(|v| !v.is_empty())
        || std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());

    if has_graphical_session && runner.command_exists("pkexec").is_some() {
        return Ok(());
    }

    Err(CommandOutput::failure(
        Some(126),
        "Permission denied: root privileges are required (run in an interactive terminal with sudo or with a graphical polkit agent)",
    ))
}
