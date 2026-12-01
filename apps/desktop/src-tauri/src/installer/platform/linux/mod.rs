use crate::installer::{
    catalog::{InstallerCatalog, InstallerProviderSpec},
    detection::{DetectionReport, DetectionState, ProviderDetector},
    platform::PlatformInstallerBackend,
    report::{InstallStatus, InstallationReport, ProviderInstallOutcome},
};
use std::sync::Arc;

/// Stub detector for Linux (reserved for future Dell/Linux implementation)
#[derive(Debug, Default)]
pub struct LinuxDetector;

impl ProviderDetector for LinuxDetector {
    fn detect(&self, spec: &InstallerProviderSpec) -> DetectionReport {
        DetectionReport {
            provider_id: spec.id,
            state: DetectionState::DetectionFailed,
            details: "Linux installer backend is reserved for future implementation phase"
                .to_string(),
            executable_path: None,
            package_id: None,
        }
    }
}

/// Stub backend for Linux (reserved for future Dell/Linux implementation)
#[derive(Debug, Default)]
pub struct LinuxInstallerBackend {
    detector: Arc<LinuxDetector>,
}

impl LinuxInstallerBackend {
    pub fn new() -> Self {
        Self {
            detector: Arc::new(LinuxDetector),
        }
    }
}

impl PlatformInstallerBackend for LinuxInstallerBackend {
    fn detector(&self) -> Arc<dyn ProviderDetector> {
        self.detector.clone()
    }

    fn install_provider(
        &self,
        spec: &InstallerProviderSpec,
        _consent: &crate::installer::security::ProviderConsent,
    ) -> ProviderInstallOutcome {
        ProviderInstallOutcome {
            provider_id: spec.id,
            display_name: spec.display_name.clone(),
            status: InstallStatus::Failed,
            message: "Linux provider installation is not implemented yet in this phase".to_string(),
            installed_location: None,
        }
    }

    fn verify_and_update_report(
        &self,
        _report: &mut InstallationReport,
        _catalog: &InstallerCatalog,
    ) {
    }

    fn launch_ai_hub(&self) -> Result<String, String> {
        Err("Linux AI-Hub launch reserved for future implementation".to_string())
    }
}
