use crate::installer::{
    catalog::InstallerCatalog,
    detection::{DetectionState, ProviderDetector},
    report::{InstallStatus, InstallationReport},
};
use std::sync::Arc;

/// Post-installation verifier for Linux providers.
/// Never accepts an exit code 0 alone without re-verifying binary & desktop integration on host.
pub struct LinuxVerifier {
    detector: Arc<dyn ProviderDetector>,
}

impl LinuxVerifier {
    pub fn new(detector: Arc<dyn ProviderDetector>) -> Self {
        Self { detector }
    }

    pub fn verify_report(&self, report: &mut InstallationReport, catalog: &InstallerCatalog) {
        for outcome in &mut report.outcomes {
            if matches!(
                outcome.status,
                InstallStatus::AlreadyInstalled | InstallStatus::SkippedByUser
            ) {
                continue;
            }

            let Some(spec) = catalog.get(outcome.provider_id) else {
                continue;
            };

            let detection = self.detector.detect(spec);
            match detection.state {
                DetectionState::Installed => {
                    if outcome.status == InstallStatus::PendingUserAction {
                        outcome.status = InstallStatus::Success;
                        outcome.message =
                            "Installation completed and verified on Linux host".to_string();
                    } else if outcome.status == InstallStatus::Success
                        && !outcome.message.contains("verified")
                    {
                        outcome.message = format!("{}, verified on host", outcome.message);
                    }
                    if outcome.installed_location.is_none() {
                        outcome.installed_location =
                            detection.executable_path.or(detection.package_id);
                    }
                }
                DetectionState::NotInstalled => {
                    if outcome.status == InstallStatus::Success {
                        outcome.status = InstallStatus::Failed;
                        outcome.message = format!(
                            "Installer exited successfully, but post-installation verification failed: {} was not detected on host ({})",
                            outcome.display_name, detection.details
                        );
                    }
                }
                DetectionState::DetectionUncertain => {
                    if outcome.status == InstallStatus::Success {
                        outcome.status = InstallStatus::Failed;
                        outcome.message = format!(
                            "Installer completed, but post-installation verification is incomplete: {}",
                            detection.details
                        );
                    }
                }
                DetectionState::DetectionFailed => {
                    if outcome.status == InstallStatus::Success {
                        outcome.status = InstallStatus::Failed;
                        outcome.message = format!(
                            "Installer completed, but post-installation verification check errored: {}",
                            detection.details
                        );
                    }
                }
            }
        }
    }
}
