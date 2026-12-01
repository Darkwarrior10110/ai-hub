use crate::installer::{
    catalog::{InstallSource, InstallerProviderSpec},
    detection::{DetectionState, ProviderDetector},
    report::{InstallStatus, ProviderInstallOutcome},
};
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WingetInstallOutcome {
    Success(String),
    UserCancelled(String),
    TimedOut(Duration),
    Failed(String),
}

pub trait WingetRunner: Send + Sync + std::fmt::Debug {
    fn is_winget_available(&self) -> bool;
    fn install_store_product(&self, product_id: &str, timeout: Duration) -> WingetInstallOutcome;
    fn open_store_uri(&self, product_id: &str) -> Result<(), String>;
}

#[derive(Debug, Default)]
pub struct NativeWingetRunner;

impl NativeWingetRunner {
    pub fn new() -> Self {
        Self
    }
}

impl WingetRunner for NativeWingetRunner {
    fn is_winget_available(&self) -> bool {
        let output = std::process::Command::new("winget")
            .arg("--version")
            .output();
        match output {
            Ok(o) => o.status.success(),
            Err(_) => false,
        }
    }

    fn install_store_product(&self, product_id: &str, timeout: Duration) -> WingetInstallOutcome {
        if product_id.is_empty() || !product_id.chars().all(|c| c.is_ascii_alphanumeric()) {
            return WingetInstallOutcome::Failed(format!(
                "Invalid Microsoft Store product ID: '{product_id}'"
            ));
        }

        let mut cmd = std::process::Command::new("winget");
        cmd.arg("install")
            .arg("--id")
            .arg(product_id)
            .arg("--source")
            .arg("msstore")
            .arg("--accept-source-agreements")
            .arg("--accept-package-agreements")
            .arg("--disable-interactivity")
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                return WingetInstallOutcome::Failed(format!("Failed to spawn winget process: {e}"))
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
        let check_interval = Duration::from_millis(150);

        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    let stdout_bytes = stdout_thread.join().unwrap_or_default();
                    let stderr_bytes = stderr_thread.join().unwrap_or_default();
                    let stdout = String::from_utf8_lossy(&stdout_bytes).to_string();
                    let stderr = String::from_utf8_lossy(&stderr_bytes).to_string();

                    let combined_lower = format!("{stdout} {stderr}").to_lowercase();
                    let code = status.code().unwrap_or(-1);

                    // Check for cancellation codes or keywords
                    // 0x8A15002B = -1978335189 (User cancelled in winget)
                    // 1223 = ERROR_CANCELLED
                    if code == 1223
                        || code == -1978335189
                        || combined_lower.contains("cancelled by user")
                        || combined_lower.contains("canceled by user")
                    {
                        return WingetInstallOutcome::UserCancelled(format!(
                            "User cancelled installation (code {code})"
                        ));
                    }

                    if status.success() {
                        return WingetInstallOutcome::Success(stdout.trim().to_string());
                    } else {
                        return WingetInstallOutcome::Failed(format!(
                            "winget failed (code {code}): {} {}",
                            stdout.trim(),
                            stderr.trim()
                        ));
                    }
                }
                Ok(None) => {
                    if start.elapsed() >= timeout {
                        let _ = child.kill();
                        let _ = child.wait();
                        let _ = stdout_thread.join();
                        let _ = stderr_thread.join();
                        return WingetInstallOutcome::TimedOut(timeout);
                    }
                    std::thread::sleep(check_interval);
                }
                Err(e) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = stdout_thread.join();
                    let _ = stderr_thread.join();
                    return WingetInstallOutcome::Failed(format!(
                        "Error while waiting on winget: {e}"
                    ));
                }
            }
        }
    }

    fn open_store_uri(&self, product_id: &str) -> Result<(), String> {
        if product_id.is_empty() || !product_id.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Err(format!(
                "Invalid Microsoft Store product ID: '{product_id}'"
            ));
        }

        let uri = format!("ms-windows-store://pdp/?ProductId={product_id}");
        let status = std::process::Command::new("cmd.exe")
            .arg("/c")
            .arg("start")
            .arg("")
            .arg(&uri)
            .status()
            .map_err(|e| format!("Failed to open Store URI '{uri}': {e}"))?;

        if status.success() {
            Ok(())
        } else {
            Err(format!(
                "Failed to launch Store URI protocol handler (exit code {})",
                status.code().unwrap_or(-1)
            ))
        }
    }
}

pub struct WindowsStoreInstaller {
    runner: Box<dyn WingetRunner>,
    timeout: Duration,
    detector: Option<Arc<dyn ProviderDetector>>,
    poll_interval: Duration,
    max_poll_duration: Duration,
}

impl std::fmt::Debug for WindowsStoreInstaller {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WindowsStoreInstaller")
            .field("runner", &self.runner)
            .field("timeout", &self.timeout)
            .field("has_detector", &self.detector.is_some())
            .field("poll_interval", &self.poll_interval)
            .field("max_poll_duration", &self.max_poll_duration)
            .finish()
    }
}

impl Default for WindowsStoreInstaller {
    fn default() -> Self {
        Self::new()
    }
}

impl WindowsStoreInstaller {
    pub fn new() -> Self {
        Self {
            runner: Box::new(NativeWingetRunner::new()),
            timeout: Duration::from_secs(300), // 5 minutes default
            detector: None,
            poll_interval: Duration::from_millis(500),
            max_poll_duration: Duration::from_secs(120),
        }
    }

    pub fn with_runner(runner: Box<dyn WingetRunner>) -> Self {
        Self {
            runner,
            timeout: Duration::from_secs(300),
            detector: None,
            poll_interval: Duration::from_millis(500),
            max_poll_duration: Duration::from_secs(120),
        }
    }

    pub fn with_runner_and_timeout(runner: Box<dyn WingetRunner>, timeout: Duration) -> Self {
        Self {
            runner,
            timeout,
            detector: None,
            poll_interval: Duration::from_millis(500),
            max_poll_duration: Duration::from_secs(120),
        }
    }

    pub fn with_runner_and_detector(
        runner: Box<dyn WingetRunner>,
        detector: Arc<dyn ProviderDetector>,
    ) -> Self {
        Self {
            runner,
            timeout: Duration::from_secs(300),
            detector: Some(detector),
            poll_interval: Duration::from_millis(500),
            max_poll_duration: Duration::from_secs(120),
        }
    }

    pub fn with_components(
        runner: Box<dyn WingetRunner>,
        timeout: Duration,
        detector: Option<Arc<dyn ProviderDetector>>,
        poll_interval: Duration,
        max_poll_duration: Duration,
    ) -> Self {
        Self {
            runner,
            timeout,
            detector,
            poll_interval,
            max_poll_duration,
        }
    }

    pub fn install(&self, spec: &InstallerProviderSpec) -> ProviderInstallOutcome {
        let product_id = match &spec.windows_source {
            Some(InstallSource::MicrosoftStore { product_id, .. }) => product_id.as_str(),
            _ => {
                return ProviderInstallOutcome {
                    provider_id: spec.id,
                    display_name: spec.display_name.clone(),
                    status: InstallStatus::Failed,
                    message: "Provider is not configured for Microsoft Store installation"
                        .to_string(),
                    installed_location: None,
                };
            }
        };

        if product_id.is_empty() || !product_id.chars().all(|c| c.is_ascii_alphanumeric()) {
            return ProviderInstallOutcome {
                provider_id: spec.id,
                display_name: spec.display_name.clone(),
                status: InstallStatus::Failed,
                message: format!("Invalid Microsoft Store product ID: '{product_id}'"),
                installed_location: None,
            };
        }

        // 1. If detector is configured, check if package is already installed before invoking winget
        if let Some(detector) = &self.detector {
            let initial_report = detector.detect(spec);
            if initial_report.state == DetectionState::Installed {
                return ProviderInstallOutcome {
                    provider_id: spec.id,
                    display_name: spec.display_name.clone(),
                    status: InstallStatus::AlreadyInstalled,
                    message: format!(
                        "Already installed and verified on host: {}",
                        initial_report.details
                    ),
                    installed_location: initial_report
                        .package_id
                        .or(initial_report.executable_path),
                };
            }
        }

        // Check if winget is available
        if self.runner.is_winget_available() {
            match self.runner.install_store_product(product_id, self.timeout) {
                WingetInstallOutcome::Success(detail) => {
                    if let Some(detector) = &self.detector {
                        // Authoritative AppX package registration query with bounded polling
                        let start = std::time::Instant::now();
                        let mut verified_location = None;
                        let mut final_uncertain = false;
                        let mut final_uncertain_details = String::new();

                        while start.elapsed() <= self.max_poll_duration {
                            let report = detector.detect(spec);
                            match report.state {
                                DetectionState::Installed => {
                                    verified_location =
                                        report.package_id.or(report.executable_path);
                                    break;
                                }
                                DetectionState::DetectionUncertain => {
                                    final_uncertain = true;
                                    final_uncertain_details = report.details;
                                    break;
                                }
                                DetectionState::DetectionFailed => {
                                    break;
                                }
                                DetectionState::NotInstalled => {
                                    if start.elapsed() + self.poll_interval > self.max_poll_duration
                                    {
                                        break;
                                    }
                                    std::thread::sleep(self.poll_interval);
                                }
                            }
                        }

                        if let Some(loc) = verified_location {
                            ProviderInstallOutcome {
                                provider_id: spec.id,
                                display_name: spec.display_name.clone(),
                                status: InstallStatus::Success,
                                message: format!(
                                    "Installed via Windows Package Manager and verified on host: {detail}"
                                ),
                                installed_location: Some(loc),
                            }
                        } else if final_uncertain {
                            ProviderInstallOutcome {
                                provider_id: spec.id,
                                display_name: spec.display_name.clone(),
                                status: InstallStatus::PendingUserAction,
                                message: format!(
                                    "winget completed, but package registration is uncertain: {final_uncertain_details}. Open Microsoft Store to confirm."
                                ),
                                installed_location: None,
                            }
                        } else {
                            // Winget returned code 0, but package registration was not detected after bounded polling
                            ProviderInstallOutcome {
                                provider_id: spec.id,
                                display_name: spec.display_name.clone(),
                                status: InstallStatus::PendingUserAction,
                                message: format!(
                                    "winget reported exit code 0, but Store package registration for {} was not confirmed on host. Installation may be pending in Microsoft Store.",
                                    spec.display_name
                                ),
                                installed_location: None,
                            }
                        }
                    } else {
                        ProviderInstallOutcome {
                            provider_id: spec.id,
                            display_name: spec.display_name.clone(),
                            status: InstallStatus::Success,
                            message: format!("Installed via Windows Package Manager: {detail}"),
                            installed_location: None,
                        }
                    }
                }
                WingetInstallOutcome::UserCancelled(reason) => ProviderInstallOutcome {
                    provider_id: spec.id,
                    display_name: spec.display_name.clone(),
                    status: InstallStatus::SkippedByUser,
                    message: format!("winget installation cancelled by user: {reason}"),
                    installed_location: None,
                },
                WingetInstallOutcome::TimedOut(dur) => ProviderInstallOutcome {
                    provider_id: spec.id,
                    display_name: spec.display_name.clone(),
                    status: InstallStatus::Failed,
                    message: format!("winget installation timed out after {dur:?}"),
                    installed_location: None,
                },
                WingetInstallOutcome::Failed(err) => {
                    // Fall back to opening Store URI for interactive user completion
                    match self.runner.open_store_uri(product_id) {
                        Ok(()) => ProviderInstallOutcome {
                            provider_id: spec.id,
                            display_name: spec.display_name.clone(),
                            status: InstallStatus::PendingUserAction,
                            message: format!(
                                "winget installation encountered issue ({err}). Opened Microsoft Store for manual completion."
                            ),
                            installed_location: None,
                        },
                        Err(uri_err) => ProviderInstallOutcome {
                            provider_id: spec.id,
                            display_name: spec.display_name.clone(),
                            status: InstallStatus::Failed,
                            message: format!(
                                "winget failed ({err}) and Store URI launch failed ({uri_err})"
                            ),
                            installed_location: None,
                        },
                    }
                }
            }
        } else {
            // winget is absent: launch official Store URI
            match self.runner.open_store_uri(product_id) {
                Ok(()) => ProviderInstallOutcome {
                    provider_id: spec.id,
                    display_name: spec.display_name.clone(),
                    status: InstallStatus::PendingUserAction,
                    message: "winget not found on host. Launched Microsoft Store application page for interactive installation.".to_string(),
                    installed_location: None,
                },
                Err(e) => ProviderInstallOutcome {
                    provider_id: spec.id,
                    display_name: spec.display_name.clone(),
                    status: InstallStatus::Failed,
                    message: format!("Unable to launch Microsoft Store URI: {e}"),
                    installed_location: None,
                },
            }
        }
    }
}
