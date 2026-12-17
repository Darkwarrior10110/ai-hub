use crate::domain::provider::ProviderId;
use crate::installer::{
    catalog::{InstallSource, InstallerProviderSpec},
    detection::{DetectionState, ProviderDetector},
    platform::linux::{
        desktop_entry::{parse_desktop_file, validate_desktop_entry, write_atomic_desktop_entry},
        detector::{LinuxDetector, LinuxSystemQuery},
        downloader::LinuxDownloader,
        privilege::LinuxCommandRunner,
    },
    report::{InstallStatus, ProviderInstallOutcome},
    security::SecurityValidator,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// Per-user installer for AppImage-distributed AI desktop apps (specifically Kimi).
pub struct KimiAppImageInstaller {
    downloader: Arc<dyn LinuxDownloader>,
    system_query: Arc<dyn LinuxSystemQuery>,
    runner: Arc<dyn LinuxCommandRunner>,
    detector: Option<Arc<LinuxDetector>>,
}

impl KimiAppImageInstaller {
    pub fn new(
        downloader: Arc<dyn LinuxDownloader>,
        system_query: Arc<dyn LinuxSystemQuery>,
        runner: Arc<dyn LinuxCommandRunner>,
        detector: Option<Arc<LinuxDetector>>,
    ) -> Self {
        Self {
            downloader,
            system_query,
            runner,
            detector,
        }
    }

    pub fn build_desktop_entry_content(
        appimage_path: &Path,
        icon_value: &str,
        version: &str,
    ) -> String {
        let exe_str = appimage_path.to_string_lossy();
        let exec_val = if exe_str.chars().any(char::is_whitespace) {
            format!("\"{}\"", exe_str.replace('"', "\\\""))
        } else {
            exe_str.to_string()
        };
        let try_exec_val = exe_str.replace(' ', "\\ ");
        format!(
            "[Desktop Entry]\n\
Type=Application\n\
Version=1.0\n\
Name=Kimi\n\
GenericName=AI Assistant\n\
Comment=Native desktop wrapper for Kimi (Moonshot AI)\n\
Exec={exec_val}\n\
TryExec={try_exec_val}\n\
Icon={icon_value}\n\
Terminal=false\n\
Categories=Utility;\n\
StartupNotify=true\n\
StartupWMClass=kimi-desktop-linux\n\
X-AI-Hub-Provider=kimi\n\
X-AI-Hub-Source=appimage\n\
X-AI-Hub-Version={version}\n"
        )
    }

    fn set_executable_permissions(path: &Path) -> Result<(), String> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let meta = std::fs::metadata(path)
                .map_err(|e| format!("Failed to query permissions of '{}': {e}", path.display()))?;
            let mut perms = meta.permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(path, perms).map_err(|e| {
                format!(
                    "Failed to mark AppImage '{}' executable: {e}",
                    path.display()
                )
            })?;
        }
        #[cfg(not(unix))]
        {
            let _ = path;
        }
        Ok(())
    }

    /// Best-effort icon extraction from the downloaded AppImage inside an isolated staging dir.
    fn try_install_icon(&self, appimage_path: &Path, app_dir: &Path) -> String {
        let icon_dest_dir = self
            .system_query
            .user_data_home()
            .join("icons/hicolor/128x128/apps");
        let icon_dest = icon_dest_dir.join("kimi-desktop-linux.png");
        if icon_dest.is_file() {
            return icon_dest.to_string_lossy().to_string();
        }

        let staging_dir = app_dir.join(".icon-extract");
        let _ = std::fs::remove_dir_all(&staging_dir);
        if std::fs::create_dir_all(&staging_dir).is_err() {
            return "kimi-desktop-linux".to_string();
        }

        // Only run `--appimage-extract` on substantial real binaries to avoid spawning dummy test blobs.
        let looks_like_full_bundle = std::fs::metadata(appimage_path)
            .map(|m| m.len() >= 1_000_000)
            .unwrap_or(false);

        if looks_like_full_bundle {
            if let Ok(status) = std::process::Command::new(appimage_path)
                .arg("--appimage-extract")
                .arg("Kimi.png")
                .current_dir(&staging_dir)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
            {
                if status.success() {
                    let extracted = staging_dir.join("squashfs-root/Kimi.png");
                    if extracted.is_file() && std::fs::create_dir_all(&icon_dest_dir).is_ok() {
                        if std::fs::copy(&extracted, &icon_dest).is_ok() {
                            let _ = std::fs::remove_dir_all(&staging_dir);
                            return icon_dest.to_string_lossy().to_string();
                        }
                    }
                }
            }
        }

        let _ = std::fs::remove_dir_all(&staging_dir);
        "kimi-desktop-linux".to_string()
    }

    pub fn install(&self, spec: &InstallerProviderSpec) -> ProviderInstallOutcome {
        if spec.id != ProviderId::Kimi {
            return ProviderInstallOutcome {
                provider_id: spec.id,
                display_name: spec.display_name.clone(),
                status: InstallStatus::Failed,
                message: "AppImage installer currently supports Kimi Desktop only".to_string(),
                installed_location: None,
            };
        }

        let Some(InstallSource::DirectDownload {
            url,
            allowed_hosts,
            expected_filename,
            ..
        }) = &spec.linux_source
        else {
            return ProviderInstallOutcome {
                provider_id: spec.id,
                display_name: spec.display_name.clone(),
                status: InstallStatus::Failed,
                message: "Kimi Linux source is not configured as an AppImage download".to_string(),
                installed_location: None,
            };
        };

        // 1. Check host architecture compatibility (`amd64` / `x86_64`).
        let os_info = self.system_query.query_os_info();
        let arch_lower = os_info.arch.to_lowercase();
        if !matches!(arch_lower.as_str(), "amd64" | "x86_64") {
            return ProviderInstallOutcome {
                provider_id: spec.id,
                display_name: spec.display_name.clone(),
                status: InstallStatus::Failed,
                message: format!(
                    "Incompatible architecture '{}': '{}' requires x86_64 (amd64)",
                    os_info.arch, expected_filename
                ),
                installed_location: None,
            };
        }

        // 2. Validate download URL against approved HTTPS release hosts.
        if let Err(e) = SecurityValidator::validate_url_against_hosts(url, allowed_hosts) {
            return ProviderInstallOutcome {
                provider_id: spec.id,
                display_name: spec.display_name.clone(),
                status: InstallStatus::Failed,
                message: format!("Kimi AppImage URL validation failed: {e}"),
                installed_location: None,
            };
        }

        let data_home = self.system_query.user_data_home();
        let app_dir = data_home.join("ai-hub/apps/kimi");
        let target_appimage = app_dir.join(expected_filename);
        let staging_download = app_dir.join(format!(".{expected_filename}.staging"));

        let min_bytes = self.system_query.appimage_min_bytes();
        let desktop_dir = data_home.join("applications");
        let desktop_path = desktop_dir.join("ai-hub-kimi.desktop");

        let already_verified_on_disk = self.system_query.is_executable(&target_appimage)
            && self
                .system_query
                .validate_appimage(&target_appimage, &os_info.arch, min_bytes)
                .is_ok();

        // 3. Download safely into staging path, validate BEFORE replacing target binary (skip if valid AppImage already exists).
        if !already_verified_on_disk {
            if let Err(e) = self
                .downloader
                .download(url, &staging_download, allowed_hosts)
            {
                let _ = std::fs::remove_file(&staging_download);
                return ProviderInstallOutcome {
                    provider_id: spec.id,
                    display_name: spec.display_name.clone(),
                    status: InstallStatus::Failed,
                    message: format!("Kimi AppImage download failed: {e}"),
                    installed_location: None,
                };
            }

            if let Err(e) =
                self.system_query
                    .validate_appimage(&staging_download, &os_info.arch, min_bytes)
            {
                let _ = std::fs::remove_file(&staging_download);
                return ProviderInstallOutcome {
                    provider_id: spec.id,
                    display_name: spec.display_name.clone(),
                    status: InstallStatus::Failed,
                    message: format!("Kimi AppImage validation failed: {e}"),
                    installed_location: None,
                };
            }

            if let Err(e) = Self::set_executable_permissions(&staging_download) {
                let _ = std::fs::remove_file(&staging_download);
                return ProviderInstallOutcome {
                    provider_id: spec.id,
                    display_name: spec.display_name.clone(),
                    status: InstallStatus::Failed,
                    message: e,
                    installed_location: None,
                };
            }

            if let Err(e) = std::fs::rename(&staging_download, &target_appimage) {
                let _ = std::fs::remove_file(&staging_download);
                return ProviderInstallOutcome {
                    provider_id: spec.id,
                    display_name: spec.display_name.clone(),
                    status: InstallStatus::Failed,
                    message: format!(
                        "Failed to install Kimi AppImage to '{}': {e}",
                        target_appimage.display()
                    ),
                    installed_location: None,
                };
            }
        }

        // 4. Create idempotent XDG `.desktop` entry pointing to canonical per-user AppImage.
        let icon_val = self.try_install_icon(&target_appimage, &app_dir);
        let desktop_content =
            Self::build_desktop_entry_content(&target_appimage, &icon_val, "0.1.4");
        if let Err(e) = write_atomic_desktop_entry(&desktop_path, &desktop_content) {
            return ProviderInstallOutcome {
                provider_id: spec.id,
                display_name: spec.display_name.clone(),
                status: InstallStatus::Failed,
                message: format!("AppImage installed, but desktop launcher creation failed: {e}"),
                installed_location: Some(target_appimage.to_string_lossy().to_string()),
            };
        }

        // Validate `.desktop` entry structure & target resolution cleanly.
        let search_paths = self.system_query.search_paths();
        match parse_desktop_file(&desktop_path)
            .and_then(|info| validate_desktop_entry(&info, &search_paths, ProviderId::Kimi))
        {
            Ok(_) => {}
            Err(e) => {
                return ProviderInstallOutcome {
                    provider_id: spec.id,
                    display_name: spec.display_name.clone(),
                    status: InstallStatus::Failed,
                    message: format!("Created Kimi desktop launcher failed validation: {e}"),
                    installed_location: Some(target_appimage.to_string_lossy().to_string()),
                };
            }
        }

        if self
            .runner
            .command_exists("desktop-file-validate")
            .is_some()
        {
            if let Some(desktop_str) = desktop_path.to_str() {
                let val_out = self.runner.run(
                    "desktop-file-validate",
                    &[desktop_str],
                    Duration::from_secs(5),
                );
                if !val_out.success {
                    return ProviderInstallOutcome {
                        provider_id: spec.id,
                        display_name: spec.display_name.clone(),
                        status: InstallStatus::Failed,
                        message: format!(
                            "desktop-file-validate rejected '{}': {}",
                            desktop_path.display(),
                            val_out.combined_summary()
                        ),
                        installed_location: Some(target_appimage.to_string_lossy().to_string()),
                    };
                }
            }
        }
        if self
            .runner
            .command_exists("update-desktop-database")
            .is_some()
        {
            if let Some(dir_str) = desktop_dir.to_str() {
                let _ = self.runner.run(
                    "update-desktop-database",
                    &[dir_str],
                    Duration::from_secs(5),
                );
            }
        }

        let mut installed_location = Some(target_appimage.to_string_lossy().to_string());
        if let Some(det) = &self.detector {
            let report = det.detect(spec);
            if report.state != DetectionState::Installed {
                return ProviderInstallOutcome {
                    provider_id: spec.id,
                    display_name: spec.display_name.clone(),
                    status: InstallStatus::Failed,
                    message: format!(
                        "Post-install verification for Kimi AppImage failed: {}",
                        report.details
                    ),
                    installed_location,
                };
            }
            installed_location = report.executable_path.or(installed_location);
        }

        ProviderInstallOutcome {
            provider_id: spec.id,
            display_name: spec.display_name.clone(),
            status: InstallStatus::Success,
            message: format!(
                "Installed Kimi AppImage cleanly to '{}' with launcher '{}'",
                target_appimage.display(),
                desktop_path.display()
            ),
            installed_location,
        }
    }

    pub fn canonical_appimage_path(&self, filename: &str) -> PathBuf {
        self.system_query
            .user_data_home()
            .join("ai-hub/apps/kimi")
            .join(filename)
    }
}
