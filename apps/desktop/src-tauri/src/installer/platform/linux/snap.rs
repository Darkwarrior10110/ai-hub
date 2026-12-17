use crate::installer::{
    catalog::{InstallSource, InstallerProviderSpec},
    detection::{DetectionState, ProviderDetector},
    platform::linux::{
        detector::{LinuxDetector, LinuxSystemQuery, SnapQueryStatus},
        privilege::{is_permission_failure, LinuxCommandRunner},
    },
    report::{InstallStatus, ProviderInstallOutcome},
};
use std::sync::Arc;
use std::time::Duration;

const SNAP_INSTALL_TIMEOUT: Duration = Duration::from_secs(300);

/// Parses `InstallSource::LinuxPackage` for Snap packages (`method` `"snap"` or `"snap:<channel>"`).
pub fn parse_snap_source(source: &InstallSource) -> Option<(String, Option<String>)> {
    match source {
        InstallSource::LinuxPackage {
            package_name,
            method,
        } => {
            if method == "snap" {
                Some((package_name.clone(), None))
            } else if let Some(channel) = method.strip_prefix("snap:") {
                let ch = channel.trim();
                Some((
                    package_name.clone(),
                    if ch.is_empty() {
                        None
                    } else {
                        Some(ch.to_string())
                    },
                ))
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Validates a Snap package name or channel token strictly before building argument vectors.
fn is_safe_snap_token(token: &str) -> bool {
    !token.is_empty()
        && token.len() <= 64
        && token
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Installs Snap-distributed Linux AI desktop applications (`chatgpt-desktop-linux`,
/// `gemini-desktop`, `grok-desktop --edge`, `perplexity-desktop`) cleanly and idempotently.
pub struct SnapInstaller {
    runner: Arc<dyn LinuxCommandRunner>,
    system_query: Arc<dyn LinuxSystemQuery>,
    detector: Option<Arc<LinuxDetector>>,
}

impl SnapInstaller {
    pub fn new(
        runner: Arc<dyn LinuxCommandRunner>,
        system_query: Arc<dyn LinuxSystemQuery>,
        detector: Option<Arc<LinuxDetector>>,
    ) -> Self {
        Self {
            runner,
            system_query,
            detector,
        }
    }

    pub fn build_install_args(
        package_name: &str,
        channel: Option<&str>,
    ) -> Result<Vec<String>, String> {
        if !is_safe_snap_token(package_name) {
            return Err(format!("Invalid Snap package name: '{package_name}'"));
        }
        let mut args = vec!["install".to_string(), package_name.to_string()];
        if let Some(ch) = channel {
            if !is_safe_snap_token(ch) {
                return Err(format!("Invalid Snap channel name: '{ch}'"));
            }
            if ch == "edge" || ch == "beta" || ch == "candidate" || ch == "stable" {
                args.push(format!("--{ch}"));
            } else {
                args.push(format!("--channel={ch}"));
            }
        }
        Ok(args)
    }

    pub fn install(&self, spec: &InstallerProviderSpec) -> ProviderInstallOutcome {
        let Some(source) = &spec.linux_source else {
            return ProviderInstallOutcome {
                provider_id: spec.id,
                display_name: spec.display_name.clone(),
                status: InstallStatus::Failed,
                message: "No Linux installation source configured".to_string(),
                installed_location: None,
            };
        };

        let Some((package_name, channel)) = parse_snap_source(source) else {
            return ProviderInstallOutcome {
                provider_id: spec.id,
                display_name: spec.display_name.clone(),
                status: InstallStatus::Failed,
                message: "Provider Linux source is not a Snap package".to_string(),
                installed_location: None,
            };
        };

        let args = match Self::build_install_args(&package_name, channel.as_deref()) {
            Ok(a) => a,
            Err(e) => {
                return ProviderInstallOutcome {
                    provider_id: spec.id,
                    display_name: spec.display_name.clone(),
                    status: InstallStatus::Failed,
                    message: e,
                    installed_location: None,
                };
            }
        };

        // 1. Check Snap availability & service status before modifying system state.
        match self.system_query.query_snap_status() {
            SnapQueryStatus::CliMissing => {
                return ProviderInstallOutcome {
                    provider_id: spec.id,
                    display_name: spec.display_name.clone(),
                    status: InstallStatus::Failed,
                    message: format!(
                        "Snap support is missing on this system ('snap' command not found); cannot install '{package_name}'"
                    ),
                    installed_location: None,
                };
            }
            SnapQueryStatus::DaemonUnavailable(reason) => {
                return ProviderInstallOutcome {
                    provider_id: spec.id,
                    display_name: spec.display_name.clone(),
                    status: InstallStatus::Failed,
                    message: format!(
                        "Snap daemon (snapd) is not operational; start snapd before installing '{package_name}': {reason}"
                    ),
                    installed_location: None,
                };
            }
            SnapQueryStatus::ParseError(err) => {
                return ProviderInstallOutcome {
                    provider_id: spec.id,
                    display_name: spec.display_name.clone(),
                    status: InstallStatus::Failed,
                    message: format!("Unable to query installed Snaps cleanly: {err}"),
                    installed_location: None,
                };
            }
            SnapQueryStatus::Available(_) => {}
        }

        // 2. For non-stable channels (e.g. grok-desktop --edge), verify package, publisher,
        // source URL, and requested channel availability before installing.
        if let Some(ch) = channel.as_deref() {
            match self
                .system_query
                .query_snap_store_channel(&package_name, ch)
            {
                Ok(meta) => {
                    if meta.publisher.is_none() {
                        return ProviderInstallOutcome {
                            provider_id: spec.id,
                            display_name: spec.display_name.clone(),
                            status: InstallStatus::Failed,
                            message: format!(
                                "Snap verification failed for '{package_name}': publisher metadata is missing"
                            ),
                            installed_location: None,
                        };
                    }
                    if meta.channel_version.is_none() {
                        return ProviderInstallOutcome {
                            provider_id: spec.id,
                            display_name: spec.display_name.clone(),
                            status: InstallStatus::Failed,
                            message: format!(
                                "Snap verification failed for '{package_name}': requested channel '{ch}' has no available revision"
                            ),
                            installed_location: None,
                        };
                    }
                }
                Err(err) => {
                    return ProviderInstallOutcome {
                        provider_id: spec.id,
                        display_name: spec.display_name.clone(),
                        status: InstallStatus::Failed,
                        message: format!(
                            "Pre-install Snap Store verification failed for '{package_name}' ({ch}): {err}"
                        ),
                        installed_location: None,
                    };
                }
            }
        }

        // 3. Execute `snap install <package> [--edge]` safely via argument vector.
        let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let output = self
            .runner
            .run_elevated("snap", &arg_refs, SNAP_INSTALL_TIMEOUT);

        if output.timed_out {
            return ProviderInstallOutcome {
                provider_id: spec.id,
                display_name: spec.display_name.clone(),
                status: InstallStatus::Failed,
                message: format!(
                    "Snap installation of '{package_name}' timed out after {} seconds",
                    SNAP_INSTALL_TIMEOUT.as_secs()
                ),
                installed_location: None,
            };
        }

        if !output.success {
            let detail = output.combined_summary();
            let msg = if is_permission_failure(&output) {
                format!("Permission denied while installing Snap '{package_name}': {detail}")
            } else {
                format!(
                    "Snap install '{package_name}' failed (exit {:?}): {detail}",
                    output.status_code
                )
            };
            return ProviderInstallOutcome {
                provider_id: spec.id,
                display_name: spec.display_name.clone(),
                status: InstallStatus::Failed,
                message: msg,
                installed_location: None,
            };
        }

        let mut installed_location = None;
        if let Some(det) = &self.detector {
            let report = det.detect(spec);
            if report.state != DetectionState::Installed {
                return ProviderInstallOutcome {
                    provider_id: spec.id,
                    display_name: spec.display_name.clone(),
                    status: InstallStatus::Failed,
                    message: format!(
                        "Snap install succeeded, but '{}' could not be verified as a runnable GUI app ({})",
                        package_name, report.details
                    ),
                    installed_location: report.executable_path.or(report.package_id),
                };
            }
            installed_location = report.executable_path.or(report.package_id);
        }

        let ch_note = channel
            .as_deref()
            .map(|c| format!(" (--{c})"))
            .unwrap_or_default();

        ProviderInstallOutcome {
            provider_id: spec.id,
            display_name: spec.display_name.clone(),
            status: InstallStatus::Success,
            message: format!("Installed Snap package '{package_name}'{ch_note}"),
            installed_location,
        }
    }
}
