use crate::installer::{
    catalog::InstallerCatalog,
    detection::{DetectionState, ProviderDetector},
    report::{InstallStatus, InstallationReport},
};
use std::sync::Arc;

pub struct WindowsVerifier {
    detector: Arc<dyn ProviderDetector>,
}

impl WindowsVerifier {
    pub fn new(detector: Arc<dyn ProviderDetector>) -> Self {
        Self { detector }
    }

    pub fn verify_report(&self, report: &mut InstallationReport, catalog: &InstallerCatalog) {
        for outcome in &mut report.outcomes {
            // AlreadyInstalled and SkippedByUser must never be modified by verification
            if matches!(
                outcome.status,
                InstallStatus::AlreadyInstalled | InstallStatus::SkippedByUser
            ) {
                continue;
            }

            if let Some(spec) = catalog.get(outcome.provider_id) {
                let detection = self.detector.detect(spec);

                match detection.state {
                    DetectionState::Installed => {
                        // For outcomes that succeeded or were pending user completion, confirm verified status
                        if outcome.status == InstallStatus::PendingUserAction {
                            outcome.status = InstallStatus::Success;
                            outcome.message =
                                "Interactive installation completed and verified on host"
                                    .to_string();
                        } else if outcome.status == InstallStatus::Success {
                            if !outcome.message.contains("verified") {
                                outcome.message = format!("{}, verified on host", outcome.message);
                            }
                        }
                        if outcome.installed_location.is_none() {
                            outcome.installed_location =
                                detection.executable_path.or(detection.package_id);
                        }
                    }
                    DetectionState::NotInstalled => {
                        // If installer command reported success (code 0) but provider is NOT detected afterward,
                        // do NOT claim verified installation: mark as Failed with explicit distinction
                        if outcome.status == InstallStatus::Success {
                            outcome.status = InstallStatus::Failed;
                            outcome.message = format!(
                                "Installer command reported exit code 0, but post-installation verification failed: {} was not detected on host",
                                outcome.display_name
                            );
                        }
                    }
                    DetectionState::DetectionUncertain => {
                        if outcome.status == InstallStatus::Success {
                            outcome.status = InstallStatus::Failed;
                            outcome.message = format!(
                                "Installer command reported exit code 0, but post-installation verification is uncertain ({})",
                                detection.details
                            );
                        }
                    }
                    DetectionState::DetectionFailed => {
                        if outcome.status == InstallStatus::Success {
                            outcome.status = InstallStatus::Failed;
                            outcome.message = format!(
                                "Installer command reported exit code 0, but post-installation detection check failed ({})",
                                detection.details
                            );
                        }
                    }
                }
            }
        }
    }
}
