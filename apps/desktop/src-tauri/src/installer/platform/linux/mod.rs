pub mod appimage;
pub mod appimage_bootstrap;
pub mod appimage_state;
pub mod apt;
pub mod desktop_entry;
pub mod detector;
pub mod downloader;
pub mod launcher;
pub mod privilege;
pub mod snap;
pub mod verifier;

#[cfg(test)]
pub mod tests;

use crate::domain::provider::ProviderId;
use crate::installer::{
    catalog::{InstallSource, InstallerCatalog, InstallerProviderSpec},
    detection::ProviderDetector,
    platform::PlatformInstallerBackend,
    report::{InstallStatus, InstallationReport, ProviderInstallOutcome},
};
use appimage::KimiAppImageInstaller;
use apt::ClaudeAptInstaller;
use detector::{LinuxDetector, LinuxSystemQuery, OsLinuxSystemQuery};
use downloader::{LinuxDownloader, SafeLinuxCurlDownloader};
use launcher::LinuxAppLauncher;
use privilege::{LinuxCommandRunner, OsLinuxCommandRunner};
use snap::{parse_snap_source, SnapInstaller};
use std::sync::Arc;
use verifier::LinuxVerifier;

/// Linux installer backend managing Snap packages, official Anthropic Claude Desktop APT,
/// and per-user AppImage distributions without affecting Windows functionality.
pub struct LinuxInstallerBackend {
    detector: Arc<LinuxDetector>,
    snap_installer: SnapInstaller,
    apt_installer: ClaudeAptInstaller,
    appimage_installer: KimiAppImageInstaller,
    verifier: LinuxVerifier,
    launcher: LinuxAppLauncher,
}

impl Default for LinuxInstallerBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl LinuxInstallerBackend {
    pub fn new() -> Self {
        let runner: Arc<dyn LinuxCommandRunner> = Arc::new(OsLinuxCommandRunner::new());
        let downloader: Arc<dyn LinuxDownloader> = Arc::new(SafeLinuxCurlDownloader::new());
        let query: Arc<dyn LinuxSystemQuery> =
            Arc::new(OsLinuxSystemQuery::with_runner(runner.clone()));
        Self::with_dependencies(runner, downloader, query, LinuxAppLauncher::new())
    }

    pub fn with_dependencies(
        runner: Arc<dyn LinuxCommandRunner>,
        downloader: Arc<dyn LinuxDownloader>,
        system_query: Arc<dyn LinuxSystemQuery>,
        launcher: LinuxAppLauncher,
    ) -> Self {
        let detector = Arc::new(LinuxDetector::with_query(system_query.clone()));
        let snap_installer =
            SnapInstaller::new(runner.clone(), system_query.clone(), Some(detector.clone()));
        let apt_installer = ClaudeAptInstaller::new(
            runner.clone(),
            downloader.clone(),
            system_query.clone(),
            Some(detector.clone()),
        );
        let appimage_installer =
            KimiAppImageInstaller::new(downloader, system_query, runner, Some(detector.clone()));
        let verifier = LinuxVerifier::new(detector.clone());

        Self {
            detector,
            snap_installer,
            apt_installer,
            appimage_installer,
            verifier,
            launcher,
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
        match &spec.linux_source {
            Some(InstallSource::LinuxPackage { method, .. }) if method == "apt" => {
                self.apt_installer.install(spec)
            }
            Some(source) if parse_snap_source(source).is_some() => {
                self.snap_installer.install(spec)
            }
            Some(InstallSource::DirectDownload { .. }) if spec.id == ProviderId::Kimi => {
                self.appimage_installer.install(spec)
            }
            _ => ProviderInstallOutcome {
                provider_id: spec.id,
                display_name: spec.display_name.clone(),
                status: InstallStatus::Failed,
                message: format!(
                    "No supported Linux installation method configured for {}",
                    spec.display_name
                ),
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
