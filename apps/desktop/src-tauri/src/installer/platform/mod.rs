pub mod linux;
pub mod windows;

use crate::installer::{
    catalog::{InstallerCatalog, InstallerProviderSpec},
    detection::ProviderDetector,
    report::{InstallationReport, ProviderInstallOutcome},
};
use std::sync::Arc;

pub trait PlatformInstallerBackend: Send + Sync {
    fn detector(&self) -> Arc<dyn ProviderDetector>;
    fn install_provider(
        &self,
        spec: &InstallerProviderSpec,
        consent: &crate::installer::security::ProviderConsent,
    ) -> ProviderInstallOutcome;
    fn verify_and_update_report(&self, report: &mut InstallationReport, catalog: &InstallerCatalog);
    fn launch_ai_hub(&self) -> Result<String, String>;
}

pub fn create_platform_backend() -> Box<dyn PlatformInstallerBackend> {
    #[cfg(target_os = "windows")]
    {
        Box::new(windows::WindowsInstallerBackend::new())
    }
    #[cfg(not(target_os = "windows"))]
    {
        Box::new(linux::LinuxInstallerBackend::new())
    }
}
