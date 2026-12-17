use super::{
    apt::{
        gpg_colons_has_fingerprint, verify_anthropic_linux_compatibility, ANTHROPIC_APT_LIST_DEST,
        ANTHROPIC_KEYRING_DEST, ANTHROPIC_KEY_FINGERPRINT, ANTHROPIC_KEY_URL,
    },
    desktop_entry::{
        is_disallowed_non_gui_target, parse_desktop_str, validate_desktop_entry, DesktopEntryInfo,
    },
    detector::{
        parse_os_release, parse_snap_info_channel, LinuxDetector, LinuxOsInfo, LinuxSystemQuery,
        SnapChannelMetadata, SnapQueryStatus,
    },
    downloader::{evaluate_redirect_hop, validate_elf64_appimage, LinuxDownloader},
    launcher::{LinuxAppLauncher, LinuxProcessChecker},
    privilege::{CommandOutput, LinuxCommandRunner},
    LinuxInstallerBackend,
};
use crate::domain::discovery::DiscoveredSnapPackage;
use crate::domain::provider::ProviderId;
use crate::installer::{
    catalog::InstallerCatalog,
    detection::{DetectionState, ProviderDetector},
    orchestrator::InstallerOrchestrator,
    planner::PlannedAction,
    platform::PlatformInstallerBackend,
    report::{InstallStatus, InstallationReport},
    security::ProviderConsent,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

struct TempTestDir {
    path: PathBuf,
}

impl TempTestDir {
    fn new(prefix: &str) -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir =
            std::env::temp_dir().join(format!("ai-hub-{prefix}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create test temp dir");
        Self { path: dir }
    }
}

impl Drop for TempTestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn make_elf64_appimage_bytes(
    e_machine: u16,
    include_appimage_magic: bool,
    total_len: usize,
) -> Vec<u8> {
    let len = total_len.max(64);
    let mut buf = vec![0u8; len];
    buf[0..4].copy_from_slice(b"\x7fELF");
    buf[4] = 2; // EI_CLASS = 64-bit
    buf[5] = 1; // EI_DATA = little-endian
    buf[6] = 1; // EI_VERSION
    if include_appimage_magic {
        buf[8..11].copy_from_slice(b"AI\x02");
    }
    let mach_bytes = e_machine.to_le_bytes();
    buf[18] = mach_bytes[0];
    buf[19] = mach_bytes[1];
    buf
}

fn make_elf64_binary_bytes() -> Vec<u8> {
    make_elf64_appimage_bytes(0x003E, false, 128)
}

#[derive(Debug, Default)]
struct MockState {
    temp_root: PathBuf,
    snap_status: Option<SnapQueryStatus>,
    snap_store_channels: HashMap<(String, String), Result<SnapChannelMetadata, String>>,
    os_info: Option<LinuxOsInfo>,
    dpkg_versions: HashMap<String, String>,
    desktop_entries: Vec<DesktopEntryInfo>,
    resolved_binaries: HashMap<String, PathBuf>,
    executable_paths: HashSet<PathBuf>,
    native_elf_paths: HashSet<PathBuf>,
    files: HashMap<PathBuf, String>,
    search_paths: Vec<PathBuf>,
    data_home: PathBuf,
    cache_home: PathBuf,
    appimage_min_bytes: u64,
    bypass_mock_appimage_validation: bool,
}

#[derive(Debug)]
struct MockLinuxEnv {
    state: Arc<RwLock<MockState>>,
    executed: Arc<Mutex<Vec<(String, Vec<String>, bool)>>>,
    permission_denied_for: Arc<RwLock<HashSet<String>>>,
    failing_installs: Arc<RwLock<HashMap<String, String>>>,
    fake_gpg_fingerprint: Arc<RwLock<String>>,
    fake_appimage_payload: Arc<RwLock<Vec<u8>>>,
    download_error_for: Arc<RwLock<HashMap<String, String>>>,
    skip_post_install_mutation_for: Arc<RwLock<HashSet<String>>>,
}

impl MockLinuxEnv {
    fn new(root: &Path) -> Self {
        let os_info = LinuxOsInfo {
            id: "parrot".to_string(),
            id_like: vec!["debian".to_string()],
            version_id: "7.3".to_string(),
            debian_version: Some("13.5".to_string()),
            arch: "x86_64".to_string(),
            has_apt: true,
            has_dpkg: true,
        };
        let state = MockState {
            temp_root: root.to_path_buf(),
            snap_status: Some(SnapQueryStatus::Available(Vec::new())),
            os_info: Some(os_info),
            data_home: root.join("local/share"),
            cache_home: root.join("cache"),
            appimage_min_bytes: 64,
            search_paths: vec![root.join("bin"), root.join("snap/bin")],
            ..Default::default()
        };
        Self {
            state: Arc::new(RwLock::new(state)),
            executed: Arc::new(Mutex::new(Vec::new())),
            permission_denied_for: Arc::new(RwLock::new(HashSet::new())),
            failing_installs: Arc::new(RwLock::new(HashMap::new())),
            fake_gpg_fingerprint: Arc::new(RwLock::new(ANTHROPIC_KEY_FINGERPRINT.to_string())),
            fake_appimage_payload: Arc::new(RwLock::new(make_elf64_appimage_bytes(
                0x003E, true, 512,
            ))),
            download_error_for: Arc::new(RwLock::new(HashMap::new())),
            skip_post_install_mutation_for: Arc::new(RwLock::new(HashSet::new())),
        }
    }

    fn backend(self: &Arc<Self>) -> LinuxInstallerBackend {
        LinuxInstallerBackend::with_dependencies(
            self.clone(),
            self.clone(),
            self.clone(),
            LinuxAppLauncher::with_components(Box::new(MockProcessChecker::default()), Vec::new()),
        )
    }

    fn orchestrator(self: &Arc<Self>) -> InstallerOrchestrator {
        let mut orch = InstallerOrchestrator::new(Box::new(self.backend()));
        orch.set_auto_launch(false);
        orch
    }

    fn detector(self: &Arc<Self>) -> LinuxDetector {
        LinuxDetector::with_query(self.clone())
    }
}

impl LinuxSystemQuery for MockLinuxEnv {
    fn query_snap_status(&self) -> SnapQueryStatus {
        self.state
            .read()
            .unwrap()
            .snap_status
            .clone()
            .unwrap_or(SnapQueryStatus::CliMissing)
    }

    fn query_snap_store_channel(
        &self,
        package: &str,
        channel: &str,
    ) -> Result<SnapChannelMetadata, String> {
        let map = &self.state.read().unwrap().snap_store_channels;
        match map.get(&(package.to_string(), channel.to_string())) {
            Some(res) => res.clone(),
            None => Err(format!("No snap found for '{package}' ({channel})")),
        }
    }

    fn query_os_info(&self) -> LinuxOsInfo {
        self.state.read().unwrap().os_info.clone().unwrap()
    }

    fn query_dpkg_installed(&self, package: &str) -> Option<String> {
        self.state
            .read()
            .unwrap()
            .dpkg_versions
            .get(package)
            .cloned()
    }

    fn find_desktop_entries(&self, candidate_ids: &[String]) -> Vec<DesktopEntryInfo> {
        let mut found = Vec::new();
        for entry in &self.state.read().unwrap().desktop_entries {
            if candidate_ids.iter().any(|id| id == &entry.desktop_id) {
                found.push(entry.clone());
            }
        }
        let app_dir = self.user_data_home().join("applications");
        found.extend(super::desktop_entry::find_desktop_entries_in_dirs(
            candidate_ids,
            &[app_dir],
        ));
        found
    }

    fn resolve_binary(&self, path_or_name: &str) -> Option<PathBuf> {
        if let Some(mapped) = self
            .state
            .read()
            .unwrap()
            .resolved_binaries
            .get(path_or_name)
        {
            return Some(mapped.clone());
        }
        let p = PathBuf::from(path_or_name);
        if p.starts_with(&self.state.read().unwrap().temp_root)
            && p.is_file()
            && self.is_executable(&p)
        {
            return Some(p);
        }
        None
    }

    fn is_executable(&self, path: &Path) -> bool {
        let st = self.state.read().unwrap();
        if st.executable_paths.contains(path) {
            return true;
        }
        if !path.starts_with(&st.temp_root) {
            return false;
        }
        drop(st);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Ok(meta) = std::fs::metadata(path) {
                return meta.is_file() && (meta.permissions().mode() & 0o111) != 0;
            }
        }
        #[cfg(not(unix))]
        {
            if path.is_file() {
                return true;
            }
        }
        false
    }

    fn is_native_elf_binary(&self, path: &Path) -> bool {
        let st = self.state.read().unwrap();
        if st.native_elf_paths.contains(path) {
            return true;
        }
        if !path.starts_with(&st.temp_root) {
            return false;
        }
        drop(st);
        super::desktop_entry::is_native_elf_binary(path)
    }

    fn validate_appimage(
        &self,
        path: &Path,
        expected_arch: &str,
        min_bytes: u64,
    ) -> Result<u64, String> {
        if self.state.read().unwrap().bypass_mock_appimage_validation {
            return Ok(min_bytes.max(128));
        }
        validate_elf64_appimage(path, expected_arch, min_bytes)
    }

    fn appimage_min_bytes(&self) -> u64 {
        self.state.read().unwrap().appimage_min_bytes
    }

    fn user_data_home(&self) -> PathBuf {
        self.state.read().unwrap().data_home.clone()
    }

    fn user_cache_home(&self) -> PathBuf {
        self.state.read().unwrap().cache_home.clone()
    }

    fn read_file_if_exists(&self, path: &Path) -> Option<String> {
        let st = self.state.read().unwrap();
        if let Some(content) = st.files.get(path) {
            return Some(content.clone());
        }
        if !path.starts_with(&st.temp_root) {
            return None;
        }
        drop(st);
        std::fs::read_to_string(path).ok()
    }

    fn search_paths(&self) -> Vec<PathBuf> {
        self.state.read().unwrap().search_paths.clone()
    }
}

impl LinuxCommandRunner for MockLinuxEnv {
    fn run(&self, program: &str, args: &[&str], _timeout: Duration) -> CommandOutput {
        self.executed.lock().unwrap().push((
            program.to_string(),
            args.iter().map(|s| (*s).to_string()).collect(),
            false,
        ));

        if program == "gpg" && args.contains(&"--with-colons") {
            let fpr = self.fake_gpg_fingerprint.read().unwrap().clone();
            return CommandOutput {
                status_code: Some(0),
                success: true,
                stdout: format!(
                    "pub:u:4096:1:BAA929FF1A7ECACE:1774828800:::u:::scESC:\nfpr:::::::::{fpr}:\n"
                ),
                stderr: String::new(),
                timed_out: false,
                error: None,
            };
        }

        CommandOutput {
            status_code: Some(0),
            success: true,
            stdout: String::new(),
            stderr: String::new(),
            timed_out: false,
            error: None,
        }
    }

    fn run_elevated(&self, program: &str, args: &[&str], _timeout: Duration) -> CommandOutput {
        self.executed.lock().unwrap().push((
            program.to_string(),
            args.iter().map(|s| (*s).to_string()).collect(),
            true,
        ));

        let joined_args = args.join(" ");
        for denied_key in self.permission_denied_for.read().unwrap().iter() {
            if program == denied_key || joined_args.contains(denied_key) {
                return CommandOutput {
                    status_code: Some(126),
                    success: false,
                    stdout: String::new(),
                    stderr:
                        "Error executing command as another user: Request dismissed / Permission denied"
                            .to_string(),
                    timed_out: false,
                    error: None,
                };
            }
        }

        for (fail_key, fail_msg) in self.failing_installs.read().unwrap().iter() {
            if joined_args.contains(fail_key) {
                return CommandOutput {
                    status_code: Some(1),
                    success: false,
                    stdout: String::new(),
                    stderr: fail_msg.clone(),
                    timed_out: false,
                    error: None,
                };
            }
        }

        let mut st = self.state.write().unwrap();
        let skip_mut = self.skip_post_install_mutation_for.read().unwrap().clone();
        if program == "snap" && args.first() == Some(&"install") {
            let pkg = args[1].to_string();
            if !skip_mut.contains(&pkg) {
                let exe = PathBuf::from(format!("/snap/bin/{pkg}"));
                st.resolved_binaries
                    .insert(exe.to_string_lossy().to_string(), exe.clone());
                st.executable_paths.insert(exe);
                if let Some(SnapQueryStatus::Available(list)) = &mut st.snap_status {
                    list.push(DiscoveredSnapPackage {
                        name: pkg,
                        version: "1.0.0".to_string(),
                        revision: "10".to_string(),
                        tracking: "latest/stable".to_string(),
                        publisher: Some("verified-pub".to_string()),
                        notes: None,
                    });
                }
            }
        } else if (program == "env" && args.contains(&"claude-desktop"))
            || (program == "apt-get" && args.contains(&"claude-desktop"))
        {
            if !skip_mut.contains("claude-desktop") {
                let exe = PathBuf::from("/usr/lib/claude-desktop/claude-desktop");
                st.resolved_binaries.insert(
                    "/usr/lib/claude-desktop/claude-desktop".to_string(),
                    exe.clone(),
                );
                st.resolved_binaries
                    .insert("/usr/bin/claude-desktop".to_string(), exe.clone());
                st.resolved_binaries
                    .insert("claude-desktop".to_string(), exe.clone());
                st.executable_paths.insert(exe.clone());
                st.native_elf_paths.insert(exe);
                st.dpkg_versions
                    .insert("claude-desktop".to_string(), "18.19841.1".to_string());
                st.desktop_entries.push(DesktopEntryInfo {
                    path: PathBuf::from("/usr/share/applications/com.anthropic.Claude.desktop"),
                    desktop_id: "com.anthropic.Claude.desktop".to_string(),
                    entry_type: "Application".to_string(),
                    name: "Claude".to_string(),
                    exec_raw: "claude-desktop %U".to_string(),
                    exec_binary: Some("claude-desktop".to_string()),
                    try_exec: None,
                    icon: Some("claude-desktop".to_string()),
                    terminal: false,
                    no_display: false,
                    hidden: false,
                    startup_wm_class: Some("com.anthropic.Claude".to_string()),
                    version: None,
                });
            }
        } else if program == "install" {
            if args.last() == Some(&ANTHROPIC_KEYRING_DEST) {
                st.files
                    .insert(PathBuf::from(ANTHROPIC_KEYRING_DEST), "KEY".to_string());
            } else if args.last() == Some(&ANTHROPIC_APT_LIST_DEST) {
                st.files
                    .insert(PathBuf::from(ANTHROPIC_APT_LIST_DEST), "LIST".to_string());
            }
        }

        CommandOutput {
            status_code: Some(0),
            success: true,
            stdout: "Installed cleanly".to_string(),
            stderr: String::new(),
            timed_out: false,
            error: None,
        }
    }

    fn effective_uid(&self) -> u32 {
        1000
    }

    fn command_exists(&self, _program: &str) -> Option<PathBuf> {
        Some(PathBuf::from("/usr/bin/mock"))
    }
}

impl LinuxDownloader for MockLinuxEnv {
    fn resolve_redirect(&self, url: &str, _allowed_hosts: &[String]) -> Result<String, String> {
        Ok(url.to_string())
    }

    fn download(
        &self,
        url: &str,
        destination: &Path,
        allowed_hosts: &[String],
    ) -> Result<u64, String> {
        crate::installer::security::SecurityValidator::validate_url_against_hosts(
            url,
            allowed_hosts,
        )
        .map_err(|e| format!("{e}"))?;

        if let Some(err) = self.download_error_for.read().unwrap().get(url) {
            return Err(err.clone());
        }

        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }

        if url == ANTHROPIC_KEY_URL {
            let content =
                b"-----BEGIN PGP PUBLIC KEY BLOCK-----\nmock-key\n-----END PGP PUBLIC KEY BLOCK-----\n";
            std::fs::write(destination, content).map_err(|e| e.to_string())?;
            return Ok(content.len() as u64);
        }

        let payload = self.fake_appimage_payload.read().unwrap().clone();
        std::fs::write(destination, &payload).map_err(|e| e.to_string())?;
        Ok(payload.len() as u64)
    }
}

#[derive(Debug, Default)]
struct MockProcessChecker {
    running: bool,
    spawn_pid: u32,
    spawn_err: Option<String>,
}

impl LinuxProcessChecker for MockProcessChecker {
    fn is_ai_hub_running(&self, _expected_path: Option<&Path>) -> bool {
        self.running
    }

    fn spawn_detached(&self, _exe_path: &Path) -> Result<u32, String> {
        if let Some(err) = &self.spawn_err {
            Err(err.clone())
        } else {
            Ok(if self.spawn_pid == 0 {
                9999
            } else {
                self.spawn_pid
            })
        }
    }
}

#[test]
fn test_already_installed_and_missing_snap_detection_including_parrot_chatgpt_and_gemini() {
    let tmp = TempTestDir::new("snap-detect");
    let env = Arc::new(MockLinuxEnv::new(&tmp.path));
    {
        let mut st = env.state.write().unwrap();
        st.snap_status = Some(SnapQueryStatus::Available(vec![
            DiscoveredSnapPackage {
                name: "chatgpt-desktop".to_string(),
                version: "1.0.7".to_string(),
                revision: "8".to_string(),
                tracking: "latest/stable".to_string(),
                publisher: Some("joshua-redmond".to_string()),
                notes: None,
            },
            DiscoveredSnapPackage {
                name: "gemini-desktop".to_string(),
                version: "0.6.0-8-g4030885fbb".to_string(),
                revision: "51".to_string(),
                tracking: "latest/stable".to_string(),
                publisher: Some("ken-vandine*".to_string()),
                notes: None,
            },
        ]));
        st.resolved_binaries.insert(
            "/snap/bin/chatgpt-desktop".to_string(),
            PathBuf::from("/snap/bin/chatgpt-desktop"),
        );
        st.resolved_binaries.insert(
            "/snap/bin/gemini-desktop".to_string(),
            PathBuf::from("/snap/bin/gemini-desktop"),
        );
        st.executable_paths
            .insert(PathBuf::from("/snap/bin/chatgpt-desktop"));
        st.executable_paths
            .insert(PathBuf::from("/snap/bin/gemini-desktop"));
    }

    let catalog = InstallerCatalog::new();
    let detector = env.detector();

    let chatgpt = detector.detect(catalog.get(ProviderId::ChatGPT).unwrap());
    assert_eq!(chatgpt.state, DetectionState::Installed);
    assert_eq!(chatgpt.package_id.as_deref(), Some("chatgpt-desktop"));

    let gemini = detector.detect(catalog.get(ProviderId::Gemini).unwrap());
    assert_eq!(gemini.state, DetectionState::Installed);
    assert_eq!(gemini.package_id.as_deref(), Some("gemini-desktop"));

    let perplexity = detector.detect(catalog.get(ProviderId::Perplexity).unwrap());
    assert_eq!(perplexity.state, DetectionState::NotInstalled);
}

#[test]
fn test_snap_install_uses_chatgpt_desktop_linux_not_chatgpt_desktop() {
    let tmp = TempTestDir::new("chatgpt-linux-pkg");
    let env = Arc::new(MockLinuxEnv::new(&tmp.path));
    let orch = env.orchestrator();

    let ids = [ProviderId::ChatGPT, ProviderId::Perplexity];
    let detections = orch.run_pre_detection(&ids);
    let plan = orch.build_plan(&ids, &detections);
    assert_eq!(plan.items[0].action, PlannedAction::Install);
    assert_eq!(plan.items[1].action, PlannedAction::Install);

    let report = orch.execute_plan(&plan);
    assert_eq!(report.outcomes[0].status, InstallStatus::Success);
    assert_eq!(report.outcomes[1].status, InstallStatus::Success);

    let cmds = env.executed.lock().unwrap();
    assert!(cmds.iter().any(|(prog, args, elev)| {
        prog == "snap"
            && *elev
            && args == &vec!["install".to_string(), "chatgpt-desktop-linux".to_string()]
    }));
    assert!(!cmds
        .iter()
        .any(|(_, args, _)| args.iter().any(|a| a == "chatgpt-desktop")));
    assert!(cmds.iter().any(|(prog, args, elev)| {
        prog == "snap"
            && *elev
            && args == &vec!["install".to_string(), "perplexity-desktop".to_string()]
    }));
}

#[test]
fn test_grok_edge_channel_verification_and_failure_isolation() {
    let tmp = TempTestDir::new("grok-channel");
    let env = Arc::new(MockLinuxEnv::new(&tmp.path));

    // Case 1: Missing edge channel fails ONLY Grok, leaving Perplexity succeeding
    {
        let mut st = env.state.write().unwrap();
        st.snap_store_channels.insert(
            ("grok-desktop".to_string(), "edge".to_string()),
            Ok(SnapChannelMetadata {
                package_name: "grok-desktop".to_string(),
                publisher: Some("omii56".to_string()),
                store_url: Some("https://snapcraft.io/grok-desktop".to_string()),
                channel: "edge".to_string(),
                channel_version: None,
            }),
        );
    }

    let orch = env.orchestrator();
    let ids = [ProviderId::Grok, ProviderId::Perplexity];
    let det = orch.run_pre_detection(&ids);
    let plan = orch.build_plan(&ids, &det);
    let report = orch.execute_plan(&plan);

    assert_eq!(report.outcomes[0].provider_id, ProviderId::Grok);
    assert_eq!(report.outcomes[0].status, InstallStatus::Failed);
    assert!(report.outcomes[0].message.contains("edge"));
    assert_eq!(report.outcomes[1].provider_id, ProviderId::Perplexity);
    assert_eq!(report.outcomes[1].status, InstallStatus::Success);

    // Case 2: Valid edge channel passes `--edge` explicitly
    {
        let mut st = env.state.write().unwrap();
        st.snap_store_channels.insert(
            ("grok-desktop".to_string(), "edge".to_string()),
            Ok(SnapChannelMetadata {
                package_name: "grok-desktop".to_string(),
                publisher: Some("Umar Javaid (omii56)".to_string()),
                store_url: Some("https://snapcraft.io/grok-desktop".to_string()),
                channel: "edge".to_string(),
                channel_version: Some("1.0.0".to_string()),
            }),
        );
    }
    let orch2 = env.orchestrator();
    let det2 = orch2.run_pre_detection(&[ProviderId::Grok]);
    let plan2 = orch2.build_plan(&[ProviderId::Grok], &det2);
    let report2 = orch2.execute_plan(&plan2);
    assert_eq!(report2.outcomes[0].status, InstallStatus::Success);

    let cmds = env.executed.lock().unwrap();
    assert!(cmds.iter().any(|(prog, args, elev)| {
        prog == "snap"
            && *elev
            && args
                == &vec![
                    "install".to_string(),
                    "grok-desktop".to_string(),
                    "--edge".to_string(),
                ]
    }));
}

#[test]
fn test_missing_snap_support_fails_snap_providers_without_blocking_claude_or_kimi() {
    let tmp = TempTestDir::new("missing-snap");
    let env = Arc::new(MockLinuxEnv::new(&tmp.path));
    {
        let mut st = env.state.write().unwrap();
        st.snap_status = Some(SnapQueryStatus::CliMissing);
    }

    let orch = env.orchestrator();
    let ids = [ProviderId::ChatGPT, ProviderId::Claude, ProviderId::Kimi];
    let det = orch.run_pre_detection(&ids);
    let plan = orch.build_plan(&ids, &det);
    let report = orch.execute_plan(&plan);

    assert_eq!(report.outcomes[0].provider_id, ProviderId::ChatGPT);
    assert_eq!(report.outcomes[0].status, InstallStatus::Failed);
    assert!(report.outcomes[0]
        .message
        .contains("Snap support is missing"));

    assert_eq!(report.outcomes[1].provider_id, ProviderId::Claude);
    assert_eq!(report.outcomes[1].status, InstallStatus::Success);

    assert_eq!(report.outcomes[2].provider_id, ProviderId::Kimi);
    assert_eq!(report.outcomes[2].status, InstallStatus::Success);
}

#[test]
fn test_permission_failure_and_individual_provider_failure_isolation() {
    let tmp = TempTestDir::new("perm-fail");
    let env = Arc::new(MockLinuxEnv::new(&tmp.path));
    env.permission_denied_for
        .write()
        .unwrap()
        .insert("snap".to_string());

    let orch = env.orchestrator();
    let ids = [ProviderId::Perplexity, ProviderId::Kimi];
    let det = orch.run_pre_detection(&ids);
    let plan = orch.build_plan(&ids, &det);
    let report = orch.execute_plan(&plan);

    assert_eq!(report.outcomes[0].status, InstallStatus::Failed);
    assert!(report.outcomes[0].message.contains("Permission denied"));
    assert_eq!(report.outcomes[1].status, InstallStatus::Success);
}

#[test]
fn test_repeated_installation_is_idempotent_without_duplicate_launchers() {
    let tmp = TempTestDir::new("idempotent");
    let env = Arc::new(MockLinuxEnv::new(&tmp.path));
    let ids = [ProviderId::Claude, ProviderId::Kimi, ProviderId::Perplexity];

    let orch1 = env.orchestrator();
    let det1 = orch1.run_pre_detection(&ids);
    let plan1 = orch1.build_plan(&ids, &det1);
    assert!(plan1
        .items
        .iter()
        .all(|item| item.action == PlannedAction::Install));
    let report1 = orch1.execute_plan(&plan1);
    assert!(report1
        .outcomes
        .iter()
        .all(|o| o.status == InstallStatus::Success));

    env.executed.lock().unwrap().clear();

    let orch2 = env.orchestrator();
    let det2 = orch2.run_pre_detection(&ids);
    let plan2 = orch2.build_plan(&ids, &det2);
    assert!(plan2
        .items
        .iter()
        .all(|item| item.action == PlannedAction::SkipAlreadyInstalled));
    let report2 = orch2.execute_plan(&plan2);
    assert!(report2
        .outcomes
        .iter()
        .all(|o| o.status == InstallStatus::AlreadyInstalled));
    assert!(env
        .executed
        .lock()
        .unwrap()
        .iter()
        .all(|(_, _, elev)| !elev));

    let apps_dir = env.state.read().unwrap().data_home.join("applications");
    let desktop_count = std::fs::read_dir(&apps_dir)
        .unwrap()
        .filter_map(Result::ok)
        .count();
    assert_eq!(
        desktop_count, 1,
        "Expected single ai-hub-kimi.desktop without duplicates"
    );

    // Deleting ai-hub-kimi.desktop repairs launcher cleanly without needing re-download if blocked
    let desktop_file = apps_dir.join("ai-hub-kimi.desktop");
    std::fs::remove_file(&desktop_file).unwrap();
    env.download_error_for.write().unwrap().insert(
        "https://github.com/bigjoe420/kimi-desktop-linux/releases/download/v0.1.4/Kimi_0.1.4_amd64.AppImage".to_string(),
        "must not re-download verified AppImage".to_string(),
    );
    let orch3 = env.orchestrator();
    let det3 = orch3.run_pre_detection(&[ProviderId::Kimi]);
    let plan3 = orch3.build_plan(&[ProviderId::Kimi], &det3);
    assert_eq!(plan3.items[0].action, PlannedAction::Install);
    let report3 = orch3.execute_plan(&plan3);
    assert_eq!(report3.outcomes[0].status, InstallStatus::Success);
    assert!(desktop_file.is_file());
    let desktop_raw = std::fs::read_to_string(&desktop_file).unwrap();
    for line in desktop_raw.lines() {
        let trimmed = line.trim();
        assert!(
            trimmed.is_empty()
                || trimmed.starts_with('[')
                || trimmed.starts_with('#')
                || trimmed.contains('='),
            "Invalid desktop line in ai-hub-kimi.desktop: {trimmed:?}"
        );
    }
}

#[test]
fn test_claude_desktop_rejects_cli_and_fake_browser_and_checks_os_and_gpg() {
    let tmp = TempTestDir::new("claude-checks");
    let cli_path = tmp.path.join("claude");
    std::fs::write(
        &cli_path,
        b"#!/usr/bin/env node\nconsole.log('claude-code')\n",
    )
    .unwrap();

    assert!(is_disallowed_non_gui_target(
        "claude",
        Some(&cli_path),
        ProviderId::Claude
    ));
    assert!(is_disallowed_non_gui_target(
        "xdg-open https://claude.ai",
        None,
        ProviderId::Claude
    ));

    let bad_desktop = parse_desktop_str(
        Path::new("/tmp/fake-claude.desktop"),
        "[Desktop Entry]\nType=Application\nName=Claude\nExec=claude\nTerminal=true\n",
    )
    .unwrap();
    assert!(validate_desktop_entry(&bad_desktop, &[tmp.path.clone()], ProviderId::Claude).is_err());

    let fedora_os = LinuxOsInfo {
        id: "fedora".to_string(),
        id_like: vec![],
        version_id: "41".to_string(),
        debian_version: None,
        arch: "x86_64".to_string(),
        has_apt: false,
        has_dpkg: false,
    };
    assert!(verify_anthropic_linux_compatibility(&fedora_os).is_err());

    let (id, id_like, ver, deb) = parse_os_release(
        "ID=parrot\nID_LIKE=debian\nVERSION_ID=\"7.3\"\nDEBIAN_VERSION_FULL=13.5\n",
    );
    let parrot_os = LinuxOsInfo {
        id,
        id_like,
        version_id: ver,
        debian_version: deb,
        arch: "amd64".to_string(),
        has_apt: true,
        has_dpkg: true,
    };
    assert!(verify_anthropic_linux_compatibility(&parrot_os).is_ok());

    assert!(!gpg_colons_has_fingerprint(
        "fpr:::::::::DEADBEEFDEADBEEF:",
        ANTHROPIC_KEY_FINGERPRINT
    ));

    let env = Arc::new(MockLinuxEnv::new(&tmp.path));
    *env.fake_gpg_fingerprint.write().unwrap() = "BADFINGERPRINT0000".to_string();
    let catalog = InstallerCatalog::new();
    let backend = env.backend();
    let outcome = backend.install_provider(
        catalog.get(ProviderId::Claude).unwrap(),
        &ProviderConsent::new(),
    );
    assert_eq!(outcome.status, InstallStatus::Failed);
    assert!(outcome.message.contains("fingerprint mismatch"));

    *env.fake_gpg_fingerprint.write().unwrap() = ANTHROPIC_KEY_FINGERPRINT.to_string();
    let real_bin = tmp.path.join("claude-desktop");
    std::fs::write(&real_bin, make_elf64_binary_bytes()).unwrap();
    {
        let mut st = env.state.write().unwrap();
        st.resolved_binaries.insert(
            "/usr/lib/claude-desktop/claude-desktop".to_string(),
            real_bin.clone(),
        );
        st.executable_paths.insert(real_bin.clone());
        st.native_elf_paths.insert(real_bin);
    }
    let det = env
        .detector()
        .detect(catalog.get(ProviderId::Claude).unwrap());
    assert_eq!(det.state, DetectionState::DetectionUncertain);
}

#[test]
fn test_kimi_appimage_download_validation_architecture_and_error_handling() {
    let tmp = TempTestDir::new("kimi-validation");
    let env = Arc::new(MockLinuxEnv::new(&tmp.path));
    let catalog = InstallerCatalog::new();
    let kimi_spec = catalog.get(ProviderId::Kimi).unwrap();

    *env.fake_appimage_payload.write().unwrap() =
        b"<!DOCTYPE html><html><body>502 Bad Gateway</body></html>".repeat(4);
    let outcome_html = env
        .backend()
        .install_provider(kimi_spec, &ProviderConsent::new());
    assert_eq!(outcome_html.status, InstallStatus::Failed);
    assert!(outcome_html.message.contains("validation failed"));

    *env.fake_appimage_payload.write().unwrap() = make_elf64_appimage_bytes(0x00B7, true, 512);
    let outcome_arch = env
        .backend()
        .install_provider(kimi_spec, &ProviderConsent::new());
    assert_eq!(outcome_arch.status, InstallStatus::Failed);
    assert!(outcome_arch.message.contains("architecture mismatch"));

    *env.fake_appimage_payload.write().unwrap() = make_elf64_appimage_bytes(0x003E, false, 512);
    let outcome_magic = env
        .backend()
        .install_provider(kimi_spec, &ProviderConsent::new());
    assert_eq!(outcome_magic.status, InstallStatus::Failed);
    assert!(outcome_magic.message.contains("Type-2 AppImage magic"));

    let allowed = vec![
        "github.com".to_string(),
        "objects.githubusercontent.com".to_string(),
    ];
    assert!(evaluate_redirect_hop(
        "https://github.com/bigjoe420/kimi-desktop-linux/releases/download/v0.1.4/Kimi_0.1.4_amd64.AppImage",
        302,
        "http://github.com/downgrade.AppImage",
        &allowed
    )
    .is_err());
    assert!(evaluate_redirect_hop(
        "https://github.com/foo",
        302,
        "https://evil.example.com/Kimi.AppImage",
        &allowed
    )
    .is_err());

    env.state.write().unwrap().os_info.as_mut().unwrap().arch = "aarch64".to_string();
    *env.fake_appimage_payload.write().unwrap() = make_elf64_appimage_bytes(0x003E, true, 512);
    let outcome_host_arch = env
        .backend()
        .install_provider(kimi_spec, &ProviderConsent::new());
    assert_eq!(outcome_host_arch.status, InstallStatus::Failed);
    assert!(outcome_host_arch
        .message
        .contains("Incompatible architecture"));

    env.state.write().unwrap().os_info.as_mut().unwrap().arch = "x86_64".to_string();
    let outcome_ok = env
        .backend()
        .install_provider(kimi_spec, &ProviderConsent::new());
    assert_eq!(outcome_ok.status, InstallStatus::Success);
    let installed_appimage = PathBuf::from(outcome_ok.installed_location.unwrap());
    assert!(installed_appimage.is_file());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&installed_appimage)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o755);
    }
}

#[test]
fn test_post_install_verifier_and_snap_info_and_linux_launcher() {
    let tmp = TempTestDir::new("verifier");
    let env = Arc::new(MockLinuxEnv::new(&tmp.path));
    env.skip_post_install_mutation_for
        .write()
        .unwrap()
        .insert("perplexity-desktop".to_string());

    let orch = env.orchestrator();
    let det = orch.run_pre_detection(&[ProviderId::Perplexity]);
    let plan = orch.build_plan(&[ProviderId::Perplexity], &det);
    let report = orch.execute_plan(&plan);
    assert_eq!(report.outcomes[0].status, InstallStatus::Failed);

    let info_output = "\
name:      grok-desktop
publisher: Umar Javaid (omii56)
store-url: https://snapcraft.io/grok-desktop
channels:
  latest/stable:    --
  latest/edge:      1.0.0 2026-04-12 (2) 95.4MB -
";
    let parsed = parse_snap_info_channel("grok-desktop", "edge", info_output).unwrap();
    assert_eq!(parsed.publisher.as_deref(), Some("Umar Javaid (omii56)"));
    assert_eq!(parsed.channel_version.as_deref(), Some("1.0.0"));

    // Test LinuxAppLauncher finds ELF binary and skips spawning when already running
    let app_bin = tmp.path.join("app");
    std::fs::write(&app_bin, make_elf64_binary_bytes()).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&app_bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let launcher_running = LinuxAppLauncher::with_components(
        Box::new(MockProcessChecker {
            running: true,
            spawn_pid: 4242,
            spawn_err: None,
        }),
        vec![app_bin.clone()],
    );
    assert!(launcher_running
        .launch()
        .unwrap()
        .contains("already running"));

    let launcher_spawn = LinuxAppLauncher::with_components(
        Box::new(MockProcessChecker {
            running: false,
            spawn_pid: 4242,
            spawn_err: None,
        }),
        vec![app_bin],
    );
    assert!(launcher_spawn.launch().unwrap().contains("PID 4242"));

    let mut r = InstallationReport::new("Linux".to_string(), "x86_64".to_string());
    r.add_outcome(crate::installer::report::ProviderInstallOutcome {
        provider_id: ProviderId::Gemini,
        display_name: "Gemini".to_string(),
        status: InstallStatus::AlreadyInstalled,
        message: "Already installed".to_string(),
        installed_location: None,
    });
    assert!(r.is_all_successful());
}

#[test]
fn test_build_sudo_user_launch_args_preserves_display_and_runtime_dir() {
    use crate::installer::platform::linux::launcher::build_sudo_user_launch_args;

    let exe = std::path::Path::new("/tmp/ai-hub/target/debug/app");
    let args = build_sudo_user_launch_args(
        "dark_warrior",
        Some("1000"),
        exe,
        Some("wayland-0"),
        Some(":0"),
    );
    assert_eq!(
        args,
        vec![
            "-u",
            "dark_warrior",
            "env",
            "XDG_RUNTIME_DIR=/run/user/1000",
            "WAYLAND_DISPLAY=wayland-0",
            "WEBKIT_DISABLE_DMABUF_RENDERER=1",
            "DISPLAY=:0",
            "/tmp/ai-hub/target/debug/app",
        ]
    );

    let sanitized = build_sudo_user_launch_args("alice", Some("bad;uid"), exe, None, Some(""));
    assert_eq!(
        sanitized,
        vec!["-u", "alice", "env", "/tmp/ai-hub/target/debug/app"]
    );
}

fn make_elf64_exec_bytes(e_machine: u16, e_type: u16, total_len: usize) -> Vec<u8> {
    let mut buf = make_elf64_appimage_bytes(e_machine, false, total_len.max(64));
    let type_bytes = e_type.to_le_bytes();
    buf[16] = type_bytes[0];
    buf[17] = type_bytes[1];
    buf
}

#[derive(Debug, Default)]
struct MockDepChecker {
    calls: Mutex<usize>,
    fail_with: RwLock<Option<String>>,
}

impl super::appimage_bootstrap::RuntimeDependencyChecker for MockDepChecker {
    fn ensure_dependencies(&self, _gui_binary: &Path) -> Result<(), String> {
        *self.calls.lock().unwrap() += 1;
        if let Some(err) = self.fail_with.read().unwrap().clone() {
            return Err(err);
        }
        Ok(())
    }
}

type TerminalLaunchCb = Arc<Mutex<Option<Box<dyn Fn() -> i32 + Send + Sync>>>>;

struct SimpleMockTerminalLauncher {
    launches: Arc<Mutex<Vec<(PathBuf, Vec<String>)>>>,
    exit_code: Arc<RwLock<i32>>,
    on_launch: TerminalLaunchCb,
}

impl std::fmt::Debug for SimpleMockTerminalLauncher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SimpleMockTerminalLauncher").finish()
    }
}

impl super::appimage_bootstrap::TerminalLauncher for SimpleMockTerminalLauncher {
    fn launch_and_wait(
        &self,
        target_exe: &Path,
        target_args: &[String],
        _extra_env: &[(String, String)],
    ) -> Result<i32, String> {
        self.launches
            .lock()
            .unwrap()
            .push((target_exe.to_path_buf(), target_args.to_vec()));
        if let Some(cb) = self.on_launch.lock().unwrap().as_ref() {
            return Ok(cb());
        }
        Ok(*self.exit_code.read().unwrap())
    }
}

#[derive(Debug, Default)]
struct MockInstallerExec {
    calls: Mutex<Vec<(PathBuf, Vec<String>, PathBuf)>>,
    exit_code: RwLock<i32>,
    report_to_write: RwLock<Option<InstallationReport>>,
}

impl super::appimage_bootstrap::InstallerExecutor for MockInstallerExec {
    fn execute_installer(
        &self,
        installer_binary: &Path,
        args: &[String],
        report_json_path: &Path,
    ) -> Result<i32, String> {
        self.calls.lock().unwrap().push((
            installer_binary.to_path_buf(),
            args.to_vec(),
            report_json_path.to_path_buf(),
        ));
        if let Some(report) = self.report_to_write.read().unwrap().as_ref() {
            let json = serde_json::to_string_pretty(report).unwrap();
            std::fs::write(report_json_path, json).unwrap();
        }
        Ok(*self.exit_code.read().unwrap())
    }
}

#[derive(Debug)]
struct CountingProcessChecker {
    running: bool,
    spawned_paths: Arc<Mutex<Vec<PathBuf>>>,
}

impl LinuxProcessChecker for CountingProcessChecker {
    fn is_ai_hub_running(&self, _expected_path: Option<&Path>) -> bool {
        self.running
    }

    fn spawn_detached(&self, exe_path: &Path) -> Result<u32, String> {
        self.spawned_paths
            .lock()
            .unwrap()
            .push(exe_path.to_path_buf());
        Ok(7777)
    }
}

#[derive(Debug)]
struct RootUidRunner;

impl LinuxCommandRunner for RootUidRunner {
    fn run(&self, _program: &str, _args: &[&str], _timeout: Duration) -> CommandOutput {
        CommandOutput::failure(Some(1), "unused")
    }
    fn run_elevated(&self, _program: &str, _args: &[&str], _timeout: Duration) -> CommandOutput {
        CommandOutput::failure(Some(1), "unused")
    }
    fn effective_uid(&self) -> u32 {
        0
    }
    fn command_exists(&self, _program: &str) -> Option<PathBuf> {
        None
    }
}

#[test]
fn test_sha256_nist_vectors_and_file() {
    use super::appimage_state::{sha256_bytes, sha256_file};
    assert_eq!(
        sha256_bytes(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        sha256_bytes(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );

    let tmp = TempTestDir::new("sha256");
    let f = tmp.path.join("sample.bin");
    std::fs::write(&f, b"abc").unwrap();
    let (size, digest) = sha256_file(&f).unwrap();
    assert_eq!(size, 3);
    assert_eq!(
        digest,
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

#[test]
fn test_installation_state_verification_valid_corrupted_missing_and_tampered() {
    use super::appimage_state::{
        current_epoch_secs, install_desktop_integration, install_gui_binary_atomically,
        verify_installation, write_state_atomically, InstallationPhase, InstallationStateMetadata,
        InstallationVerifyStatus, LinuxAppImagePaths, INSTALLATION_STATE_SCHEMA_VERSION,
    };

    let tmp = TempTestDir::new("appimage-state");
    let paths = LinuxAppImagePaths::from_root(&tmp.path);
    let src_bin = tmp.path.join("src-ai-hub");
    let src_icon = tmp.path.join("src-icon.png");
    std::fs::write(&src_bin, make_elf64_exec_bytes(0x003E, 3, 256)).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&src_bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    std::fs::write(&src_icon, b"PNG_ICON_BYTES").unwrap();

    // Missing state -> NeedsInstall
    assert!(matches!(
        verify_installation(&paths, "x86_64", 128),
        InstallationVerifyStatus::NeedsInstall {
            has_existing_valid_binary: false,
            ..
        }
    ));

    // Install binary + desktop + completed state
    let (size, sha256) =
        install_gui_binary_atomically(&src_bin, &paths.bin_path, "x86_64", 128).unwrap();
    install_desktop_integration(&paths, Some(&src_icon), "0.1.0").unwrap();
    let valid_meta = InstallationStateMetadata {
        schema_version: INSTALLATION_STATE_SCHEMA_VERSION,
        status: InstallationPhase::Completed,
        app_version: "0.1.0".to_string(),
        arch: "x86_64".to_string(),
        executable_path: paths.bin_path.to_string_lossy().to_string(),
        executable_sha256: sha256.clone(),
        executable_size: size,
        desktop_entry_path: paths.desktop_path.to_string_lossy().to_string(),
        installed_providers: vec!["chatgpt".to_string(), "kimi".to_string()],
        completed_at_epoch_secs: current_epoch_secs().max(1),
        last_error: None,
    };
    write_state_atomically(&paths.state_file, &valid_meta).unwrap();

    assert!(matches!(
        verify_installation(&paths, "x86_64", 128),
        InstallationVerifyStatus::Valid(_)
    ));

    // Corrupted JSON -> NeedsInstall while preserving has_existing_valid_binary=true
    std::fs::write(&paths.state_file, b"{corrupted json").unwrap();
    assert!(matches!(
        verify_installation(&paths, "x86_64", 128),
        InstallationVerifyStatus::NeedsInstall {
            has_existing_valid_binary: true,
            ..
        }
    ));

    // Status InProgress / Failed -> NeedsInstall
    let mut bad_status = valid_meta.clone();
    bad_status.status = InstallationPhase::InProgress;
    write_state_atomically(&paths.state_file, &bad_status).unwrap();
    assert!(matches!(
        verify_installation(&paths, "x86_64", 128),
        InstallationVerifyStatus::NeedsInstall { .. }
    ));

    // Empty providers -> NeedsInstall
    let mut empty_prov = valid_meta.clone();
    empty_prov.installed_providers.clear();
    write_state_atomically(&paths.state_file, &empty_prov).unwrap();
    assert!(matches!(
        verify_installation(&paths, "x86_64", 128),
        InstallationVerifyStatus::NeedsInstall { .. }
    ));

    // Restore valid metadata, then tamper with installed binary
    write_state_atomically(&paths.state_file, &valid_meta).unwrap();
    std::fs::write(&paths.bin_path, make_elf64_exec_bytes(0x003E, 2, 256)).unwrap();
    assert!(matches!(
        verify_installation(&paths, "x86_64", 128),
        InstallationVerifyStatus::NeedsInstall { .. }
    ));

    // Re-install valid binary, then corrupt desktop entry (Terminal=true)
    install_gui_binary_atomically(&src_bin, &paths.bin_path, "x86_64", 128).unwrap();
    assert!(matches!(
        verify_installation(&paths, "x86_64", 128),
        InstallationVerifyStatus::Valid(_)
    ));
    let bad_desktop = std::fs::read_to_string(&paths.desktop_path)
        .unwrap()
        .replace("Terminal=false", "Terminal=true");
    std::fs::write(&paths.desktop_path, bad_desktop).unwrap();
    assert!(matches!(
        verify_installation(&paths, "x86_64", 128),
        InstallationVerifyStatus::NeedsInstall { .. }
    ));
}

#[test]
fn test_atomic_binary_install_preserves_existing_valid_binary_on_invalid_source() {
    use super::appimage_state::{install_gui_binary_atomically, sha256_file, LinuxAppImagePaths};

    let tmp = TempTestDir::new("atomic-bin");
    let paths = LinuxAppImagePaths::from_root(&tmp.path);
    let good_src = tmp.path.join("good-ai-hub");
    std::fs::write(&good_src, make_elf64_exec_bytes(0x003E, 3, 256)).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&good_src, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let (_, orig_sha) =
        install_gui_binary_atomically(&good_src, &paths.bin_path, "x86_64", 128).unwrap();

    let bad_src = tmp.path.join("bad-ai-hub");
    std::fs::write(&bad_src, b"<html>not an elf binary</html>").unwrap();
    assert!(install_gui_binary_atomically(&bad_src, &paths.bin_path, "x86_64", 128).is_err());

    let (_, after_sha) = sha256_file(&paths.bin_path).unwrap();
    assert_eq!(
        orig_sha, after_sha,
        "Failed staging must never corrupt existing valid binary"
    );
}

#[test]
fn test_install_lock_prevents_concurrent_first_run_and_releases_on_drop() {
    use super::appimage_state::{InstallLockError, InstallLockGuard, LinuxAppImagePaths};

    let tmp = TempTestDir::new("flock");
    let paths = LinuxAppImagePaths::from_root(&tmp.path);

    let g1 = InstallLockGuard::try_acquire(&paths.lock_file).expect("first lock succeeds");
    let g2 = InstallLockGuard::try_acquire(&paths.lock_file);
    assert!(
        matches!(g2, Err(InstallLockError::AlreadyLocked(_))),
        "concurrent second lock must fail cleanly"
    );
    drop(g1);

    let g3 = InstallLockGuard::try_acquire(&paths.lock_file);
    assert!(g3.is_ok(), "lock must be re-acquirable after drop");
}

#[test]
fn test_terminal_detection_and_command_specs() {
    use super::appimage_bootstrap::{
        build_terminal_command_spec, needs_terminal_window, StdioContext,
    };

    let gui_ctx = StdioContext {
        stdin_is_tty: false,
        stdout_is_tty: false,
        stdin_is_fifo: false,
        has_display: true,
    };
    assert!(needs_terminal_window(&gui_ctx, false, false));
    assert!(!needs_terminal_window(&gui_ctx, false, true));

    let tty_ctx = StdioContext {
        stdin_is_tty: true,
        stdout_is_tty: true,
        stdin_is_fifo: false,
        has_display: true,
    };
    assert!(!needs_terminal_window(&tty_ctx, false, false));
    assert!(needs_terminal_window(&tty_ctx, true, false));

    let piped_ctx = StdioContext {
        stdin_is_tty: false,
        stdout_is_tty: false,
        stdin_is_fifo: true,
        has_display: true,
    };
    assert!(!needs_terminal_window(&piped_ctx, false, false));

    let exe = Path::new("/tmp/appimage/ai-hub-appimage");
    let fwd = vec!["--internal-first-run".to_string(), "--all".to_string()];

    let konsole =
        build_terminal_command_spec(Path::new("/usr/bin/konsole"), "konsole", exe, &fwd).unwrap();
    assert_eq!(
        konsole.args,
        vec![
            "--separate",
            "-e",
            "/tmp/appimage/ai-hub-appimage",
            "--internal-first-run",
            "--all"
        ]
    );

    let gnome = build_terminal_command_spec(
        Path::new("/usr/bin/gnome-terminal"),
        "gnome-terminal",
        exe,
        &fwd,
    )
    .unwrap();
    assert_eq!(gnome.args[0], "--wait");
    assert_eq!(gnome.args[2], "--");

    let xfce = build_terminal_command_spec(
        Path::new("/usr/bin/xfce4-terminal"),
        "xfce4-terminal",
        exe,
        &fwd,
    )
    .unwrap();
    assert_eq!(xfce.args[0], "--disable-server");
    assert_eq!(xfce.args[2], "-x");
}

#[test]
fn test_bootstrap_first_launch_terminal_and_second_launch_direct_gui() {
    use super::appimage_bootstrap::{
        run_bootstrap, AppImageBootstrapDeps, AppImagePayload, BootstrapOutcome, StdioContext,
    };
    use super::appimage_state::{
        verify_installation, InstallationVerifyStatus, LinuxAppImagePaths,
    };
    use crate::installer::report::ProviderInstallOutcome;

    let tmp = TempTestDir::new("bootstrap-e2e");
    let paths = LinuxAppImagePaths::from_root(&tmp.path);

    let appdir = tmp.path.join("appdir");
    std::fs::create_dir_all(appdir.join("usr/bin")).unwrap();
    let gui_src = appdir.join("usr/bin/ai-hub");
    let inst_src = appdir.join("usr/bin/ai-hub-installer");
    let icon_src = appdir.join("ai-hub.png");
    std::fs::write(&gui_src, make_elf64_exec_bytes(0x003E, 3, 256)).unwrap();
    std::fs::write(&inst_src, make_elf64_exec_bytes(0x003E, 3, 128)).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&gui_src, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::set_permissions(&inst_src, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    std::fs::write(&icon_src, b"PNGDATA").unwrap();

    let payload = AppImagePayload {
        appdir: appdir.clone(),
        gui_binary: gui_src.clone(),
        installer_binary: inst_src.clone(),
        icon_path: Some(icon_src.clone()),
    };

    let env = Arc::new(MockLinuxEnv::new(&tmp.path));
    let dep_checker = Arc::new(MockDepChecker::default());
    let mut report = InstallationReport::new("Linux".to_string(), "x86_64".to_string());
    report.add_outcome(ProviderInstallOutcome {
        provider_id: ProviderId::ChatGPT,
        display_name: "ChatGPT".to_string(),
        status: InstallStatus::Success,
        message: "Installed".to_string(),
        installed_location: Some("/snap/bin/chatgpt-desktop-linux".to_string()),
    });
    report.add_outcome(ProviderInstallOutcome {
        provider_id: ProviderId::Kimi,
        display_name: "Kimi".to_string(),
        status: InstallStatus::AlreadyInstalled,
        message: "Already installed".to_string(),
        installed_location: Some(
            "/home/user/.local/share/ai-hub/apps/kimi/Kimi.AppImage".to_string(),
        ),
    });

    let installer_exec = Arc::new(MockInstallerExec {
        calls: Mutex::new(Vec::new()),
        exit_code: RwLock::new(0),
        report_to_write: RwLock::new(Some(report)),
    });
    let spawned_gui = Arc::new(Mutex::new(Vec::new()));

    // Simulate outer file-manager launch spawning terminal -> inner terminal runs first-run setup
    let paths_inner = paths.clone();
    let payload_inner = payload.clone();
    let env_inner = env.clone();
    let dep_inner = dep_checker.clone();
    let inst_inner = installer_exec.clone();
    let spawned_inner = spawned_gui.clone();

    let term_launches = Arc::new(Mutex::new(Vec::new()));
    let term_launcher = Arc::new(SimpleMockTerminalLauncher {
        launches: term_launches.clone(),
        exit_code: Arc::new(RwLock::new(0)),
        on_launch: Arc::new(Mutex::new(Some(Box::new(move || {
            let inner_deps = AppImageBootstrapDeps {
                paths: paths_inner.clone(),
                payload: payload_inner.clone(),
                arch: "x86_64".to_string(),
                app_version: "0.1.0".to_string(),
                min_gui_bytes: 128,
                runner: env_inner.clone(),
                dep_checker: dep_inner.clone(),
                terminal_launcher: Arc::new(SimpleMockTerminalLauncher {
                    launches: Arc::new(Mutex::new(Vec::new())),
                    exit_code: Arc::new(RwLock::new(0)),
                    on_launch: Arc::new(Mutex::new(None)),
                }),
                installer_executor: inst_inner.clone(),
                process_checker: Box::new(CountingProcessChecker {
                    running: false,
                    spawned_paths: spawned_inner.clone(),
                }),
                stdio: StdioContext {
                    stdin_is_tty: true,
                    stdout_is_tty: true,
                    stdin_is_fifo: false,
                    has_display: true,
                },
                force_terminal: false,
                inside_spawned_terminal: true,
                parent_lock_pid: Some(std::process::id()),
                parent_lock_token: None,
                dry_run_status_file: None,
                current_exe: appdir.join("usr/bin/ai-hub-appimage"),
                terminal_hold_secs_on_error: 0,
            };
            match run_bootstrap(inner_deps, &[]) {
                Ok(BootstrapOutcome::InstalledAndLaunched(_)) => 0,
                _ => 1,
            }
        })))),
    });

    // FIRST LAUNCH (non-TTY graphical file manager)
    let first_deps = AppImageBootstrapDeps {
        paths: paths.clone(),
        payload: payload.clone(),
        arch: "x86_64".to_string(),
        app_version: "0.1.0".to_string(),
        min_gui_bytes: 128,
        runner: env.clone(),
        dep_checker: dep_checker.clone(),
        terminal_launcher: term_launcher.clone(),
        installer_executor: installer_exec.clone(),
        process_checker: Box::new(CountingProcessChecker {
            running: false,
            spawned_paths: spawned_gui.clone(),
        }),
        stdio: StdioContext {
            stdin_is_tty: false,
            stdout_is_tty: false,
            stdin_is_fifo: false,
            has_display: true,
        },
        force_terminal: false,
        inside_spawned_terminal: false,
        parent_lock_pid: None,
        parent_lock_token: None,
        dry_run_status_file: None,
        current_exe: payload.appdir.join("usr/bin/ai-hub-appimage"),
        terminal_hold_secs_on_error: 0,
    };

    let res1 = run_bootstrap(first_deps, &[]).expect("first launch must succeed");
    assert!(matches!(res1, BootstrapOutcome::InstalledAndLaunched(_)));
    assert_eq!(
        term_launches.lock().unwrap().len(),
        1,
        "must open terminal on first launch"
    );
    assert_eq!(
        installer_exec.calls.lock().unwrap().len(),
        1,
        "must invoke existing installer"
    );
    assert_eq!(*dep_checker.calls.lock().unwrap(), 1);
    assert_eq!(
        spawned_gui.lock().unwrap().len(),
        1,
        "must launch GUI after install"
    );
    assert_eq!(spawned_gui.lock().unwrap()[0], paths.bin_path);
    assert!(matches!(
        verify_installation(&paths, "x86_64", 128),
        InstallationVerifyStatus::Valid(_)
    ));

    // SECOND LAUNCH (non-TTY graphical file manager)
    term_launches.lock().unwrap().clear();
    installer_exec.calls.lock().unwrap().clear();
    *dep_checker.calls.lock().unwrap() = 0;
    spawned_gui.lock().unwrap().clear();
    env.executed.lock().unwrap().clear();

    let second_deps = AppImageBootstrapDeps {
        paths: paths.clone(),
        payload,
        arch: "x86_64".to_string(),
        app_version: "0.1.0".to_string(),
        min_gui_bytes: 128,
        runner: env.clone(),
        dep_checker: dep_checker.clone(),
        terminal_launcher: term_launcher,
        installer_executor: installer_exec.clone(),
        process_checker: Box::new(CountingProcessChecker {
            running: false,
            spawned_paths: spawned_gui.clone(),
        }),
        stdio: StdioContext {
            stdin_is_tty: false,
            stdout_is_tty: false,
            stdin_is_fifo: false,
            has_display: true,
        },
        force_terminal: false,
        inside_spawned_terminal: false,
        parent_lock_pid: None,
        parent_lock_token: None,
        dry_run_status_file: None,
        current_exe: paths.bin_path.clone(),
        terminal_hold_secs_on_error: 0,
    };

    let res2 = run_bootstrap(second_deps, &[]).expect("second launch must succeed");
    assert!(matches!(res2, BootstrapOutcome::LaunchedExisting(_)));
    assert_eq!(
        term_launches.lock().unwrap().len(),
        0,
        "second launch must NOT open terminal"
    );
    assert_eq!(
        installer_exec.calls.lock().unwrap().len(),
        0,
        "second launch must NOT execute installer"
    );
    assert_eq!(
        *dep_checker.calls.lock().unwrap(),
        0,
        "second launch must NOT re-check deps"
    );
    assert!(
        env.executed.lock().unwrap().is_empty(),
        "second launch must NOT invoke sudo/system commands"
    );
    assert_eq!(
        spawned_gui.lock().unwrap().len(),
        1,
        "second launch must directly launch GUI"
    );
    assert_eq!(spawned_gui.lock().unwrap()[0], paths.bin_path);
}

#[test]
fn test_bootstrap_failure_paths_root_rejection_and_retry_recovery() {
    use super::appimage_bootstrap::{
        run_bootstrap, AppImageBootstrapDeps, AppImagePayload, BootstrapOutcome, StdioContext,
    };
    use super::appimage_state::{
        verify_installation, InstallLockGuard, InstallationVerifyStatus, LinuxAppImagePaths,
    };
    use crate::installer::report::ProviderInstallOutcome;

    let tmp = TempTestDir::new("bootstrap-failures");
    let paths = LinuxAppImagePaths::from_root(&tmp.path);
    let appdir = tmp.path.join("appdir");
    std::fs::create_dir_all(appdir.join("usr/bin")).unwrap();
    let gui_src = appdir.join("usr/bin/ai-hub");
    let inst_src = appdir.join("usr/bin/ai-hub-installer");
    std::fs::write(&gui_src, make_elf64_exec_bytes(0x003E, 3, 256)).unwrap();
    std::fs::write(&inst_src, make_elf64_exec_bytes(0x003E, 3, 128)).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&gui_src, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::set_permissions(&inst_src, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    let payload = AppImagePayload {
        appdir: appdir.clone(),
        gui_binary: gui_src,
        installer_binary: inst_src,
        icon_path: None,
    };
    let env = Arc::new(MockLinuxEnv::new(&tmp.path));
    let spawned_gui = Arc::new(Mutex::new(Vec::new()));

    let make_deps = |runner: Arc<dyn LinuxCommandRunner>,
                     dep_checker: Arc<MockDepChecker>,
                     inst_exec: Arc<MockInstallerExec>| AppImageBootstrapDeps {
        paths: paths.clone(),
        payload: payload.clone(),
        arch: "x86_64".to_string(),
        app_version: "0.1.0".to_string(),
        min_gui_bytes: 128,
        runner,
        dep_checker,
        terminal_launcher: Arc::new(SimpleMockTerminalLauncher {
            launches: Arc::new(Mutex::new(Vec::new())),
            exit_code: Arc::new(RwLock::new(0)),
            on_launch: Arc::new(Mutex::new(None)),
        }),
        installer_executor: inst_exec,
        process_checker: Box::new(CountingProcessChecker {
            running: false,
            spawned_paths: spawned_gui.clone(),
        }),
        stdio: StdioContext {
            stdin_is_tty: true,
            stdout_is_tty: true,
            stdin_is_fifo: false,
            has_display: true,
        },
        force_terminal: false,
        inside_spawned_terminal: false,
        parent_lock_pid: None,
        parent_lock_token: None,
        dry_run_status_file: None,
        current_exe: appdir.join("usr/bin/ai-hub-appimage"),
        terminal_hold_secs_on_error: 0,
    };

    // 1. Refuses running as root (UID 0)
    let root_res = run_bootstrap(
        make_deps(
            Arc::new(RootUidRunner),
            Arc::new(MockDepChecker::default()),
            Arc::new(MockInstallerExec::default()),
        ),
        &[],
    );
    assert!(root_res.unwrap_err().contains("root"));
    assert!(spawned_gui.lock().unwrap().is_empty());

    // 2. Dependency failure prevents installer & never marks complete
    let dep_fail = Arc::new(MockDepChecker {
        calls: Mutex::new(0),
        fail_with: RwLock::new(Some("apt-get failed for libwebkit2gtk-4.1-0".to_string())),
    });
    let res_dep = run_bootstrap(
        make_deps(
            env.clone(),
            dep_fail,
            Arc::new(MockInstallerExec::default()),
        ),
        &[],
    );
    assert!(res_dep.unwrap_err().contains("libwebkit2gtk"));
    assert!(matches!(
        verify_installation(&paths, "x86_64", 128),
        InstallationVerifyStatus::NeedsInstall { .. }
    ));

    // 3. Cancelled authentication (exit code 126) does NOT mark complete
    let auth_cancel = Arc::new(MockInstallerExec {
        calls: Mutex::new(Vec::new()),
        exit_code: RwLock::new(126),
        report_to_write: RwLock::new(None),
    });
    let res_auth = run_bootstrap(
        make_deps(
            env.clone(),
            Arc::new(MockDepChecker::default()),
            auth_cancel,
        ),
        &[],
    );
    assert!(res_auth.unwrap_err().contains("authentication"));
    assert!(matches!(
        verify_installation(&paths, "x86_64", 128),
        InstallationVerifyStatus::NeedsInstall { .. }
    ));
    assert!(spawned_gui.lock().unwrap().is_empty());

    // 4. Provider failure in report does NOT mark complete
    let mut bad_report = InstallationReport::new("Linux".to_string(), "x86_64".to_string());
    bad_report.add_outcome(ProviderInstallOutcome {
        provider_id: ProviderId::Claude,
        display_name: "Claude".to_string(),
        status: InstallStatus::Failed,
        message: "APT repo unreachable".to_string(),
        installed_location: None,
    });
    let prov_fail = Arc::new(MockInstallerExec {
        calls: Mutex::new(Vec::new()),
        exit_code: RwLock::new(0),
        report_to_write: RwLock::new(Some(bad_report)),
    });
    let res_prov = run_bootstrap(
        make_deps(env.clone(), Arc::new(MockDepChecker::default()), prov_fail),
        &[],
    );
    assert!(res_prov.unwrap_err().contains("failed verification"));
    assert!(matches!(
        verify_installation(&paths, "x86_64", 128),
        InstallationVerifyStatus::NeedsInstall { .. }
    ));

    // 5. Concurrent launch while lock is held fails cleanly
    let lock = InstallLockGuard::try_acquire(&paths.lock_file).unwrap();
    let res_concurrent = run_bootstrap(
        make_deps(
            env.clone(),
            Arc::new(MockDepChecker::default()),
            Arc::new(MockInstallerExec::default()),
        ),
        &[],
    );
    assert!(res_concurrent.unwrap_err().contains("already in progress"));
    drop(lock);

    // 6. Retry succeeds cleanly after previous failures
    let mut ok_report = InstallationReport::new("Linux".to_string(), "x86_64".to_string());
    ok_report.add_outcome(ProviderInstallOutcome {
        provider_id: ProviderId::Kimi,
        display_name: "Kimi".to_string(),
        status: InstallStatus::Success,
        message: "Installed".to_string(),
        installed_location: Some(
            "/home/user/.local/share/ai-hub/apps/kimi/Kimi.AppImage".to_string(),
        ),
    });
    let ok_exec = Arc::new(MockInstallerExec {
        calls: Mutex::new(Vec::new()),
        exit_code: RwLock::new(0),
        report_to_write: RwLock::new(Some(ok_report)),
    });
    let res_retry = run_bootstrap(
        make_deps(env, Arc::new(MockDepChecker::default()), ok_exec),
        &[],
    )
    .expect("retry after prior failures must succeed");
    assert!(matches!(
        res_retry,
        BootstrapOutcome::InstalledAndLaunched(_)
    ));
    assert!(matches!(
        verify_installation(&paths, "x86_64", 128),
        InstallationVerifyStatus::Valid(_)
    ));
    assert_eq!(spawned_gui.lock().unwrap().len(), 1);
}

#[test]
fn test_ldd_parsing_and_apt_dependency_mapping() {
    use super::appimage_bootstrap::{
        map_missing_dependencies_to_apt_packages, parse_ldd_missing_libraries,
    };

    let ldd_out = "\
\tlinux-vdso.so.1 (0x00007fff12340000)\n\
\tlibgtk-3.so.0 => not found\n\
\tlibwebkit2gtk-4.1.so.0 => not found\n\
\tlibc.so.6 => /lib/x86_64-linux-gnu/libc.so.6 (0x00007f00)\n\
";
    let missing = parse_ldd_missing_libraries(ldd_out);
    assert_eq!(
        missing,
        vec![
            "libgtk-3.so.0".to_string(),
            "libwebkit2gtk-4.1.so.0".to_string()
        ]
    );

    let pkgs_t64 =
        map_missing_dependencies_to_apt_packages(&missing, &["curl".to_string()], true).unwrap();
    assert_eq!(
        pkgs_t64,
        vec!["libgtk-3-0t64", "libwebkit2gtk-4.1-0", "curl"]
    );

    let pkgs_legacy =
        map_missing_dependencies_to_apt_packages(&missing, &["gpg".to_string()], false).unwrap();
    assert_eq!(
        pkgs_legacy,
        vec!["libgtk-3-0", "libwebkit2gtk-4.1-0", "gnupg"]
    );

    let appimage_cands = LinuxAppLauncher::candidates_for_env(
        Some(Path::new("/tmp/.mount_AI/usr/bin/ai-hub-installer")),
        Some("/home/tester"),
        true,
    );
    assert_eq!(
        appimage_cands[0],
        PathBuf::from("/home/tester/.local/bin/ai-hub")
    );
    let dev_cands = LinuxAppLauncher::candidates_for_env(
        Some(Path::new("/repo/target/debug/ai-hub-installer")),
        Some("/home/tester"),
        false,
    );
    assert_eq!(dev_cands[0], PathBuf::from("/repo/target/debug/app"));
}

#[cfg(unix)]
#[test]
fn test_spawn_detached_closes_inherited_extra_fds() {
    use super::launcher::{LinuxProcessChecker, OsLinuxProcessChecker};
    use std::os::unix::fs::PermissionsExt;

    let tmp = TempTestDir::new("spawn-detached-fds");
    let script = tmp.path.join("probe.sh");
    let fd_dump = tmp.path.join("fds.txt");
    std::fs::write(
        &script,
        format!("#!/bin/sh\nls -1 /proc/$$/fd > \"{}\"\n", fd_dump.display()),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

    // Open an explicit non-CLOEXEC pipe simulating AppImage FUSE keepalive / terminal FDs (>= 3).
    let mut pipe_fds = [-1 as libc::c_int; 2];
    assert_eq!(unsafe { libc::pipe(pipe_fds.as_mut_ptr()) }, 0);
    let leaked_read_fd = pipe_fds[0];
    let leaked_write_fd = pipe_fds[1];
    assert!(leaked_read_fd >= 3 && leaked_write_fd >= 3);
    unsafe {
        libc::fcntl(leaked_read_fd, libc::F_SETFD, 0);
        libc::fcntl(leaked_write_fd, libc::F_SETFD, 0);
    }

    let checker = OsLinuxProcessChecker::new();
    let spawn_res = checker.spawn_detached(&script);

    unsafe {
        libc::close(leaked_read_fd);
        libc::close(leaked_write_fd);
    }

    spawn_res.expect("probe script should spawn and exit cleanly");

    let recorded = std::fs::read_to_string(&fd_dump).expect("probe script should write fd dump");
    let child_fds: Vec<libc::c_int> = recorded
        .lines()
        .filter_map(|line| line.trim().parse::<libc::c_int>().ok())
        .collect();
    assert!(
        !child_fds.contains(&leaked_read_fd) && !child_fds.contains(&leaked_write_fd),
        "Detached child must not inherit leaked FDs ({leaked_read_fd}, {leaked_write_fd}), saw: {child_fds:?}"
    );
}

#[test]
fn test_terminal_wrapper_specs_xdg_dirs_and_space_kimi_desktop_entry() {
    use super::appimage::KimiAppImageInstaller;
    use super::appimage_bootstrap::build_terminal_command_spec;
    use super::desktop_entry::xdg_application_dirs_from;

    let exe = Path::new("/tmp/app dir/ai-hub-appimage");
    let fwd = vec!["--internal-first-run".to_string()];

    let gnome_wrap = build_terminal_command_spec(
        Path::new("/usr/bin/gnome-terminal.wrapper"),
        "gnome-terminal.wrapper",
        exe,
        &fwd,
    )
    .unwrap();
    assert_eq!(gnome_wrap.args[0], "-e");

    let xfce_wrap = build_terminal_command_spec(
        Path::new("/usr/bin/xfce4-terminal.wrapper"),
        "xfce4-terminal.wrapper",
        exe,
        &fwd,
    )
    .unwrap();
    assert_eq!(xfce_wrap.args[0], "-e");

    let terminator =
        build_terminal_command_spec(Path::new("/usr/bin/terminator"), "terminator", exe, &fwd)
            .unwrap();
    assert_eq!(terminator.args[0], "-x");

    // Empty or relative XDG_DATA_HOME must fall back to HOME/.local/share/applications
    let dirs_empty = xdg_application_dirs_from(Some(""), Some("/home/tester"), None);
    assert_eq!(
        dirs_empty[0],
        PathBuf::from("/home/tester/.local/share/applications")
    );
    let dirs_rel = xdg_application_dirs_from(Some("relative/path"), Some("/home/tester"), None);
    assert_eq!(
        dirs_rel[0],
        PathBuf::from("/home/tester/.local/share/applications")
    );

    // Kimi desktop entry with space in path must quote Exec and escape TryExec cleanly
    let tmp = TempTestDir::new("kimi space dir");
    let kimi_bin = tmp.path.join("Kimi_0.1.4_amd64.AppImage");
    std::fs::write(&kimi_bin, make_elf64_appimage_bytes(0x003E, true, 128)).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&kimi_bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let content = KimiAppImageInstaller::build_desktop_entry_content(&kimi_bin, "kimi", "0.1.4");
    let parsed = parse_desktop_str(&tmp.path.join("ai-hub-kimi.desktop"), &content).unwrap();
    let resolved = validate_desktop_entry(&parsed, &[], ProviderId::Kimi).unwrap();
    assert_eq!(resolved, kimi_bin);
}

#[test]
fn test_lock_token_spoofing_inprogress_failure_propagation_and_dry_run_terminal() {
    use super::appimage_bootstrap::{
        run_bootstrap, AppImageBootstrapDeps, AppImagePayload, BootstrapOutcome, StdioContext,
    };
    use super::appimage_state::{
        lock_file_matches, verify_installation, InstallLockGuard, InstallationPhase,
        InstallationStateMetadata, InstallationVerifyStatus, LinuxAppImagePaths,
    };
    use crate::installer::report::ProviderInstallOutcome;

    let tmp = TempTestDir::new("bootstrap-hardening");
    let paths = LinuxAppImagePaths::from_root(&tmp.path);
    let appdir = tmp.path.join("appdir");
    std::fs::create_dir_all(appdir.join("usr/bin")).unwrap();
    let gui_src = appdir.join("usr/bin/ai-hub");
    let inst_src = appdir.join("usr/bin/ai-hub-installer");
    std::fs::write(&gui_src, make_elf64_exec_bytes(0x003E, 3, 256)).unwrap();
    std::fs::write(&inst_src, make_elf64_exec_bytes(0x003E, 3, 128)).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&gui_src, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::set_permissions(&inst_src, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let payload = AppImagePayload {
        appdir: appdir.clone(),
        gui_binary: gui_src,
        installer_binary: inst_src,
        icon_path: None,
    };

    // 1. Lock token mismatch prevents spoofing parent_holds_lock
    let real_guard = InstallLockGuard::try_acquire_with_token(&paths.lock_file, Some("secret-tok"))
        .expect("acquire lock with token");
    assert!(lock_file_matches(
        &paths.lock_file,
        std::process::id(),
        Some("secret-tok")
    ));
    assert!(!lock_file_matches(
        &paths.lock_file,
        std::process::id(),
        Some("wrong-tok")
    ));
    assert!(!lock_file_matches(
        &paths.lock_file,
        std::process::id(),
        Some("")
    ));

    let env = Arc::new(MockLinuxEnv::new(&tmp.path));
    let spawned_gui = Arc::new(Mutex::new(Vec::new()));
    let spoof_deps = AppImageBootstrapDeps {
        paths: paths.clone(),
        payload: payload.clone(),
        arch: "x86_64".to_string(),
        app_version: "0.1.0".to_string(),
        min_gui_bytes: 128,
        runner: env.clone(),
        dep_checker: Arc::new(MockDepChecker::default()),
        terminal_launcher: Arc::new(SimpleMockTerminalLauncher {
            launches: Arc::new(Mutex::new(Vec::new())),
            exit_code: Arc::new(RwLock::new(0)),
            on_launch: Arc::new(Mutex::new(None)),
        }),
        installer_executor: Arc::new(MockInstallerExec::default()),
        process_checker: Box::new(CountingProcessChecker {
            running: false,
            spawned_paths: spawned_gui.clone(),
        }),
        stdio: StdioContext {
            stdin_is_tty: true,
            stdout_is_tty: true,
            stdin_is_fifo: false,
            has_display: true,
        },
        force_terminal: false,
        inside_spawned_terminal: true,
        parent_lock_pid: Some(std::process::id()),
        parent_lock_token: Some("wrong-tok".to_string()),
        dry_run_status_file: None,
        current_exe: appdir.join("usr/bin/ai-hub-appimage"),
        terminal_hold_secs_on_error: 0,
    };
    let spoof_err = run_bootstrap(spoof_deps, &["--internal-first-run".to_string()]).unwrap_err();
    assert!(
        spoof_err.contains("already in progress"),
        "Spoofed lock token must be blocked by flock: {spoof_err}"
    );
    drop(real_guard);
    assert!(InstallLockGuard::try_acquire(&paths.lock_file).is_ok());

    // 2. Non-zero exit code with JSON report surfaces specific provider failure and records Failed state
    let mut partial_report = InstallationReport::new("Linux".to_string(), "x86_64".to_string());
    partial_report.add_outcome(ProviderInstallOutcome {
        provider_id: ProviderId::ChatGPT,
        display_name: "ChatGPT".to_string(),
        status: InstallStatus::Failed,
        message: "snapd daemon is unavailable".to_string(),
        installed_location: None,
    });
    let failing_exec = Arc::new(MockInstallerExec {
        calls: Mutex::new(Vec::new()),
        exit_code: RwLock::new(1),
        report_to_write: RwLock::new(Some(partial_report)),
    });
    let fail_deps = AppImageBootstrapDeps {
        paths: paths.clone(),
        payload: payload.clone(),
        arch: "x86_64".to_string(),
        app_version: "0.1.0".to_string(),
        min_gui_bytes: 128,
        runner: env.clone(),
        dep_checker: Arc::new(MockDepChecker::default()),
        terminal_launcher: Arc::new(SimpleMockTerminalLauncher {
            launches: Arc::new(Mutex::new(Vec::new())),
            exit_code: Arc::new(RwLock::new(0)),
            on_launch: Arc::new(Mutex::new(None)),
        }),
        installer_executor: failing_exec,
        process_checker: Box::new(CountingProcessChecker {
            running: false,
            spawned_paths: spawned_gui.clone(),
        }),
        stdio: StdioContext {
            stdin_is_tty: true,
            stdout_is_tty: true,
            stdin_is_fifo: false,
            has_display: true,
        },
        force_terminal: false,
        inside_spawned_terminal: false,
        parent_lock_pid: None,
        parent_lock_token: None,
        dry_run_status_file: None,
        current_exe: appdir.join("usr/bin/ai-hub-appimage"),
        terminal_hold_secs_on_error: 0,
    };
    let fail_err = run_bootstrap(fail_deps, &[]).unwrap_err();
    assert!(
        fail_err.contains("snapd daemon is unavailable"),
        "Expected provider failure detail in error: {fail_err}"
    );
    let recorded: InstallationStateMetadata =
        serde_json::from_str(&std::fs::read_to_string(&paths.state_file).unwrap()).unwrap();
    assert_eq!(recorded.status, InstallationPhase::Failed);
    assert!(matches!(
        verify_installation(&paths, "x86_64", 128),
        InstallationVerifyStatus::NeedsInstall { .. }
    ));

    // 3. Dry-run inside non-TTY spawned terminal returns DryRunCompleted cleanly without marking installed
    let paths_dry = paths.clone();
    let payload_dry = payload.clone();
    let env_dry = env.clone();
    let spawned_dry = spawned_gui.clone();
    let dry_exec = Arc::new(MockInstallerExec {
        calls: Mutex::new(Vec::new()),
        exit_code: RwLock::new(0),
        report_to_write: RwLock::new(None),
    });
    let dry_exec_inner = dry_exec.clone();
    let dry_term = Arc::new(SimpleMockTerminalLauncher {
        launches: Arc::new(Mutex::new(Vec::new())),
        exit_code: Arc::new(RwLock::new(0)),
        on_launch: Arc::new(Mutex::new(Some(Box::new(move || {
            let inner = AppImageBootstrapDeps {
                paths: paths_dry.clone(),
                payload: payload_dry.clone(),
                arch: "x86_64".to_string(),
                app_version: "0.1.0".to_string(),
                min_gui_bytes: 128,
                runner: env_dry.clone(),
                dep_checker: Arc::new(MockDepChecker::default()),
                terminal_launcher: Arc::new(SimpleMockTerminalLauncher {
                    launches: Arc::new(Mutex::new(Vec::new())),
                    exit_code: Arc::new(RwLock::new(0)),
                    on_launch: Arc::new(Mutex::new(None)),
                }),
                installer_executor: dry_exec_inner.clone(),
                process_checker: Box::new(CountingProcessChecker {
                    running: false,
                    spawned_paths: spawned_dry.clone(),
                }),
                stdio: StdioContext {
                    stdin_is_tty: true,
                    stdout_is_tty: true,
                    stdin_is_fifo: false,
                    has_display: true,
                },
                force_terminal: false,
                inside_spawned_terminal: true,
                parent_lock_pid: Some(std::process::id()),
                parent_lock_token: None,
                dry_run_status_file: Some(
                    paths_dry
                        .state_dir
                        .join(format!(".dry-run-status.{}.txt", std::process::id())),
                ),
                current_exe: appdir.join("usr/bin/ai-hub-appimage"),
                terminal_hold_secs_on_error: 0,
            };
            match run_bootstrap(
                inner,
                &["--internal-first-run".to_string(), "--dry-run".to_string()],
            ) {
                Ok(BootstrapOutcome::DryRunCompleted) => 0,
                _ => 1,
            }
        })))),
    });
    let dry_outer = AppImageBootstrapDeps {
        paths: paths.clone(),
        payload,
        arch: "x86_64".to_string(),
        app_version: "0.1.0".to_string(),
        min_gui_bytes: 128,
        runner: env,
        dep_checker: Arc::new(MockDepChecker::default()),
        terminal_launcher: dry_term,
        installer_executor: dry_exec,
        process_checker: Box::new(CountingProcessChecker {
            running: false,
            spawned_paths: spawned_gui.clone(),
        }),
        stdio: StdioContext {
            stdin_is_tty: false,
            stdout_is_tty: false,
            stdin_is_fifo: false,
            has_display: true,
        },
        force_terminal: false,
        inside_spawned_terminal: false,
        parent_lock_pid: None,
        parent_lock_token: None,
        dry_run_status_file: None,
        current_exe: PathBuf::from("/tmp/ai-hub-appimage"),
        terminal_hold_secs_on_error: 0,
    };
    let dry_res = run_bootstrap(dry_outer, &["--dry-run".to_string()])
        .expect("dry-run in terminal must complete cleanly");
    assert_eq!(dry_res, BootstrapOutcome::DryRunCompleted);
    assert!(spawned_gui.lock().unwrap().is_empty());
    assert!(matches!(
        verify_installation(&paths, "x86_64", 128),
        InstallationVerifyStatus::NeedsInstall { .. }
    ));

    // 4. InProgress metadata is recorded while installer runs and recovers cleanly on retry
    #[derive(Debug)]
    struct InProgressCheckingExec {
        state_file: PathBuf,
    }
    impl super::appimage_bootstrap::InstallerExecutor for InProgressCheckingExec {
        fn execute_installer(
            &self,
            _installer_binary: &Path,
            _args: &[String],
            report_json_path: &Path,
        ) -> Result<i32, String> {
            let meta: InstallationStateMetadata =
                serde_json::from_str(&std::fs::read_to_string(&self.state_file).unwrap()).unwrap();
            assert_eq!(meta.status, InstallationPhase::InProgress);
            let mut report = InstallationReport::new("Linux".to_string(), "x86_64".to_string());
            report.add_outcome(ProviderInstallOutcome {
                provider_id: ProviderId::Kimi,
                display_name: "Kimi".to_string(),
                status: InstallStatus::Success,
                message: "Installed".to_string(),
                installed_location: Some("/tmp/Kimi.AppImage".to_string()),
            });
            std::fs::write(
                report_json_path,
                serde_json::to_string_pretty(&report).unwrap(),
            )
            .unwrap();
            Ok(0)
        }
    }

    let inprog_deps = AppImageBootstrapDeps {
        paths: paths.clone(),
        payload: AppImagePayload {
            appdir: tmp.path.join("appdir"),
            gui_binary: tmp.path.join("appdir/usr/bin/ai-hub"),
            installer_binary: tmp.path.join("appdir/usr/bin/ai-hub-installer"),
            icon_path: None,
        },
        arch: "x86_64".to_string(),
        app_version: "0.1.0".to_string(),
        min_gui_bytes: 128,
        runner: Arc::new(MockLinuxEnv::new(&tmp.path)),
        dep_checker: Arc::new(MockDepChecker::default()),
        terminal_launcher: Arc::new(SimpleMockTerminalLauncher {
            launches: Arc::new(Mutex::new(Vec::new())),
            exit_code: Arc::new(RwLock::new(0)),
            on_launch: Arc::new(Mutex::new(None)),
        }),
        installer_executor: Arc::new(InProgressCheckingExec {
            state_file: paths.state_file.clone(),
        }),
        process_checker: Box::new(CountingProcessChecker {
            running: false,
            spawned_paths: spawned_gui.clone(),
        }),
        stdio: StdioContext {
            stdin_is_tty: true,
            stdout_is_tty: true,
            stdin_is_fifo: false,
            has_display: true,
        },
        force_terminal: false,
        inside_spawned_terminal: false,
        parent_lock_pid: None,
        parent_lock_token: None,
        dry_run_status_file: None,
        current_exe: tmp.path.join("appdir/usr/bin/ai-hub-appimage"),
        terminal_hold_secs_on_error: 0,
    };
    let res_inprog = run_bootstrap(inprog_deps, &[]).expect("retry after failed/inprogress");
    assert!(matches!(
        res_inprog,
        BootstrapOutcome::InstalledAndLaunched(_)
    ));
    assert!(matches!(
        verify_installation(&paths, "x86_64", 128),
        InstallationVerifyStatus::Valid(_)
    ));
}

#[test]
fn test_arg_forwarding_apt_t64_post_update_and_terminal_fallbacks() {
    use super::appimage_bootstrap::{
        filter_forwarded_installer_args, map_missing_dependencies_to_apt_packages,
        OsRuntimeDependencyChecker, OsTerminalLauncher, RuntimeDependencyChecker,
    };

    // 1. Space-separated --confirm-unverified must keep its value while bare --confirm-unverified stops at -y
    let (fwd_space, is_dry) = filter_forwarded_installer_args(&[
        "--internal-first-run".to_string(),
        "-p".to_string(),
        "chatgpt,grok".to_string(),
        "--confirm-unverified".to_string(),
        "grok".to_string(),
        "-y".to_string(),
    ]);
    assert!(!is_dry);
    assert_eq!(
        fwd_space,
        vec!["-p", "chatgpt,grok", "--confirm-unverified", "grok", "-y"]
    );

    let (fwd_bare, is_dry2) = filter_forwarded_installer_args(&[
        "--confirm-unverified".to_string(),
        "-y".to_string(),
        "--dry-run".to_string(),
    ]);
    assert!(is_dry2);
    assert_eq!(fwd_bare, vec!["--confirm-unverified", "-y", "--dry-run"]);

    // 2. Separate Debian packages for libcairo-gobject2 and libpangocairo-1.0-0
    let pkgs = map_missing_dependencies_to_apt_packages(
        &[
            "libcairo-gobject.so.2".to_string(),
            "libpangocairo-1.0.so.0".to_string(),
        ],
        &[],
        true,
    )
    .unwrap();
    assert_eq!(pkgs, vec!["libcairo-gobject2", "libpangocairo-1.0-0"]);

    // 3. OsRuntimeDependencyChecker runs apt-get update BEFORE apt-cache show libgtk-3-0t64
    #[derive(Debug)]
    struct AptOrderRunner {
        apt_updated: std::sync::atomic::AtomicBool,
        installed: Arc<Mutex<Vec<String>>>,
        ldd_calls: std::sync::atomic::AtomicUsize,
    }
    impl LinuxCommandRunner for AptOrderRunner {
        fn run(&self, program: &str, args: &[&str], _timeout: Duration) -> CommandOutput {
            if program == "ldd" {
                let n = self
                    .ldd_calls
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let stdout = if n == 0 {
                    "\tlibgtk-3.so.0 => not found\n\tlibpangocairo-1.0.so.0 => not found\n"
                        .to_string()
                } else {
                    "\tlibgtk-3.so.0 => /lib/x86_64-linux-gnu/libgtk-3.so.0 (0x1)\n".to_string()
                };
                return CommandOutput {
                    status_code: Some(0),
                    success: true,
                    stdout,
                    stderr: String::new(),
                    timed_out: false,
                    error: None,
                };
            }
            if program == "apt-cache" && args == ["show", "libgtk-3-0t64"] {
                let updated = self.apt_updated.load(std::sync::atomic::Ordering::SeqCst);
                return CommandOutput {
                    status_code: Some(if updated { 0 } else { 100 }),
                    success: updated,
                    stdout: String::new(),
                    stderr: String::new(),
                    timed_out: false,
                    error: None,
                };
            }
            CommandOutput {
                status_code: Some(0),
                success: true,
                stdout: String::new(),
                stderr: String::new(),
                timed_out: false,
                error: None,
            }
        }
        fn run_elevated(&self, program: &str, args: &[&str], _timeout: Duration) -> CommandOutput {
            if program == "apt-get" && args == ["update"] {
                self.apt_updated
                    .store(true, std::sync::atomic::Ordering::SeqCst);
            } else if program == "env" {
                *self.installed.lock().unwrap() = args.iter().map(|s| (*s).to_string()).collect();
            }
            CommandOutput {
                status_code: Some(0),
                success: true,
                stdout: String::new(),
                stderr: String::new(),
                timed_out: false,
                error: None,
            }
        }
        fn effective_uid(&self) -> u32 {
            0
        }
        fn command_exists(&self, program: &str) -> Option<PathBuf> {
            Some(PathBuf::from(format!("/usr/bin/{program}")))
        }
    }

    let tmp = TempTestDir::new("apt-order");
    let env_query = Arc::new(MockLinuxEnv::new(&tmp.path));
    let installed_pkgs = Arc::new(Mutex::new(Vec::new()));
    let runner = Arc::new(AptOrderRunner {
        apt_updated: std::sync::atomic::AtomicBool::new(false),
        installed: installed_pkgs.clone(),
        ldd_calls: std::sync::atomic::AtomicUsize::new(0),
    });
    let checker = OsRuntimeDependencyChecker::new(runner, env_query);
    checker
        .ensure_dependencies(Path::new("/tmp/ai-hub"))
        .expect("dependency check succeeds");
    let args = installed_pkgs.lock().unwrap();
    assert!(
        args.contains(&"libgtk-3-0t64".to_string()),
        "Expected t64 package selected after apt-get update, got: {:?}",
        *args
    );
    assert!(args.contains(&"libpangocairo-1.0-0".to_string()));

    // 4. find_terminal_spec discovers terminator and tilix fallbacks
    #[derive(Debug)]
    struct OnlyTermRunner {
        term: &'static str,
    }
    impl LinuxCommandRunner for OnlyTermRunner {
        fn run(&self, _program: &str, _args: &[&str], _timeout: Duration) -> CommandOutput {
            CommandOutput::failure(Some(1), "unused")
        }
        fn run_elevated(
            &self,
            _program: &str,
            _args: &[&str],
            _timeout: Duration,
        ) -> CommandOutput {
            CommandOutput::failure(Some(1), "unused")
        }
        fn effective_uid(&self) -> u32 {
            1000
        }
        fn command_exists(&self, program: &str) -> Option<PathBuf> {
            if program == self.term {
                Some(PathBuf::from(format!("/usr/bin/{program}")))
            } else {
                None
            }
        }
    }

    let term_launcher = OsTerminalLauncher;
    let spec_terminator = term_launcher
        .find_terminal_spec(
            &OnlyTermRunner { term: "terminator" },
            Path::new("/tmp/ai-hub-appimage"),
            &["--internal-first-run".to_string()],
        )
        .expect("terminator fallback found");
    assert_eq!(spec_terminator.terminal_kind, "terminator");
    assert_eq!(spec_terminator.args[0], "-x");

    let spec_tilix = term_launcher
        .find_terminal_spec(
            &OnlyTermRunner { term: "tilix" },
            Path::new("/tmp/ai-hub-appimage"),
            &["--internal-first-run".to_string()],
        )
        .expect("tilix fallback found");
    assert_eq!(spec_tilix.terminal_kind, "tilix");
    assert_eq!(spec_tilix.args[0], "-e");

    // 5. pkexec exit 126 dismissal markers (including single-L canceled and generic exit 126 error annotation)
    use super::privilege::is_permission_failure;
    let pkexec_dismissed = CommandOutput {
        status_code: Some(126),
        success: false,
        stdout: String::new(),
        stderr: "Error executing command as another user: Request dismissed\n".to_string(),
        timed_out: false,
        error: None,
    };
    assert!(is_permission_failure(&pkexec_dismissed));

    let pkexec_canceled = CommandOutput {
        status_code: Some(126),
        success: false,
        stdout: String::new(),
        stderr: "Request canceled".to_string(),
        timed_out: false,
        error: None,
    };
    assert!(is_permission_failure(&pkexec_canceled));

    let pkexec_annotated = CommandOutput {
        status_code: Some(126),
        success: false,
        stdout: String::new(),
        stderr: String::new(),
        timed_out: false,
        error: Some(
            "Graphical authentication via pkexec was dismissed or cancelled (exit 126)".to_string(),
        ),
    };
    assert!(is_permission_failure(&pkexec_annotated));
}
