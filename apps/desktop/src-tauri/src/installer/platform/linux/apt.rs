use crate::domain::provider::ProviderId;
use crate::installer::{
    catalog::{InstallSource, InstallerProviderSpec},
    detection::{DetectionState, ProviderDetector},
    platform::linux::{
        detector::{LinuxDetector, LinuxOsInfo, LinuxSystemQuery},
        downloader::{write_bytes_atomically, LinuxDownloader},
        privilege::{is_permission_failure, LinuxCommandRunner},
    },
    report::{InstallStatus, ProviderInstallOutcome},
    security::SecurityValidator,
};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

pub const ANTHROPIC_KEY_URL: &str = "https://downloads.claude.ai/claude-desktop/key.asc";
pub const ANTHROPIC_KEY_HOST: &str = "downloads.claude.ai";
pub const ANTHROPIC_KEY_FINGERPRINT: &str = "31DDDE24DDFAB679F42D7BD2BAA929FF1A7ECACE";
pub const ANTHROPIC_KEYRING_DEST: &str = "/usr/share/keyrings/claude-desktop-archive-keyring.asc";
pub const ANTHROPIC_APT_LIST_DEST: &str = "/etc/apt/sources.list.d/claude-desktop.list";
pub const ANTHROPIC_APT_SOURCE_LINE: &str = "deb [arch=amd64,arm64 signed-by=/usr/share/keyrings/claude-desktop-archive-keyring.asc] https://downloads.claude.ai/claude-desktop/apt/stable stable main\n";

const APT_TIMEOUT: Duration = Duration::from_secs(300);

/// Checks whether the Linux host satisfies official Anthropic Claude Desktop Linux Beta requirements
/// (Debian 12+ / Ubuntu 22.04+ or compatible APT/dpkg derivative such as Parrot OS 7.3, on amd64/arm64).
pub fn verify_anthropic_linux_compatibility(os: &LinuxOsInfo) -> Result<(), String> {
    let arch_lower = os.arch.to_lowercase();
    let arch_ok = matches!(
        arch_lower.as_str(),
        "amd64" | "x86_64" | "arm64" | "aarch64"
    );
    if !arch_ok {
        return Err(format!(
            "Unsupported architecture '{}': official Claude Desktop for Linux supports x86_64 (amd64) and arm64 only",
            os.arch
        ));
    }

    if !os.has_apt || !os.has_dpkg {
        return Err(format!(
            "Unsupported distribution '{}': official Anthropic Claude Desktop Linux beta requires APT/dpkg (Debian 12+ or Ubuntu 22.04+)",
            os.id
        ));
    }

    let is_debian_or_ubuntu = os.id == "debian"
        || os.id == "ubuntu"
        || os.id_like.iter().any(|p| p == "debian" || p == "ubuntu");
    if !is_debian_or_ubuntu {
        return Err(format!(
            "Unsupported Linux distribution '{}': official Claude Desktop Linux beta only supports Ubuntu 22.04+ and Debian 12+",
            os.id
        ));
    }

    if os.id == "ubuntu" {
        if let Some(major) = parse_leading_u32(&os.version_id) {
            if major < 22 {
                return Err(format!(
                    "Unsupported Ubuntu version '{}': official Claude Desktop requires Ubuntu 22.04 or newer",
                    os.version_id
                ));
            }
        }
    } else if os.id == "debian" {
        if let Some(major) = os
            .debian_version
            .as_deref()
            .and_then(parse_leading_u32)
            .or_else(|| parse_leading_u32(&os.version_id))
        {
            if major < 12 {
                return Err(format!(
                    "Unsupported Debian version '{}': official Claude Desktop requires Debian 12 (Bookworm) or newer",
                    os.version_id
                ));
            }
        }
    } else if let Some(deb_ver) = &os.debian_version {
        if let Some(major) = parse_leading_u32(deb_ver) {
            if major < 12 {
                return Err(format!(
                    "Unsupported Debian base '{}' on '{}': official Claude Desktop requires Debian 12 or newer",
                    deb_ver, os.id
                ));
            }
        }
    }

    Ok(())
}

fn parse_leading_u32(val: &str) -> Option<u32> {
    let digits: String = val.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        None
    } else {
        digits.parse::<u32>().ok()
    }
}

/// Verifies `gpg --show-keys --with-colons` output contains Anthropic's official key fingerprint.
pub fn gpg_colons_has_fingerprint(output: &str, expected_fpr: &str) -> bool {
    output.lines().any(|line| {
        if !line.starts_with("fpr:") {
            return false;
        }
        let parts: Vec<&str> = line.split(':').collect();
        parts
            .get(9)
            .is_some_and(|fpr| fpr.trim().eq_ignore_ascii_case(expected_fpr))
    })
}

/// Installer for official Anthropic Claude Desktop GUI on Debian/Ubuntu Linux via signed APT repo.
pub struct ClaudeAptInstaller {
    runner: Arc<dyn LinuxCommandRunner>,
    downloader: Arc<dyn LinuxDownloader>,
    system_query: Arc<dyn LinuxSystemQuery>,
    detector: Option<Arc<LinuxDetector>>,
}

impl ClaudeAptInstaller {
    pub fn new(
        runner: Arc<dyn LinuxCommandRunner>,
        downloader: Arc<dyn LinuxDownloader>,
        system_query: Arc<dyn LinuxSystemQuery>,
        detector: Option<Arc<LinuxDetector>>,
    ) -> Self {
        Self {
            runner,
            downloader,
            system_query,
            detector,
        }
    }

    fn verify_key_file(&self, key_path: &Path) -> Result<(), String> {
        let key_str = key_path.to_str().ok_or_else(|| {
            format!(
                "Keyring staging path '{}' is not valid UTF-8",
                key_path.display()
            )
        })?;

        let out = self.runner.run(
            "gpg",
            &["--show-keys", "--with-colons", key_str],
            Duration::from_secs(15),
        );
        if !out.success {
            return Err(format!(
                "Failed to inspect Anthropic GPG key '{}': {}",
                key_path.display(),
                out.combined_summary()
            ));
        }

        if !gpg_colons_has_fingerprint(&out.stdout, ANTHROPIC_KEY_FINGERPRINT) {
            return Err(format!(
                "Anthropic GPG signing key fingerprint mismatch: expected {ANTHROPIC_KEY_FINGERPRINT}"
            ));
        }

        Ok(())
    }

    pub fn install(&self, spec: &InstallerProviderSpec) -> ProviderInstallOutcome {
        if spec.id != ProviderId::Claude {
            return ProviderInstallOutcome {
                provider_id: spec.id,
                display_name: spec.display_name.clone(),
                status: InstallStatus::Failed,
                message: "APT installer is restricted to official Anthropic Claude Desktop"
                    .to_string(),
                installed_location: None,
            };
        }

        let package_name = match &spec.linux_source {
            Some(InstallSource::LinuxPackage {
                package_name,
                method,
            }) if method == "apt" => package_name.clone(),
            _ => {
                return ProviderInstallOutcome {
                    provider_id: spec.id,
                    display_name: spec.display_name.clone(),
                    status: InstallStatus::Failed,
                    message: "Claude Linux source is not configured for official APT installation"
                        .to_string(),
                    installed_location: None,
                };
            }
        };

        // 1. Fail closed cleanly if distribution/architecture is unsupported.
        let os_info = self.system_query.query_os_info();
        if let Err(compat_err) = verify_anthropic_linux_compatibility(&os_info) {
            return ProviderInstallOutcome {
                provider_id: spec.id,
                display_name: spec.display_name.clone(),
                status: InstallStatus::Failed,
                message: compat_err,
                installed_location: None,
            };
        }

        // 2. Validate official Anthropic keyring URL & download to user staging dir.
        let allowed_hosts = vec![ANTHROPIC_KEY_HOST.to_string()];
        if let Err(e) =
            SecurityValidator::validate_url_against_hosts(ANTHROPIC_KEY_URL, &allowed_hosts)
        {
            return ProviderInstallOutcome {
                provider_id: spec.id,
                display_name: spec.display_name.clone(),
                status: InstallStatus::Failed,
                message: format!("Official Anthropic signing key URL validation failed: {e}"),
                installed_location: None,
            };
        }

        let cache_dir = self.system_query.user_cache_home().join("ai-hub/apt");
        let staged_key = cache_dir.join("claude-desktop-archive-keyring.asc");
        let staged_list = cache_dir.join("claude-desktop.list");

        if let Err(e) = self
            .downloader
            .download(ANTHROPIC_KEY_URL, &staged_key, &allowed_hosts)
        {
            return ProviderInstallOutcome {
                provider_id: spec.id,
                display_name: spec.display_name.clone(),
                status: InstallStatus::Failed,
                message: format!("Failed to download official Anthropic APT signing key: {e}"),
                installed_location: None,
            };
        }

        // 3. Verify cryptographic key fingerprint before adding APT repository.
        if let Err(e) = self.verify_key_file(&staged_key) {
            return ProviderInstallOutcome {
                provider_id: spec.id,
                display_name: spec.display_name.clone(),
                status: InstallStatus::Failed,
                message: e,
                installed_location: None,
            };
        }

        let Some(staged_key_content) = self.system_query.read_file_if_exists(&staged_key) else {
            return ProviderInstallOutcome {
                provider_id: spec.id,
                display_name: spec.display_name.clone(),
                status: InstallStatus::Failed,
                message: format!(
                    "Downloaded Anthropic keyring file '{}' could not be read",
                    staged_key.display()
                ),
                installed_location: None,
            };
        };

        let existing_keyring = self
            .system_query
            .read_file_if_exists(Path::new(ANTHROPIC_KEYRING_DEST));
        let need_keyring_write = existing_keyring.as_deref() != Some(staged_key_content.as_str());

        let existing_list = self
            .system_query
            .read_file_if_exists(Path::new(ANTHROPIC_APT_LIST_DEST));
        let need_list_write = existing_list.as_deref() != Some(ANTHROPIC_APT_SOURCE_LINE);

        if need_keyring_write {
            let staged_key_str = staged_key.to_string_lossy();
            let out = self.runner.run_elevated(
                "install",
                &["-D", "-m", "0644", &staged_key_str, ANTHROPIC_KEYRING_DEST],
                Duration::from_secs(30),
            );
            if !out.success {
                let detail = out.combined_summary();
                let msg = if is_permission_failure(&out) {
                    format!("Permission denied installing Anthropic APT signing key: {detail}")
                } else {
                    format!("Failed to install Anthropic APT signing key: {detail}")
                };
                return ProviderInstallOutcome {
                    provider_id: spec.id,
                    display_name: spec.display_name.clone(),
                    status: InstallStatus::Failed,
                    message: msg,
                    installed_location: None,
                };
            }
        }

        if need_list_write {
            if let Err(e) =
                write_bytes_atomically(&staged_list, ANTHROPIC_APT_SOURCE_LINE.as_bytes())
            {
                return ProviderInstallOutcome {
                    provider_id: spec.id,
                    display_name: spec.display_name.clone(),
                    status: InstallStatus::Failed,
                    message: format!("Failed to stage Anthropic APT source file: {e}"),
                    installed_location: None,
                };
            }

            let staged_list_str = staged_list.to_string_lossy();
            let out = self.runner.run_elevated(
                "install",
                &[
                    "-D",
                    "-m",
                    "0644",
                    &staged_list_str,
                    ANTHROPIC_APT_LIST_DEST,
                ],
                Duration::from_secs(30),
            );
            if !out.success {
                let detail = out.combined_summary();
                let msg = if is_permission_failure(&out) {
                    format!("Permission denied configuring Anthropic APT repository: {detail}")
                } else {
                    format!("Failed to install Anthropic APT source list: {detail}")
                };
                return ProviderInstallOutcome {
                    provider_id: spec.id,
                    display_name: spec.display_name.clone(),
                    status: InstallStatus::Failed,
                    message: msg,
                    installed_location: None,
                };
            }
        }

        // 4. Refresh APT index & install official `claude-desktop` GUI package.
        let update_out = self
            .runner
            .run_elevated("apt-get", &["update"], Duration::from_secs(120));
        if !update_out.success {
            let detail = update_out.combined_summary();
            let msg = if is_permission_failure(&update_out) {
                format!("Permission denied running 'apt-get update': {detail}")
            } else {
                format!("Failed to update APT package index for Claude Desktop: {detail}")
            };
            return ProviderInstallOutcome {
                provider_id: spec.id,
                display_name: spec.display_name.clone(),
                status: InstallStatus::Failed,
                message: msg,
                installed_location: None,
            };
        }

        let install_out = self.runner.run_elevated(
            "env",
            &[
                "DEBIAN_FRONTEND=noninteractive",
                "apt-get",
                "install",
                "-y",
                &package_name,
            ],
            APT_TIMEOUT,
        );

        if install_out.timed_out {
            return ProviderInstallOutcome {
                provider_id: spec.id,
                display_name: spec.display_name.clone(),
                status: InstallStatus::Failed,
                message: format!(
                    "Official Claude Desktop APT installation timed out after {} seconds",
                    APT_TIMEOUT.as_secs()
                ),
                installed_location: None,
            };
        }

        if !install_out.success {
            let detail = install_out.combined_summary();
            let msg = if is_permission_failure(&install_out) {
                format!("Permission denied installing official Claude Desktop: {detail}")
            } else {
                format!(
                    "APT install '{}' failed (exit {:?}): {detail}",
                    package_name, install_out.status_code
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
                        "APT install reported success, but Claude Desktop GUI binary/desktop launcher verification failed ({})",
                        report.details
                    ),
                    installed_location: report.executable_path,
                };
            }
            installed_location = report.executable_path;
        }

        ProviderInstallOutcome {
            provider_id: spec.id,
            display_name: spec.display_name.clone(),
            status: InstallStatus::Success,
            message: "Installed official Anthropic Claude Desktop GUI via signed APT repository"
                .to_string(),
            installed_location,
        }
    }
}
