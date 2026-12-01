pub mod authenticode;
pub mod detector;
pub mod downloader;
pub mod executable;
pub mod launcher;
pub mod store;
pub mod verifier;

use crate::installer::{
    catalog::{InstallSource, InstallerCatalog, InstallerProviderSpec},
    detection::ProviderDetector,
    platform::PlatformInstallerBackend,
    report::{InstallationReport, ProviderInstallOutcome},
};
use authenticode::WindowsAuthenticodeVerifier;
use detector::WindowsDetector;
use executable::WindowsExecutableInstaller;
use launcher::WindowsAppLauncher;
use std::sync::Arc;
use store::{NativeWingetRunner, WindowsStoreInstaller};
use verifier::WindowsVerifier;

pub struct WindowsInstallerBackend {
    detector: Arc<WindowsDetector>,
    store_installer: WindowsStoreInstaller,
    exe_installer: WindowsExecutableInstaller,
    verifier: WindowsVerifier,
    launcher: WindowsAppLauncher,
}

impl Default for WindowsInstallerBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl WindowsInstallerBackend {
    pub fn new() -> Self {
        let detector = Arc::new(WindowsDetector::new());
        let verifier = WindowsVerifier::new(detector.clone());
        let store_installer = WindowsStoreInstaller::with_components(
            Box::new(NativeWingetRunner::new()),
            std::time::Duration::from_secs(300),
            Some(detector.clone()),
            std::time::Duration::from_millis(500),
            std::time::Duration::from_secs(120),
        );
        let exe_installer =
            WindowsExecutableInstaller::new(Box::new(WindowsAuthenticodeVerifier::new()));
        let launcher = WindowsAppLauncher::new();

        Self {
            detector,
            store_installer,
            exe_installer,
            verifier,
            launcher,
        }
    }

    pub fn with_components(
        detector: Arc<WindowsDetector>,
        store_installer: WindowsStoreInstaller,
        exe_installer: WindowsExecutableInstaller,
        verifier: WindowsVerifier,
        launcher: WindowsAppLauncher,
    ) -> Self {
        Self {
            detector,
            store_installer,
            exe_installer,
            verifier,
            launcher,
        }
    }
}

impl PlatformInstallerBackend for WindowsInstallerBackend {
    fn detector(&self) -> Arc<dyn ProviderDetector> {
        self.detector.clone()
    }

    fn install_provider(
        &self,
        spec: &InstallerProviderSpec,
        consent: &crate::installer::security::ProviderConsent,
    ) -> ProviderInstallOutcome {
        match &spec.windows_source {
            Some(InstallSource::MicrosoftStore { .. }) => self.store_installer.install(spec),
            Some(InstallSource::DirectDownload { .. })
            | Some(InstallSource::PageResolvedDownload { .. }) => {
                self.exe_installer.install(spec, consent)
            }
            _ => ProviderInstallOutcome {
                provider_id: spec.id,
                display_name: spec.display_name.clone(),
                status: crate::installer::report::InstallStatus::Failed,
                message: "No supported Windows installation source configured for provider"
                    .to_string(),
                installed_location: None,
            },
        }
    }

    fn verify_and_update_report(
        &self,
        report: &mut InstallationReport,
        catalog: &InstallerCatalog,
    ) {
        self.verifier.verify_report(report, catalog);
    }

    fn launch_ai_hub(&self) -> Result<String, String> {
        self.launcher.launch()
    }
}
