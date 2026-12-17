use crate::domain::discovery::DiscoveredSnapPackage;
use crate::domain::provider::ProviderId;
use crate::installer::{
    catalog::{InstallSource, InstallerProviderSpec},
    detection::{DetectionReport, DetectionState, ProviderDetector},
    platform::linux::{
        desktop_entry::{
            default_search_paths, default_xdg_application_dirs, find_desktop_entries_in_dirs,
            is_disallowed_non_gui_target, is_executable_file, is_native_elf_binary,
            resolve_executable_path, validate_desktop_entry_with_resolver, DesktopEntryInfo,
        },
        downloader::validate_elf64_appimage,
        privilege::{LinuxCommandRunner, OsLinuxCommandRunner},
    },
};
use crate::runtime::snap::parse_snap_list_output;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

pub const DEFAULT_APPIMAGE_MIN_BYTES: u64 = 10_000_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SnapQueryStatus {
    Available(Vec<DiscoveredSnapPackage>),
    CliMissing,
    DaemonUnavailable(String),
    ParseError(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapChannelMetadata {
    pub package_name: String,
    pub publisher: Option<String>,
    pub store_url: Option<String>,
    pub channel: String,
    pub channel_version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinuxOsInfo {
    pub id: String,
    pub id_like: Vec<String>,
    pub version_id: String,
    pub debian_version: Option<String>,
    pub arch: String,
    pub has_apt: bool,
    pub has_dpkg: bool,
}

/// System query abstraction for deterministic offline testing of Linux detection and installers.
pub trait LinuxSystemQuery: Send + Sync + std::fmt::Debug {
    fn query_snap_status(&self) -> SnapQueryStatus;
    fn query_snap_store_channel(
        &self,
        package: &str,
        channel: &str,
    ) -> Result<SnapChannelMetadata, String>;
    fn query_os_info(&self) -> LinuxOsInfo;
    fn query_dpkg_installed(&self, package: &str) -> Option<String>;
    fn find_desktop_entries(&self, candidate_ids: &[String]) -> Vec<DesktopEntryInfo>;
    fn resolve_binary(&self, path_or_name: &str) -> Option<PathBuf>;
    fn is_executable(&self, path: &Path) -> bool;
    fn is_native_elf_binary(&self, path: &Path) -> bool;
    fn validate_appimage(
        &self,
        path: &Path,
        expected_arch: &str,
        min_bytes: u64,
    ) -> Result<u64, String>;
    fn appimage_min_bytes(&self) -> u64 {
        DEFAULT_APPIMAGE_MIN_BYTES
    }
    fn user_data_home(&self) -> PathBuf;
    fn user_cache_home(&self) -> PathBuf;
    fn read_file_if_exists(&self, path: &Path) -> Option<String>;
    fn search_paths(&self) -> Vec<PathBuf>;
}

#[derive(Debug)]
pub struct OsLinuxSystemQuery {
    runner: Arc<dyn LinuxCommandRunner>,
}

impl Default for OsLinuxSystemQuery {
    fn default() -> Self {
        Self::new()
    }
}

impl OsLinuxSystemQuery {
    pub fn new() -> Self {
        Self {
            runner: Arc::new(OsLinuxCommandRunner::new()),
        }
    }

    pub fn with_runner(runner: Arc<dyn LinuxCommandRunner>) -> Self {
        Self { runner }
    }
}

/// Parses `snap info --color=never --unicode=never <pkg>` output for publisher and requested channel.
pub fn parse_snap_info_channel(
    package: &str,
    channel: &str,
    stdout: &str,
) -> Result<SnapChannelMetadata, String> {
    let mut publisher: Option<String> = None;
    let mut store_url: Option<String> = None;
    let mut in_channels = false;
    let mut channel_version: Option<String> = None;
    let mut stable_fallback: Option<String> = None;

    let target_channel_key = if channel.contains('/') {
        format!("{channel}:")
    } else {
        format!("latest/{channel}:")
    };

    for raw_line in stdout.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            in_channels = false;
            continue;
        }
        if !raw_line.starts_with(' ') && !raw_line.starts_with('\t') {
            in_channels = false;
        }

        if let Some(val) = trimmed.strip_prefix("publisher:") {
            let clean = val.trim();
            if !clean.is_empty() {
                publisher = Some(clean.to_string());
            }
            continue;
        }
        if let Some(val) = trimmed.strip_prefix("store-url:") {
            let clean = val.trim();
            if !clean.is_empty() {
                store_url = Some(clean.to_string());
            }
            continue;
        }
        if trimmed.starts_with("channels:") {
            in_channels = true;
            continue;
        }

        if in_channels {
            if let Some(rest) = trimmed.strip_prefix(&target_channel_key) {
                let first_tok = rest.split_whitespace().next().unwrap_or("");
                if !first_tok.is_empty() && first_tok != "--" && first_tok != "^" {
                    channel_version = Some(first_tok.to_string());
                } else if first_tok == "^" {
                    channel_version = stable_fallback.clone();
                }
            } else if let Some(rest) = trimmed.strip_prefix("latest/stable:") {
                let first_tok = rest.split_whitespace().next().unwrap_or("");
                if !first_tok.is_empty() && first_tok != "--" {
                    stable_fallback = Some(first_tok.to_string());
                }
            }
        }
    }

    Ok(SnapChannelMetadata {
        package_name: package.to_string(),
        publisher,
        store_url,
        channel: channel.to_string(),
        channel_version,
    })
}

/// Parses `/etc/os-release` key=value metadata safely.
pub fn parse_os_release(content: &str) -> (String, Vec<String>, String, Option<String>) {
    let mut id = String::new();
    let mut id_like = Vec::new();
    let mut version_id = String::new();
    let mut debian_full = None;

    for raw in content.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let clean = v.trim().trim_matches('"').trim_matches('\'').to_string();
        match k.trim() {
            "ID" => id = clean.to_lowercase(),
            "ID_LIKE" => {
                id_like = clean.split_whitespace().map(|s| s.to_lowercase()).collect();
            }
            "VERSION_ID" => version_id = clean,
            "DEBIAN_VERSION_FULL" if !clean.is_empty() => debian_full = Some(clean),
            _ => {}
        }
    }

    (id, id_like, version_id, debian_full)
}

impl LinuxSystemQuery for OsLinuxSystemQuery {
    fn query_snap_status(&self) -> SnapQueryStatus {
        if self.runner.command_exists("snap").is_none() {
            return SnapQueryStatus::CliMissing;
        }

        let out = self.runner.run(
            "snap",
            &["list", "--color=never", "--unicode=never"],
            Duration::from_secs(10),
        );
        if !out.success {
            let msg = out.combined_summary();
            let lower = msg.to_lowercase();
            if lower.contains("no snaps are installed") {
                return SnapQueryStatus::Available(Vec::new());
            }
            if lower.contains("cannot communicate with server")
                || lower.contains("snapd")
                || lower.contains("socket")
                || out.timed_out
            {
                return SnapQueryStatus::DaemonUnavailable(if msg.is_empty() {
                    "snapd daemon did not respond".to_string()
                } else {
                    msg
                });
            }
            return SnapQueryStatus::DaemonUnavailable(if msg.is_empty() {
                "snap list failed".to_string()
            } else {
                msg
            });
        }

        match parse_snap_list_output(&out.stdout) {
            Ok(snaps) => SnapQueryStatus::Available(snaps),
            Err(e) => SnapQueryStatus::ParseError(format!("{e}")),
        }
    }

    fn query_snap_store_channel(
        &self,
        package: &str,
        channel: &str,
    ) -> Result<SnapChannelMetadata, String> {
        if self.runner.command_exists("snap").is_none() {
            return Err("Snap CLI is not installed".to_string());
        }
        let out = self.runner.run(
            "snap",
            &["info", "--color=never", "--unicode=never", package],
            Duration::from_secs(20),
        );
        if !out.success {
            return Err(format!(
                "Snap Store verification failed for '{package}': {}",
                out.combined_summary()
            ));
        }
        parse_snap_info_channel(package, channel, &out.stdout)
    }

    fn query_os_info(&self) -> LinuxOsInfo {
        let os_release = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
        let (id, id_like, version_id, debian_full) = parse_os_release(&os_release);
        let debian_file = std::fs::read_to_string("/etc/debian_version")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let dpkg_arch = {
            let out = self
                .runner
                .run("dpkg", &["--print-architecture"], Duration::from_secs(5));
            if out.success {
                let trimmed = out.stdout.trim().to_string();
                if !trimmed.is_empty() {
                    Some(trimmed)
                } else {
                    None
                }
            } else {
                None
            }
        };

        LinuxOsInfo {
            id,
            id_like,
            version_id,
            debian_version: debian_full.or(debian_file),
            arch: dpkg_arch.unwrap_or_else(|| std::env::consts::ARCH.to_string()),
            has_apt: self.runner.command_exists("apt-get").is_some(),
            has_dpkg: self.runner.command_exists("dpkg").is_some(),
        }
    }

    fn query_dpkg_installed(&self, package: &str) -> Option<String> {
        if self.runner.command_exists("dpkg-query").is_none() {
            return None;
        }
        let out = self.runner.run(
            "dpkg-query",
            &["-W", "-f=${Status}\t${Version}\n", package],
            Duration::from_secs(5),
        );
        if !out.success {
            return None;
        }
        let line = out.stdout.trim();
        let (status, version) = line.split_once('\t')?;
        if status.contains("install ok installed") {
            Some(version.trim().to_string())
        } else {
            None
        }
    }

    fn find_desktop_entries(&self, candidate_ids: &[String]) -> Vec<DesktopEntryInfo> {
        find_desktop_entries_in_dirs(candidate_ids, &default_xdg_application_dirs())
    }

    fn resolve_binary(&self, path_or_name: &str) -> Option<PathBuf> {
        resolve_executable_path(path_or_name, &self.search_paths())
    }

    fn is_executable(&self, path: &Path) -> bool {
        is_executable_file(path)
    }

    fn is_native_elf_binary(&self, path: &Path) -> bool {
        is_native_elf_binary(path)
    }

    fn validate_appimage(
        &self,
        path: &Path,
        expected_arch: &str,
        min_bytes: u64,
    ) -> Result<u64, String> {
        validate_elf64_appimage(path, expected_arch, min_bytes)
    }

    fn user_data_home(&self) -> PathBuf {
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
            let trimmed = xdg.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed);
            }
        }
        let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
        PathBuf::from(home).join(".local/share")
    }

    fn user_cache_home(&self) -> PathBuf {
        if let Ok(xdg) = std::env::var("XDG_CACHE_HOME") {
            let trimmed = xdg.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed);
            }
        }
        let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
        PathBuf::from(home).join(".cache")
    }

    fn read_file_if_exists(&self, path: &Path) -> Option<String> {
        std::fs::read_to_string(path).ok()
    }

    fn search_paths(&self) -> Vec<PathBuf> {
        default_search_paths()
    }
}

/// Production Linux detector handling Snap packages, official Anthropic Claude Desktop APT/GUI,
/// XDG `.desktop` launchers, and per-user AppImages without cross-matching CLI tools.
#[derive(Debug)]
pub struct LinuxDetector {
    query: Arc<dyn LinuxSystemQuery>,
}

impl Default for LinuxDetector {
    fn default() -> Self {
        Self::new()
    }
}

impl LinuxDetector {
    pub fn new() -> Self {
        Self {
            query: Arc::new(OsLinuxSystemQuery::new()),
        }
    }

    pub fn with_query(query: Arc<dyn LinuxSystemQuery>) -> Self {
        Self { query }
    }

    pub fn system_query(&self) -> &Arc<dyn LinuxSystemQuery> {
        &self.query
    }

    pub fn query_snap_status(&self) -> SnapQueryStatus {
        self.query.query_snap_status()
    }

    fn canonical_desktop_ids(provider_id: ProviderId) -> &'static [&'static str] {
        match provider_id {
            ProviderId::ChatGPT => &[
                "chatgpt-desktop-linux_chatgpt-desktop-linux.desktop",
                "chatgpt-desktop_chatgpt-desktop.desktop",
                "chatgpt.desktop",
            ],
            ProviderId::Gemini => &[
                "gemini-desktop_gemini-desktop.desktop",
                "gemini-desktop.desktop",
                "gemini.desktop",
            ],
            ProviderId::Claude => &[
                "com.anthropic.Claude.desktop",
                "claude-desktop.desktop",
                "claude.desktop",
            ],
            ProviderId::Grok => &[
                "grok-desktop_grok-desktop.desktop",
                "grok-desktop.desktop",
                "grok.desktop",
            ],
            ProviderId::Perplexity => &[
                "perplexity-desktop_perplexity-desktop.desktop",
                "perplexity-desktop.desktop",
                "perplexity.desktop",
            ],
            ProviderId::Kimi => &[
                "ai-hub-kimi.desktop",
                "kimi-desktop-linux.desktop",
                "Kimi.desktop",
                "kimi-desktop.desktop",
                "kimi.desktop",
            ],
        }
    }

    fn find_valid_desktop_target(
        &self,
        provider_id: ProviderId,
        ids: &[String],
    ) -> Option<(DesktopEntryInfo, PathBuf)> {
        let entries = self.query.find_desktop_entries(ids);
        for entry in entries {
            if let Ok(resolved) = validate_desktop_entry_with_resolver(&entry, provider_id, |bin| {
                self.query.resolve_binary(bin)
            }) {
                return Some((entry, resolved));
            }
        }
        None
    }

    fn detect_snap_provider(
        &self,
        spec: &InstallerProviderSpec,
        snap_candidates: &[&str],
    ) -> DetectionReport {
        let snap_status = self.query.query_snap_status();
        let desktop_ids: Vec<String> = Self::canonical_desktop_ids(spec.id)
            .iter()
            .map(|s| (*s).to_string())
            .collect();

        match &snap_status {
            SnapQueryStatus::Available(installed) => {
                for &snap_name in snap_candidates {
                    if let Some(pkg) = installed
                        .iter()
                        .find(|s| s.name.eq_ignore_ascii_case(snap_name))
                    {
                        let bin_candidate = format!("/snap/bin/{}", pkg.name);
                        let exe_path = self
                            .query
                            .resolve_binary(&bin_candidate)
                            .or_else(|| self.query.resolve_binary(&pkg.name));
                        let desktop_hit = self.find_valid_desktop_target(spec.id, &desktop_ids);

                        let final_exe =
                            exe_path.or_else(|| desktop_hit.as_ref().map(|(_, p)| p.clone()));
                        if let Some(exe) = final_exe {
                            let extra_note = if spec.id == ProviderId::ChatGPT
                                && pkg.name == "chatgpt-desktop"
                            {
                                " (pre-existing host package recognized; new installs use 'chatgpt-desktop-linux')"
                            } else {
                                ""
                            };
                            return DetectionReport {
                                provider_id: spec.id,
                                state: DetectionState::Installed,
                                details: format!(
                                    "Detected installed Snap package '{}' v{} (rev {}){}",
                                    pkg.name, pkg.version, pkg.revision, extra_note
                                ),
                                executable_path: Some(exe.to_string_lossy().to_string()),
                                package_id: Some(pkg.name.clone()),
                            };
                        }

                        return DetectionReport {
                            provider_id: spec.id,
                            state: DetectionState::DetectionUncertain,
                            details: format!(
                                "Snap package '{}' is listed in 'snap list', but no runnable binary or valid .desktop launcher was found",
                                pkg.name
                            ),
                            executable_path: None,
                            package_id: Some(pkg.name.clone()),
                        };
                    }
                }
            }
            SnapQueryStatus::ParseError(err) => {
                return DetectionReport {
                    provider_id: spec.id,
                    state: DetectionState::DetectionFailed,
                    details: format!("Failed to parse 'snap list' output: {err}"),
                    executable_path: None,
                    package_id: None,
                };
            }
            SnapQueryStatus::CliMissing | SnapQueryStatus::DaemonUnavailable(_) => {}
        }

        // Check valid GUI `.desktop` entries even when Snap is absent/missing this package.
        if let Some((entry, resolved)) = self.find_valid_desktop_target(spec.id, &desktop_ids) {
            return DetectionReport {
                provider_id: spec.id,
                state: DetectionState::Installed,
                details: format!(
                    "Detected valid GUI desktop entry '{}' -> {}",
                    entry.path.display(),
                    resolved.display()
                ),
                executable_path: Some(resolved.to_string_lossy().to_string()),
                package_id: Some(entry.desktop_id),
            };
        }

        let snap_note = match snap_status {
            SnapQueryStatus::CliMissing => " (Snap CLI is not installed on this host)",
            SnapQueryStatus::DaemonUnavailable(ref reason) => {
                if reason.is_empty() {
                    " (snapd daemon is unavailable)"
                } else {
                    " (snapd daemon is currently unavailable)"
                }
            }
            _ => "",
        };

        DetectionReport {
            provider_id: spec.id,
            state: DetectionState::NotInstalled,
            details: format!(
                "{} is not installed (expected Snap '{}'){}",
                spec.display_name,
                snap_candidates.first().copied().unwrap_or(""),
                snap_note
            ),
            executable_path: None,
            package_id: None,
        }
    }

    fn detect_claude_desktop(&self, spec: &InstallerProviderSpec) -> DetectionReport {
        let desktop_ids: Vec<String> = Self::canonical_desktop_ids(ProviderId::Claude)
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        let dpkg_version = self.query.query_dpkg_installed("claude-desktop");

        let candidate_bins = [
            "/usr/lib/claude-desktop/claude-desktop",
            "/usr/bin/claude-desktop",
            "/usr/local/bin/claude-desktop",
            "claude-desktop",
        ];

        let mut verified_gui_exe: Option<PathBuf> = None;
        for cand in candidate_bins {
            if let Some(resolved) = self.query.resolve_binary(cand) {
                if !is_disallowed_non_gui_target(cand, Some(&resolved), ProviderId::Claude)
                    && self.query.is_executable(&resolved)
                    && self.query.is_native_elf_binary(&resolved)
                {
                    verified_gui_exe = Some(resolved);
                    break;
                }
            }
        }

        let valid_desktop = self.find_valid_desktop_target(ProviderId::Claude, &desktop_ids);

        match (verified_gui_exe, valid_desktop) {
            (Some(exe), Some((entry, _desktop_exe))) => {
                let ver_note = dpkg_version
                    .as_deref()
                    .map(|v| format!(" v{v}"))
                    .unwrap_or_default();
                DetectionReport {
                    provider_id: spec.id,
                    state: DetectionState::Installed,
                    details: format!(
                        "Detected Claude Desktop GUI{ver_note} at {} with desktop entry '{}'",
                        exe.display(),
                        entry.path.display()
                    ),
                    executable_path: Some(exe.to_string_lossy().to_string()),
                    package_id: Some("claude-desktop".to_string()),
                }
            }
            (None, Some((entry, desktop_exe)))
                if self.query.is_executable(&desktop_exe)
                    && self.query.is_native_elf_binary(&desktop_exe) =>
            {
                DetectionReport {
                    provider_id: spec.id,
                    state: DetectionState::Installed,
                    details: format!(
                        "Detected Claude Desktop GUI via desktop entry '{}' -> {}",
                        entry.path.display(),
                        desktop_exe.display()
                    ),
                    executable_path: Some(desktop_exe.to_string_lossy().to_string()),
                    package_id: Some("claude-desktop".to_string()),
                }
            }
            (Some(exe), None) => DetectionReport {
                provider_id: spec.id,
                state: DetectionState::DetectionUncertain,
                details: format!(
                    "Claude Desktop binary found at {}, but no valid GUI .desktop launcher was detected",
                    exe.display()
                ),
                executable_path: Some(exe.to_string_lossy().to_string()),
                package_id: Some("claude-desktop".to_string()),
            },
            (None, _) => {
                let pkg_note = dpkg_version
                    .map(|v| format!(" (dpkg records v{v} but GUI binary is missing)"))
                    .unwrap_or_default();
                DetectionReport {
                    provider_id: spec.id,
                    state: DetectionState::NotInstalled,
                    details: format!(
                        "Claude Desktop GUI is not installed via official Anthropic package{pkg_note}"
                    ),
                    executable_path: None,
                    package_id: None,
                }
            }
        }
    }

    fn detect_kimi_appimage(&self, spec: &InstallerProviderSpec) -> DetectionReport {
        let os_info = self.query.query_os_info();
        let min_bytes = self.query.appimage_min_bytes();
        let expected_filename = match &spec.linux_source {
            Some(InstallSource::DirectDownload {
                expected_filename, ..
            }) => expected_filename.as_str(),
            _ => "Kimi_0.1.4_amd64.AppImage",
        };

        let app_dir = self.query.user_data_home().join("ai-hub/apps/kimi");
        let canonical_appimage = app_dir.join(expected_filename);

        let desktop_ids: Vec<String> = Self::canonical_desktop_ids(ProviderId::Kimi)
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        let desktop_entries = self.query.find_desktop_entries(&desktop_ids);

        let mut valid_desktop: Option<(DesktopEntryInfo, PathBuf)> = None;
        for entry in desktop_entries {
            if let Ok(resolved) =
                validate_desktop_entry_with_resolver(&entry, ProviderId::Kimi, |bin| {
                    self.query.resolve_binary(bin)
                })
            {
                if self
                    .query
                    .validate_appimage(&resolved, &os_info.arch, min_bytes)
                    .is_ok()
                {
                    valid_desktop = Some((entry, resolved));
                    break;
                }
            }
        }

        let candidate_appimage = if self.query.is_executable(&canonical_appimage)
            && self
                .query
                .validate_appimage(&canonical_appimage, &os_info.arch, min_bytes)
                .is_ok()
        {
            Some(canonical_appimage)
        } else {
            valid_desktop.as_ref().map(|(_, p)| p.clone())
        };

        match (candidate_appimage, valid_desktop) {
            (Some(exe), Some((entry, _))) => DetectionReport {
                provider_id: spec.id,
                state: DetectionState::Installed,
                details: format!(
                    "Detected verified Kimi AppImage at {} with launcher '{}'",
                    exe.display(),
                    entry.path.display()
                ),
                executable_path: Some(exe.to_string_lossy().to_string()),
                package_id: exe
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(|s| s.to_string()),
            },
            (Some(exe), None) => DetectionReport {
                provider_id: spec.id,
                state: DetectionState::NotInstalled,
                details: format!(
                    "Kimi AppImage exists at {}, but .desktop launcher is missing or invalid; installing launcher",
                    exe.display()
                ),
                executable_path: Some(exe.to_string_lossy().to_string()),
                package_id: exe
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(|s| s.to_string()),
            },
            (None, _) => DetectionReport {
                provider_id: spec.id,
                state: DetectionState::NotInstalled,
                details: "Kimi Desktop AppImage is not installed".to_string(),
                executable_path: None,
                package_id: None,
            },
        }
    }
}

impl ProviderDetector for LinuxDetector {
    fn detect(&self, spec: &InstallerProviderSpec) -> DetectionReport {
        match spec.id {
            ProviderId::ChatGPT => {
                // Prefer chatgpt-desktop-linux for canonical check while recognizing existing chatgpt-desktop.
                self.detect_snap_provider(spec, &["chatgpt-desktop-linux", "chatgpt-desktop"])
            }
            ProviderId::Gemini => self.detect_snap_provider(spec, &["gemini-desktop"]),
            ProviderId::Grok => self.detect_snap_provider(spec, &["grok-desktop"]),
            ProviderId::Perplexity => self.detect_snap_provider(spec, &["perplexity-desktop"]),
            ProviderId::Claude => self.detect_claude_desktop(spec),
            ProviderId::Kimi => self.detect_kimi_appimage(spec),
        }
    }

    fn detect_all(&self, specs: &[InstallerProviderSpec]) -> Vec<DetectionReport> {
        let snap_status = self.query.query_snap_status();
        let desktop_map = self.detect_batch_snap_helper(&snap_status);
        let _ = desktop_map;
        specs.iter().map(|spec| self.detect(spec)).collect()
    }
}

impl LinuxDetector {
    fn detect_batch_snap_helper(&self, _status: &SnapQueryStatus) -> HashSet<String> {
        HashSet::new()
    }
}
