use crate::{
    domain::{
        discovery::DiscoveryStatus, error::RuntimeError, lifecycle::ApplicationLifecycleState,
        provider::ProviderId, runtime::RuntimeSettings,
    },
    manager::AppLifecycleManager,
    registry::ProviderRegistry,
    runtime::LinuxRuntime,
};
use std::str::FromStr;
use std::sync::{Arc, RwLock};

#[test]
fn test_provider_registry_contains_all_six_providers() {
    let registry = ProviderRegistry::new();
    assert_eq!(registry.len(), 6);

    let providers = registry.list();
    assert_eq!(providers.len(), 6);

    let ids: Vec<ProviderId> = providers.into_iter().map(|p| p.id).collect();
    assert_eq!(
        ids,
        vec![
            ProviderId::ChatGPT,
            ProviderId::Gemini,
            ProviderId::Claude,
            ProviderId::Grok,
            ProviderId::Perplexity,
            ProviderId::Kimi,
        ]
    );
}

#[test]
fn test_provider_id_parsing_and_validation() {
    assert_eq!(
        ProviderId::from_str("chatgpt").unwrap(),
        ProviderId::ChatGPT
    );
    assert_eq!(ProviderId::from_str("GEMINI").unwrap(), ProviderId::Gemini);
    assert_eq!(ProviderId::from_str("claude").unwrap(), ProviderId::Claude);
    assert_eq!(ProviderId::from_str("grok").unwrap(), ProviderId::Grok);
    assert_eq!(
        ProviderId::from_str("perplexity").unwrap(),
        ProviderId::Perplexity
    );
    assert_eq!(ProviderId::from_str("kimi").unwrap(), ProviderId::Kimi);

    let err = ProviderId::from_str("unknown_ai");
    assert!(matches!(err, Err(RuntimeError::ProviderNotFound(_))));
}

#[test]
fn test_runtime_settings_validation() {
    let default_settings = RuntimeSettings::default();
    assert!(default_settings.validate().is_ok());
    assert!(default_settings.resource_saver_mode);
    assert!(
        !default_settings.allow_force_termination,
        "Force termination must be disabled by default"
    );

    let invalid_timeout = RuntimeSettings {
        graceful_shutdown_timeout_secs: 0,
        ..default_settings.clone()
    };
    assert!(matches!(
        invalid_timeout.validate(),
        Err(RuntimeError::InvalidSettings(_))
    ));

    let invalid_timeout_high = RuntimeSettings {
        graceful_shutdown_timeout_secs: 100,
        ..default_settings.clone()
    };
    assert!(matches!(
        invalid_timeout_high.validate(),
        Err(RuntimeError::InvalidSettings(_))
    ));

    let invalid_polling = RuntimeSettings {
        metrics_polling_interval_secs: 0,
        ..default_settings
    };
    assert!(matches!(
        invalid_polling.validate(),
        Err(RuntimeError::InvalidSettings(_))
    ));
}

#[test]
fn test_manager_lifecycle_states_and_active_switching() {
    let runtime = Box::new(LinuxRuntime::new());
    let manager = AppLifecycleManager::new(runtime);

    // Initial providers list
    let list = manager.list_providers();
    assert_eq!(list.len(), 6);

    // Initial state of chatgpt
    let state = manager.get_provider_state(ProviderId::ChatGPT).unwrap();
    assert_eq!(state.provider_id, ProviderId::ChatGPT);
    assert!(!state.is_active);
    assert!(matches!(
        state.lifecycle_state,
        ApplicationLifecycleState::Installed
            | ApplicationLifecycleState::NotInstalled
            | ApplicationLifecycleState::Unknown
    ));

    // Active provider setting
    assert_eq!(manager.get_active_provider(), None);
    manager.set_active_provider(ProviderId::ChatGPT).unwrap();
    assert_eq!(manager.get_active_provider(), Some(ProviderId::ChatGPT));

    let updated_state = manager.get_provider_state(ProviderId::ChatGPT).unwrap();
    assert!(updated_state.is_active);

    // Switching active provider to Gemini
    manager.set_active_provider(ProviderId::Gemini).unwrap();
    assert_eq!(manager.get_active_provider(), Some(ProviderId::Gemini));

    let chatgpt_state = manager.get_provider_state(ProviderId::ChatGPT).unwrap();
    let gemini_state = manager.get_provider_state(ProviderId::Gemini).unwrap();
    assert!(
        !chatgpt_state.is_active,
        "ChatGPT should no longer be active"
    );
    assert!(gemini_state.is_active, "Gemini should now be active");
}

#[test]
fn test_manager_stop_and_switch_structured_errors() {
    let runtime = Box::new(MockRuntimePlatform::new(
        Ok(None),
        Err(RuntimeError::ApplicationNotInstalled(
            "Kimi is not installed".to_string(),
        )),
        HashSet::new(),
    ));
    let manager = AppLifecycleManager::new(runtime);

    // In Milestone 4/5, stop_provider is implemented: when not running, returns ApplicationNotRunning
    let stop_res = manager.stop_provider(ProviderId::ChatGPT);
    assert!(matches!(
        stop_res,
        Err(RuntimeError::ApplicationNotRunning(_))
    ));

    // In Milestone 5, switch_provider to uninstalled app returns ApplicationNotInstalled
    let switch_res = manager.switch_provider(ProviderId::Kimi);
    assert!(matches!(
        switch_res,
        Err(RuntimeError::ApplicationNotInstalled(_))
    ));
}

#[test]
fn test_snap_parser_valid_and_edge_cases() {
    use crate::runtime::snap::parse_snap_list_output;

    let sample_output = "\
Name             Version             Rev    Tracking       Publisher         Notes
bare             1.0                 5      latest/stable  canonical**       base
chatgpt-desktop  1.0.7               2      latest/stable  joshua-redmond    -
core22           20240408            1380   latest/stable  canonical**       base
gemini-desktop   0.6.0-1-g69bbec4ce7 11     latest/stable  ken-vandine*      -
gtk-common-themes 0.1-81-g442e3b1    1535   latest/stable/… canonical**       -
snapd            2.63                21759  latest/stable  canonical**       snapd
";

    let packages = parse_snap_list_output(sample_output).expect("Must parse valid snap output");
    assert_eq!(packages.len(), 6);

    let chatgpt = packages
        .iter()
        .find(|p| p.name == "chatgpt-desktop")
        .unwrap();
    assert_eq!(chatgpt.version, "1.0.7");
    assert_eq!(chatgpt.revision, "2");
    assert_eq!(chatgpt.tracking, "latest/stable");
    assert_eq!(chatgpt.publisher.as_deref(), Some("joshua-redmond"));
    assert_eq!(chatgpt.notes, None);

    let bare = packages.iter().find(|p| p.name == "bare").unwrap();
    assert_eq!(bare.notes.as_deref(), Some("base"));

    let gemini = packages
        .iter()
        .find(|p| p.name == "gemini-desktop")
        .unwrap();
    assert_eq!(gemini.version, "0.6.0-1-g69bbec4ce7");
    assert_eq!(gemini.publisher.as_deref(), Some("ken-vandine"));

    // Empty or header-only output
    assert_eq!(parse_snap_list_output("").unwrap().len(), 0);
    assert_eq!(parse_snap_list_output("   \n\n  ").unwrap().len(), 0);
    assert_eq!(
        parse_snap_list_output("Name Version Rev Tracking Publisher Notes\n")
            .unwrap()
            .len(),
        0
    );

    // Malformed line (too few columns) is skipped gracefully
    let malformed =
        "Name Version Rev Tracking Publisher Notes\ncorrupted_line\nvalid 1.0 1 stable pub -";
    let parsed_malformed = parse_snap_list_output(malformed).unwrap();
    assert_eq!(parsed_malformed.len(), 1);
    assert_eq!(parsed_malformed[0].name, "valid");
}

#[test]
fn test_match_provider_against_snaps_exact_and_ambiguous() {
    use crate::domain::discovery::{ApplicationSource, DiscoveryStatus, MatchConfidence};
    use crate::runtime::snap::{match_provider_against_snaps, parse_snap_list_output};

    let sample_output = "\
Name             Version             Rev    Tracking       Publisher         Notes
chatgpt-desktop  1.0.7               2      latest/stable  joshua-redmond    -
gemini-desktop   0.6.0               11     latest/stable  ken-vandine*      -
claude-community 2.1.0               4      latest/stable  someone           -
";
    let packages = parse_snap_list_output(sample_output).unwrap();
    let registry = ProviderRegistry::new();

    // 1. ChatGPT -> ExactCandidate
    let chatgpt_def = registry.get(ProviderId::ChatGPT).unwrap();
    let chatgpt_res = match_provider_against_snaps(chatgpt_def, &packages);
    assert_eq!(chatgpt_res.status, DiscoveryStatus::Confirmed);
    assert_eq!(chatgpt_res.match_confidence, MatchConfidence::Confirmed);
    assert_eq!(chatgpt_res.source, Some(ApplicationSource::Snap));
    assert_eq!(
        chatgpt_res.matched_package,
        Some("chatgpt-desktop".to_string())
    );
    assert_eq!(chatgpt_res.version, Some("1.0.7".to_string()));

    // 2. Gemini -> ExactCandidate
    let gemini_def = registry.get(ProviderId::Gemini).unwrap();
    let gemini_res = match_provider_against_snaps(gemini_def, &packages);
    assert_eq!(gemini_res.status, DiscoveryStatus::Confirmed);
    assert_eq!(gemini_res.match_confidence, MatchConfidence::Confirmed);
    assert_eq!(
        gemini_res.matched_package,
        Some("gemini-desktop".to_string())
    );

    // 3. Claude -> claude-community is not in known candidates, should be Ambiguous
    let claude_def = registry.get(ProviderId::Claude).unwrap();
    let claude_res = match_provider_against_snaps(claude_def, &packages);
    assert_eq!(claude_res.status, DiscoveryStatus::Ambiguous);
    assert_eq!(claude_res.match_confidence, MatchConfidence::Ambiguous);
    assert_eq!(
        claude_res.matched_package,
        Some("claude-community".to_string())
    );

    // 4. Perplexity -> Not installed
    let perplexity_def = registry.get(ProviderId::Perplexity).unwrap();
    let perplexity_res = match_provider_against_snaps(perplexity_def, &packages);
    assert_eq!(perplexity_res.status, DiscoveryStatus::NotInstalled);
    assert_eq!(perplexity_res.match_confidence, MatchConfidence::None);
    assert_eq!(perplexity_res.matched_package, None);
}

#[test]
fn test_generic_naming_guard_rejects_false_positives() {
    use crate::domain::discovery::{DiscoveryStatus, MatchConfidence};
    use crate::runtime::snap::{match_provider_against_snaps, parse_snap_list_output};

    // Packages with generic terms "ai", "chat", "assistant", "desktop"
    let generic_output = "\
Name             Version  Rev   Tracking       Publisher    Notes
ai-workbench     1.0      1     latest/stable  someorg      -
chat-client      2.0      2     latest/stable  someorg      -
desktop-tools    3.0      3     latest/stable  someorg      -
assistant-hub    4.0      4     latest/stable  someorg      -
gtk-common-themes 0.1     5     latest/stable  canonical**  -
";
    let packages = parse_snap_list_output(generic_output).unwrap();
    let registry = ProviderRegistry::new();

    // None of the providers should falsely match these generic names
    for provider in registry.list() {
        let res = match_provider_against_snaps(&provider, &packages);
        assert_eq!(
            res.status,
            DiscoveryStatus::NotInstalled,
            "Provider {} should not match generic package names",
            provider.name
        );
        assert_eq!(res.match_confidence, MatchConfidence::None);
    }
}

#[test]
fn test_discover_all_providers_lifecycle_updates_without_marking_running() {
    let runtime = Box::new(LinuxRuntime::new());
    let manager = AppLifecycleManager::new(runtime);

    let snapshot = manager
        .discover_all_providers()
        .expect("Discovery scan must succeed");
    assert_eq!(snapshot.results.len(), 6);

    // Verify all 6 providers in managed_apps
    for p in manager.list_providers() {
        let state = manager.get_provider_state(p.id).unwrap();
        // Crucial verification: Lifecycle state must NEVER be Running simply due to discovery
        assert_ne!(
            state.lifecycle_state,
            ApplicationLifecycleState::Running,
            "Provider {} must never be marked as Running due to discovery",
            p.id.as_str()
        );
        assert!(
            state.process.is_none(),
            "ProcessIdentity must remain None during discovery"
        );
    }

    // On hosts where chatgpt-desktop and gemini-desktop snaps are actually installed,
    // verify discovery confirmation transitions lifecycle state to Installed (never Running).
    if snapshot.is_snap_available && snapshot.diagnostics.is_none() {
        for pid in [ProviderId::ChatGPT, ProviderId::Gemini] {
            let res = snapshot
                .results
                .iter()
                .find(|r| r.provider_id == pid)
                .unwrap();
            if res.status == DiscoveryStatus::Confirmed {
                let state = manager.get_provider_state(pid).unwrap();
                assert_eq!(state.lifecycle_state, ApplicationLifecycleState::Installed);
            }
        }
    }

    // Deterministic verification: when discovery confirms providers, lifecycle updates to Installed
    // and never Running, with process remaining None.
    let mock = Arc::new(MockWindowsProcessLauncher::new(9001, false, 1000));
    {
        let mut results = mock.discovery_results.lock().unwrap();
        results.push(ProviderDiscoveryResult {
            provider_id: ProviderId::ChatGPT,
            status: DiscoveryStatus::Confirmed,
            match_confidence: crate::domain::discovery::MatchConfidence::Confirmed,
            source: Some(crate::domain::discovery::ApplicationSource::WindowsApp),
            matched_package: Some("ChatGPT.exe".to_string()),
            version: Some("1.0.0".to_string()),
            executable_path: Some("C:\\Program Files\\ChatGPT\\ChatGPT.exe".to_string()),
            details: None,
        });
        results.push(ProviderDiscoveryResult {
            provider_id: ProviderId::Gemini,
            status: DiscoveryStatus::Confirmed,
            match_confidence: crate::domain::discovery::MatchConfidence::Confirmed,
            source: Some(crate::domain::discovery::ApplicationSource::WindowsApp),
            matched_package: Some("Gemini.exe".to_string()),
            version: Some("1.0.0".to_string()),
            executable_path: Some(
                "C:\\Users\\Mock\\AppData\\Local\\Google\\Gemini\\Gemini.exe".to_string(),
            ),
            details: None,
        });
    }
    let mock_manager = AppLifecycleManager::new(Box::new(WindowsRuntime::with_launcher(mock)));
    let mock_snapshot = mock_manager
        .discover_all_providers()
        .expect("Mock discovery scan must succeed");
    assert_eq!(mock_snapshot.results.len(), 2);
    for p in mock_manager.list_providers() {
        let state = mock_manager.get_provider_state(p.id).unwrap();
        assert_ne!(state.lifecycle_state, ApplicationLifecycleState::Running);
        assert!(state.process.is_none());
    }
    for pid in [ProviderId::ChatGPT, ProviderId::Gemini] {
        let state = mock_manager.get_provider_state(pid).unwrap();
        assert_eq!(state.lifecycle_state, ApplicationLifecycleState::Installed);
    }
}

// ============================================================================
// Milestone 3: Safe Application Launching Tests
// ============================================================================

use crate::domain::{
    discovery::InstalledApplication,
    launch::{LaunchRequest, LaunchResult, LaunchStatus},
    lifecycle::{ProcessIdentity, ProcessOwnership},
    provider::LaunchType,
};
use crate::runtime::{traits::RuntimePlatform, ProcessLauncher, WindowsRuntime};
use std::collections::HashSet;
use std::sync::Mutex;

#[derive(Debug)]
#[cfg(target_os = "linux")]
struct MockProcessLauncher {
    spawn_result: Mutex<Result<u32, RuntimeError>>,
    running_pids: Mutex<HashSet<u32>>,
}

#[cfg(target_os = "linux")]
impl MockProcessLauncher {
    fn new(pid: u32, is_running: bool) -> Self {
        let mut pids = HashSet::new();
        if is_running {
            pids.insert(pid);
        }
        Self {
            spawn_result: Mutex::new(Ok(pid)),
            running_pids: Mutex::new(pids),
        }
    }
}

#[cfg(target_os = "linux")]
impl ProcessLauncher for MockProcessLauncher {
    fn spawn(&self, _executable: &str, _args: &[String]) -> Result<u32, RuntimeError> {
        self.spawn_result.lock().unwrap().clone()
    }

    fn is_running(&self, pid: u32) -> bool {
        self.running_pids.lock().unwrap().contains(&pid)
    }

    fn inspect_process(
        &self,
        pid: u32,
    ) -> Result<crate::runtime::linux::ProcessInspection, RuntimeError> {
        let is_run = self.is_running(pid);
        Ok(crate::runtime::linux::ProcessInspection {
            pid,
            exists: is_run,
            uid: if is_run { Some(1000) } else { None },
            start_time_ticks: if is_run { Some(12345) } else { None },
            comm: if is_run {
                Some("chatgpt-desktop".to_string())
            } else {
                None
            },
            cmdline: if is_run {
                Some("/snap/bin/chatgpt-desktop".to_string())
            } else {
                None
            },
            exe_path: if is_run {
                Some("/snap/bin/chatgpt-desktop".to_string())
            } else {
                None
            },
            state: if is_run { Some('S') } else { None },
            children: Vec::new(),
        })
    }

    fn send_signal(&self, pid: u32, _signal: i32) -> Result<(), RuntimeError> {
        self.running_pids.lock().unwrap().remove(&pid);
        Ok(())
    }

    fn get_current_uid(&self) -> u32 {
        1000
    }

    fn read_meminfo(&self) -> Result<String, RuntimeError> {
        Ok("MemTotal:        4000000 kB\nMemFree:          500000 kB\nMemAvailable:    1200000 kB\nBuffers:          100000 kB\nCached:           600000 kB\nSwapTotal:       2000000 kB\nSwapFree:        1500000 kB\n".to_string())
    }
}

#[derive(Debug)]
struct MockRuntimePlatform {
    detect_res: Mutex<Result<Option<InstalledApplication>, RuntimeError>>,
    launch_res: Mutex<Result<LaunchResult, RuntimeError>>,
    running_pids: Mutex<HashSet<u32>>,
}

impl MockRuntimePlatform {
    fn new(
        detect: Result<Option<InstalledApplication>, RuntimeError>,
        launch: Result<LaunchResult, RuntimeError>,
        running_pids: HashSet<u32>,
    ) -> Self {
        Self {
            detect_res: Mutex::new(detect),
            launch_res: Mutex::new(launch),
            running_pids: Mutex::new(running_pids),
        }
    }
}

impl RuntimePlatform for MockRuntimePlatform {
    fn name(&self) -> &'static str {
        "mock"
    }

    fn detect_application(
        &self,
        _provider: &crate::domain::provider::ProviderDefinition,
    ) -> Result<Option<InstalledApplication>, RuntimeError> {
        self.detect_res.lock().unwrap().clone()
    }

    fn discover_all_applications(
        &self,
        _providers: &[crate::domain::provider::ProviderDefinition],
    ) -> Result<crate::domain::discovery::DiscoverySnapshot, RuntimeError> {
        Ok(crate::domain::discovery::DiscoverySnapshot {
            is_snap_available: true,
            scanned_at_ms: 1000,
            total_packages_scanned: 1,
            results: Vec::new(),
            diagnostics: None,
            platform: None,
        })
    }

    fn launch_application(
        &self,
        _app: &InstalledApplication,
    ) -> Result<LaunchResult, RuntimeError> {
        self.launch_res.lock().unwrap().clone()
    }

    fn is_process_running(&self, process: &ProcessIdentity) -> Result<bool, RuntimeError> {
        Ok(self.running_pids.lock().unwrap().contains(&process.pid))
    }

    fn stop_process(
        &self,
        process: &ProcessIdentity,
        _graceful_timeout_secs: u32,
        _allow_force: bool,
    ) -> Result<bool, RuntimeError> {
        let mut pids = self.running_pids.lock().unwrap();
        if pids.contains(&process.pid) {
            pids.remove(&process.pid);
            Ok(true)
        } else {
            Ok(true)
        }
    }

    fn validate_process(
        &self,
        process: &ProcessIdentity,
        _provider: &crate::domain::provider::ProviderDefinition,
    ) -> Result<bool, RuntimeError> {
        Ok(self.running_pids.lock().unwrap().contains(&process.pid))
    }

    fn get_system_resources(&self) -> Result<crate::domain::ResourceSnapshot, RuntimeError> {
        Ok(crate::domain::ResourceSnapshot {
            is_available: true,
            system_memory: Some(crate::domain::resource::SystemMemory {
                total_bytes: 4 * 1024 * 1024 * 1024,
                available_bytes: 2 * 1024 * 1024 * 1024,
                used_bytes: 2 * 1024 * 1024 * 1024,
                used_percentage: 50,
                swap_total_bytes: 2 * 1024 * 1024 * 1024,
                swap_free_bytes: 1500 * 1024 * 1024,
                swap_used_bytes: 500 * 1024 * 1024,
            }),
            memory_pressure_warning: false,
            memory_pressure_message: None,
            tracked_processes_count: 0,
            process_metrics: Vec::new(),
            diagnostics: Some("Mock system resources".to_string()),
            timestamp_ms: 1000,
            ..Default::default()
        })
    }
}

#[test]
fn test_launch_result_and_request_serialization() {
    let req = LaunchRequest {
        provider_id: ProviderId::ChatGPT,
        launch_type: Some(LaunchType::Snap),
        custom_args: Some(vec!["--verbose".to_string()]),
    };
    let json = serde_json::to_string(&req).expect("Serialize LaunchRequest");
    assert!(json.contains("\"provider_id\":\"chatgpt\""));
    assert!(json.contains("\"launch_type\":\"snap\""));

    let res = LaunchResult {
        provider_id: ProviderId::ChatGPT,
        status: LaunchStatus::Running,
        process: Some(ProcessIdentity {
            pid: 12345,
            process_name: "chatgpt-desktop".to_string(),
            start_time_ms: Some(1700000000000),
            start_time_ticks: Some(123456),
            executable_path: Some("/snap/bin/chatgpt-desktop".to_string()),
            ownership: ProcessOwnership::StartedByAIHub,
        }),
        details: Some("Spawned successfully".to_string()),
        launched_at_ms: 1700000000000,
    };
    let res_json = serde_json::to_string(&res).expect("Serialize LaunchResult");
    assert!(res_json.contains("\"status\":\"running\""));
    assert!(res_json.contains("\"pid\":12345"));
    assert!(res_json.contains("\"ownership\":\"started_by_ai_hub\""));
}

#[test]
#[cfg(target_os = "linux")]
fn test_linux_runtime_launch_with_mock_launcher() {
    let mock_launcher = Box::new(MockProcessLauncher::new(9999, true));
    let runtime = LinuxRuntime::with_launcher(mock_launcher);

    let valid_exe = if std::path::Path::new("/snap/bin/chatgpt-desktop").exists() {
        "/snap/bin/chatgpt-desktop".to_string()
    } else {
        "/bin/sh".to_string()
    };

    let app = InstalledApplication {
        provider_id: ProviderId::ChatGPT,
        display_name: "ChatGPT".to_string(),
        version: Some("1.0.7".to_string()),
        launch_type: if valid_exe.starts_with("/snap/") {
            LaunchType::Snap
        } else {
            LaunchType::Executable
        },
        executable_path: valid_exe,
        launch_args: vec![],
        icon_path: None,
        package_id: Some("chatgpt-desktop".to_string()),
    };

    let result = runtime
        .launch_application(&app)
        .expect("Launch must succeed");
    assert_eq!(result.provider_id, ProviderId::ChatGPT);
    assert_eq!(result.status, LaunchStatus::Running);
    assert!(result.process.is_some());
    let proc = result.process.unwrap();
    assert_eq!(proc.pid, 9999);
    assert_eq!(proc.ownership, ProcessOwnership::StartedByAIHub);
}

#[test]
#[cfg(target_os = "linux")]
fn test_linux_runtime_security_validations() {
    let mock_launcher = Box::new(MockProcessLauncher::new(1234, true));
    let runtime = LinuxRuntime::with_launcher(mock_launcher);

    // 1. Relative path rejected
    let rel_app = InstalledApplication {
        provider_id: ProviderId::ChatGPT,
        display_name: "ChatGPT".to_string(),
        version: None,
        launch_type: LaunchType::Executable,
        executable_path: "chatgpt-desktop".to_string(),
        launch_args: vec![],
        icon_path: None,
        package_id: None,
    };
    let rel_err = runtime.launch_application(&rel_app);
    assert!(matches!(rel_err, Err(RuntimeError::InvalidLaunchTarget(_))));

    // 2. Non-existent path rejected
    let non_existent_app = InstalledApplication {
        provider_id: ProviderId::ChatGPT,
        display_name: "ChatGPT".to_string(),
        version: None,
        launch_type: LaunchType::Executable,
        executable_path: "/non/existent/path/to/binary".to_string(),
        launch_args: vec![],
        icon_path: None,
        package_id: None,
    };
    let non_existent_err = runtime.launch_application(&non_existent_app);
    assert!(matches!(
        non_existent_err,
        Err(RuntimeError::LaunchFailed(_))
    ));

    // 3. Command injection rejected
    let injection_app = InstalledApplication {
        provider_id: ProviderId::ChatGPT,
        display_name: "ChatGPT".to_string(),
        version: None,
        launch_type: LaunchType::Executable,
        executable_path: "/bin/echo; rm -rf /".to_string(),
        launch_args: vec![],
        icon_path: None,
        package_id: None,
    };
    let injection_err = runtime.launch_application(&injection_app);
    assert!(matches!(
        injection_err,
        Err(RuntimeError::InvalidLaunchTarget(_))
    ));
}

#[test]
fn test_manager_launch_success_and_state_updates() {
    let app = InstalledApplication {
        provider_id: ProviderId::ChatGPT,
        display_name: "ChatGPT".to_string(),
        version: Some("1.0.7".to_string()),
        launch_type: LaunchType::Snap,
        executable_path: "/snap/bin/chatgpt-desktop".to_string(),
        launch_args: vec![],
        icon_path: None,
        package_id: Some("chatgpt-desktop".to_string()),
    };

    let launch_result = LaunchResult {
        provider_id: ProviderId::ChatGPT,
        status: LaunchStatus::Running,
        process: Some(ProcessIdentity {
            pid: 5555,
            process_name: "chatgpt-desktop".to_string(),
            start_time_ms: Some(1000),
            start_time_ticks: Some(10000),
            executable_path: Some("/snap/bin/chatgpt-desktop".to_string()),
            ownership: ProcessOwnership::StartedByAIHub,
        }),
        details: Some("Spawned".to_string()),
        launched_at_ms: 1000,
    };

    let mut running_pids = HashSet::new();
    running_pids.insert(5555);

    let runtime = Box::new(MockRuntimePlatform::new(
        Ok(Some(app)),
        Ok(launch_result),
        running_pids,
    ));

    let manager = AppLifecycleManager::new(runtime);

    // Initial state
    let state_before = manager.get_provider_state(ProviderId::ChatGPT).unwrap();
    assert_eq!(
        state_before.lifecycle_state,
        ApplicationLifecycleState::Installed
    );
    assert_eq!(state_before.process, None);

    // Launch
    let res = manager
        .launch_provider(ProviderId::ChatGPT)
        .expect("Launch succeeds");
    assert_eq!(res.status, LaunchStatus::Running);
    assert_eq!(res.process.as_ref().unwrap().pid, 5555);

    // State after launch
    let state_after = manager.get_provider_state(ProviderId::ChatGPT).unwrap();
    assert_eq!(
        state_after.lifecycle_state,
        ApplicationLifecycleState::Running
    );
    assert_eq!(state_after.process.as_ref().unwrap().pid, 5555);
    assert_eq!(
        state_after.process.as_ref().unwrap().ownership,
        ProcessOwnership::StartedByAIHub
    );
    assert!(state_after.is_active);
    assert_eq!(manager.get_active_provider(), Some(ProviderId::ChatGPT));
}

#[test]
fn test_manager_launch_already_running_does_not_spawn_duplicate() {
    let app = InstalledApplication {
        provider_id: ProviderId::ChatGPT,
        display_name: "ChatGPT".to_string(),
        version: Some("1.0.7".to_string()),
        launch_type: LaunchType::Snap,
        executable_path: "/snap/bin/chatgpt-desktop".to_string(),
        launch_args: vec![],
        icon_path: None,
        package_id: Some("chatgpt-desktop".to_string()),
    };

    let launch_result = LaunchResult {
        provider_id: ProviderId::ChatGPT,
        status: LaunchStatus::Running,
        process: Some(ProcessIdentity {
            pid: 7777,
            process_name: "chatgpt-desktop".to_string(),
            start_time_ms: Some(2000),
            start_time_ticks: Some(20000),
            executable_path: Some("/snap/bin/chatgpt-desktop".to_string()),
            ownership: ProcessOwnership::StartedByAIHub,
        }),
        details: Some("Spawned".to_string()),
        launched_at_ms: 2000,
    };

    let mut running_pids = HashSet::new();
    running_pids.insert(7777);

    let runtime = Box::new(MockRuntimePlatform::new(
        Ok(Some(app)),
        Ok(launch_result),
        running_pids,
    ));

    let manager = AppLifecycleManager::new(runtime);

    // First launch succeeds
    let first = manager.launch_provider(ProviderId::ChatGPT).unwrap();
    assert_eq!(first.status, LaunchStatus::Running);

    // Second launch detects already running instance and returns AlreadyRunning without re-spawning
    let second = manager.launch_provider(ProviderId::ChatGPT).unwrap();
    assert_eq!(second.status, LaunchStatus::AlreadyRunning);
    assert_eq!(second.process.as_ref().unwrap().pid, 7777);
}

#[test]
fn test_manager_launch_stale_pid_cleanup_and_recovery() {
    let app = InstalledApplication {
        provider_id: ProviderId::ChatGPT,
        display_name: "ChatGPT".to_string(),
        version: Some("1.0.7".to_string()),
        launch_type: LaunchType::Snap,
        executable_path: "/snap/bin/chatgpt-desktop".to_string(),
        launch_args: vec![],
        icon_path: None,
        package_id: Some("chatgpt-desktop".to_string()),
    };

    let launch_result = LaunchResult {
        provider_id: ProviderId::ChatGPT,
        status: LaunchStatus::Running,
        process: Some(ProcessIdentity {
            pid: 8888,
            process_name: "chatgpt-desktop".to_string(),
            start_time_ms: Some(3000),
            start_time_ticks: Some(30000),
            executable_path: Some("/snap/bin/chatgpt-desktop".to_string()),
            ownership: ProcessOwnership::StartedByAIHub,
        }),
        details: Some("Spawned".to_string()),
        launched_at_ms: 3000,
    };

    // Note: PID 8888 is NOT in running_pids (simulating crashed or externally killed process)
    let running_pids = HashSet::new();

    let runtime = Box::new(MockRuntimePlatform::new(
        Ok(Some(app)),
        Ok(launch_result),
        running_pids,
    ));

    let manager = AppLifecycleManager::new(runtime);

    // First launch sets running state
    let _ = manager.launch_provider(ProviderId::ChatGPT).unwrap();

    // Now, is_process_running is false for PID 8888. Second launch should detect stale PID,
    // clean it up, and re-launch
    let second = manager.launch_provider(ProviderId::ChatGPT).unwrap();
    assert_eq!(second.status, LaunchStatus::Running);
}

#[test]
fn test_manager_launch_ambiguous_match_rejected() {
    let runtime = Box::new(MockRuntimePlatform::new(
        Err(RuntimeError::AmbiguousMatch(
            "Multiple packages matched claude".to_string(),
        )),
        Err(RuntimeError::Internal("Should not be called".to_string())),
        HashSet::new(),
    ));

    let manager = AppLifecycleManager::new(runtime);

    let res = manager.launch_provider(ProviderId::Claude);
    assert!(matches!(res, Err(RuntimeError::AmbiguousMatch(_))));

    let state = manager.get_provider_state(ProviderId::Claude).unwrap();
    assert_eq!(state.lifecycle_state, ApplicationLifecycleState::Error);
    assert!(state.error_message.unwrap().contains("Ambiguous"));
}

#[test]
fn test_manager_launch_not_installed_rejected() {
    let runtime = Box::new(MockRuntimePlatform::new(
        Ok(None),
        Err(RuntimeError::Internal("Should not be called".to_string())),
        HashSet::new(),
    ));

    let manager = AppLifecycleManager::new(runtime);

    let res = manager.launch_provider(ProviderId::Perplexity);
    assert!(matches!(res, Err(RuntimeError::ApplicationNotInstalled(_))));

    let state = manager.get_provider_state(ProviderId::Perplexity).unwrap();
    assert_eq!(
        state.lifecycle_state,
        ApplicationLifecycleState::NotInstalled
    );
}

#[test]
#[cfg(target_os = "linux")]
fn test_windows_runtime_launch_unsupported_on_linux() {
    let runtime = WindowsRuntime::new();
    let app = InstalledApplication {
        provider_id: ProviderId::ChatGPT,
        display_name: "ChatGPT".to_string(),
        version: None,
        launch_type: LaunchType::WindowsApp,
        executable_path: "C:\\Program Files\\ChatGPT\\ChatGPT.exe".to_string(),
        launch_args: vec![],
        icon_path: None,
        package_id: None,
    };

    let res = runtime.launch_application(&app);
    // On Linux (POSIX), Windows-style drive-letter paths fail POSIX absoluteness checks,
    // so launch_application strictly rejects the target with InvalidLaunchTarget.
    assert!(matches!(res, Err(RuntimeError::InvalidLaunchTarget(_))));
}

#[test]
fn test_parse_stat_starttime_handles_spaces_and_parentheses() {
    use crate::runtime::linux::parse_stat_starttime;

    // Normal comm
    let normal_stat = "400792 (cat) R 389815 400792 400792 34823 400792 4194304 276 0 0 0 0 0 0 0 20 0 1 0 36420620 8302592";
    assert_eq!(parse_stat_starttime(normal_stat), Some(36420620));

    // Comm containing spaces and nested parentheses
    let complex_stat = "12345 (chatgpt (worker) helper) S 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 987654321 8302592";
    assert_eq!(parse_stat_starttime(complex_stat), Some(987654321));

    // Truncated stat line
    let truncated_stat = "12345 (cat) S 1 2 3";
    assert_eq!(parse_stat_starttime(truncated_stat), None);
}

#[test]
fn test_process_identity_matching_and_rejection() {
    use crate::runtime::linux::{is_process_matching_provider, ProcessInspection};

    let registry = ProviderRegistry::new();
    let chatgpt_def = registry.get(ProviderId::ChatGPT).unwrap();
    let gemini_def = registry.get(ProviderId::Gemini).unwrap();

    // 1. Exact match on comm
    let matching_comm = ProcessInspection {
        pid: 100,
        exists: true,
        uid: Some(1000),
        start_time_ticks: Some(500),
        comm: Some("chatgpt-desktop".to_string()),
        cmdline: Some("/snap/bin/chatgpt-desktop".to_string()),
        exe_path: Some("/snap/chatgpt-desktop/12/chatgpt".to_string()),
        state: Some('S'),
        children: Vec::new(),
    };
    assert!(is_process_matching_provider(
        &matching_comm,
        chatgpt_def,
        None
    ));
    assert!(!is_process_matching_provider(
        &matching_comm,
        gemini_def,
        None
    ));

    // 2. Exact match on snap directory in exe_path
    let matching_exe = ProcessInspection {
        pid: 101,
        exists: true,
        uid: Some(1000),
        start_time_ticks: Some(500),
        comm: Some("gemini".to_string()),
        cmdline: None,
        exe_path: Some("/snap/gemini-desktop/current/gemini".to_string()),
        state: Some('S'),
        children: Vec::new(),
    };
    assert!(is_process_matching_provider(
        &matching_exe,
        gemini_def,
        None
    ));
    assert!(!is_process_matching_provider(
        &matching_exe,
        chatgpt_def,
        None
    ));

    // 3. Rejection of unrelated system process (no false positive)
    let unrelated_proc = ProcessInspection {
        pid: 102,
        exists: true,
        uid: Some(1000),
        start_time_ticks: Some(500),
        comm: Some("gnome-terminal".to_string()),
        cmdline: Some("/usr/bin/gnome-terminal-server".to_string()),
        exe_path: Some("/usr/libexec/gnome-terminal-server".to_string()),
        state: Some('S'),
        children: Vec::new(),
    };
    assert!(!is_process_matching_provider(
        &unrelated_proc,
        chatgpt_def,
        None
    ));
    assert!(!is_process_matching_provider(
        &unrelated_proc,
        gemini_def,
        None
    ));
}

#[test]
fn test_validate_process_uid_mismatch_rejected() {
    use crate::runtime::linux::ProcessInspection;

    let registry = ProviderRegistry::new();
    let chatgpt_def = registry.get(ProviderId::ChatGPT).unwrap();

    // Mock launcher where get_current_uid returns 1000, but process UID is 0 (root)
    struct UidMismatchLauncher;
    impl std::fmt::Debug for UidMismatchLauncher {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "UidMismatchLauncher")
        }
    }
    impl ProcessLauncher for UidMismatchLauncher {
        fn spawn(&self, _executable: &str, _args: &[String]) -> Result<u32, RuntimeError> {
            Ok(200)
        }
        fn is_running(&self, _pid: u32) -> bool {
            true
        }
        fn inspect_process(&self, pid: u32) -> Result<ProcessInspection, RuntimeError> {
            Ok(ProcessInspection {
                pid,
                exists: true,
                uid: Some(0), // Root UID
                start_time_ticks: Some(555),
                comm: Some("chatgpt-desktop".to_string()),
                cmdline: Some("/snap/bin/chatgpt-desktop".to_string()),
                exe_path: Some("/snap/chatgpt-desktop/current/chatgpt".to_string()),
                state: Some('S'),
                children: Vec::new(),
            })
        }
        fn send_signal(&self, _pid: u32, _signal: i32) -> Result<(), RuntimeError> {
            Ok(())
        }
        fn get_current_uid(&self) -> u32 {
            1000 // Regular user UID
        }
        fn read_meminfo(&self) -> Result<String, RuntimeError> {
            Ok("MemTotal: 4000000 kB\nMemAvailable: 2000000 kB\n".to_string())
        }
    }

    let runtime = LinuxRuntime::with_launcher(Box::new(UidMismatchLauncher));
    let proc = ProcessIdentity {
        pid: 200,
        process_name: "chatgpt-desktop".to_string(),
        start_time_ms: Some(1000),
        start_time_ticks: Some(555),
        executable_path: Some("/snap/bin/chatgpt-desktop".to_string()),
        ownership: ProcessOwnership::StartedByAIHub,
    };

    let val_res = runtime.validate_process(&proc, chatgpt_def);
    assert!(
        matches!(val_res, Err(RuntimeError::ProcessVerificationFailed(msg)) if msg.contains("UID"))
    );
}

#[test]
fn test_validate_process_pid_reuse_detected_by_ticks_mismatch() {
    use crate::runtime::linux::ProcessInspection;

    let registry = ProviderRegistry::new();
    let chatgpt_def = registry.get(ProviderId::ChatGPT).unwrap();

    struct PidReuseLauncher;
    impl std::fmt::Debug for PidReuseLauncher {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "PidReuseLauncher")
        }
    }
    impl ProcessLauncher for PidReuseLauncher {
        fn spawn(&self, _executable: &str, _args: &[String]) -> Result<u32, RuntimeError> {
            Ok(300)
        }
        fn is_running(&self, _pid: u32) -> bool {
            true
        }
        fn inspect_process(&self, pid: u32) -> Result<ProcessInspection, RuntimeError> {
            Ok(ProcessInspection {
                pid,
                exists: true,
                uid: Some(1000),
                start_time_ticks: Some(99999), // New process start time
                comm: Some("chatgpt-desktop".to_string()),
                cmdline: Some("/snap/bin/chatgpt-desktop".to_string()),
                exe_path: Some("/snap/chatgpt-desktop/current/chatgpt".to_string()),
                state: Some('S'),
                children: Vec::new(),
            })
        }
        fn send_signal(&self, _pid: u32, _signal: i32) -> Result<(), RuntimeError> {
            Ok(())
        }
        fn get_current_uid(&self) -> u32 {
            1000
        }
        fn read_meminfo(&self) -> Result<String, RuntimeError> {
            Ok("MemTotal: 4000000 kB\nMemAvailable: 2000000 kB\n".to_string())
        }
    }

    let runtime = LinuxRuntime::with_launcher(Box::new(PidReuseLauncher));
    let proc = ProcessIdentity {
        pid: 300,
        process_name: "chatgpt-desktop".to_string(),
        start_time_ms: Some(1000),
        start_time_ticks: Some(11111), // Recorded earlier start time
        executable_path: Some("/snap/bin/chatgpt-desktop".to_string()),
        ownership: ProcessOwnership::StartedByAIHub,
    };

    let val_res = runtime.validate_process(&proc, chatgpt_def);
    assert!(
        matches!(val_res, Err(RuntimeError::ProcessVerificationFailed(msg)) if msg.contains("PID reuse"))
    );
}

#[test]
fn test_stop_provider_graceful_shutdown_success() {
    let app = InstalledApplication {
        provider_id: ProviderId::ChatGPT,
        display_name: "ChatGPT".to_string(),
        version: Some("1.0.7".to_string()),
        launch_type: LaunchType::Snap,
        executable_path: "/snap/bin/chatgpt-desktop".to_string(),
        launch_args: vec![],
        icon_path: None,
        package_id: Some("chatgpt-desktop".to_string()),
    };

    let launch_result = LaunchResult {
        provider_id: ProviderId::ChatGPT,
        status: LaunchStatus::Running,
        process: Some(ProcessIdentity {
            pid: 400,
            process_name: "chatgpt-desktop".to_string(),
            start_time_ms: Some(1000),
            start_time_ticks: Some(12345),
            executable_path: Some("/snap/bin/chatgpt-desktop".to_string()),
            ownership: ProcessOwnership::StartedByAIHub,
        }),
        details: Some("Spawned".to_string()),
        launched_at_ms: 1000,
    };

    let mut running_pids = HashSet::new();
    running_pids.insert(400);

    let runtime = Box::new(MockRuntimePlatform::new(
        Ok(Some(app)),
        Ok(launch_result),
        running_pids,
    ));

    let manager = AppLifecycleManager::new(runtime);

    // Launch first
    manager.launch_provider(ProviderId::ChatGPT).unwrap();
    let state_running = manager.get_provider_state(ProviderId::ChatGPT).unwrap();
    assert_eq!(
        state_running.lifecycle_state,
        ApplicationLifecycleState::Running
    );
    assert!(state_running.is_active);

    // Stop provider
    let stopped = manager
        .stop_provider(ProviderId::ChatGPT)
        .expect("Stop must succeed");
    assert_eq!(
        stopped.lifecycle_state,
        ApplicationLifecycleState::Installed
    );
    assert_eq!(stopped.process, None);
    assert!(!stopped.is_active);
    assert_eq!(manager.get_active_provider(), None);
}

#[test]
fn test_stop_provider_rejects_unowned_process() {
    let app = InstalledApplication {
        provider_id: ProviderId::ChatGPT,
        display_name: "ChatGPT".to_string(),
        version: Some("1.0.7".to_string()),
        launch_type: LaunchType::Snap,
        executable_path: "/snap/bin/chatgpt-desktop".to_string(),
        launch_args: vec![],
        icon_path: None,
        package_id: Some("chatgpt-desktop".to_string()),
    };

    // External process launch result
    let launch_result = LaunchResult {
        provider_id: ProviderId::ChatGPT,
        status: LaunchStatus::Running,
        process: Some(ProcessIdentity {
            pid: 500,
            process_name: "chatgpt-desktop".to_string(),
            start_time_ms: Some(1000),
            start_time_ticks: Some(12345),
            executable_path: Some("/snap/bin/chatgpt-desktop".to_string()),
            ownership: ProcessOwnership::AlreadyRunningExternally, // Not started by AI-Hub
        }),
        details: Some("Spawned externally".to_string()),
        launched_at_ms: 1000,
    };

    let mut running_pids = HashSet::new();
    running_pids.insert(500);

    let runtime = Box::new(MockRuntimePlatform::new(
        Ok(Some(app)),
        Ok(launch_result),
        running_pids,
    ));

    let manager = AppLifecycleManager::new(runtime);
    manager.launch_provider(ProviderId::ChatGPT).unwrap();

    // Attempting to stop an unowned process must fail
    let stop_res = manager.stop_provider(ProviderId::ChatGPT);
    assert!(matches!(
        stop_res,
        Err(RuntimeError::ProcessOwnershipUnknown(_))
    ));
}

#[test]
fn test_discover_all_providers_preserves_running_state_when_alive() {
    let app = InstalledApplication {
        provider_id: ProviderId::ChatGPT,
        display_name: "ChatGPT".to_string(),
        version: Some("1.0.7".to_string()),
        launch_type: LaunchType::Snap,
        executable_path: "/snap/bin/chatgpt-desktop".to_string(),
        launch_args: vec![],
        icon_path: None,
        package_id: Some("chatgpt-desktop".to_string()),
    };

    let launch_result = LaunchResult {
        provider_id: ProviderId::ChatGPT,
        status: LaunchStatus::Running,
        process: Some(ProcessIdentity {
            pid: 600,
            process_name: "chatgpt-desktop".to_string(),
            start_time_ms: Some(1000),
            start_time_ticks: Some(12345),
            executable_path: Some("/snap/bin/chatgpt-desktop".to_string()),
            ownership: ProcessOwnership::StartedByAIHub,
        }),
        details: Some("Spawned".to_string()),
        launched_at_ms: 1000,
    };

    let mut running_pids = HashSet::new();
    running_pids.insert(600);

    let runtime = Box::new(MockRuntimePlatform::new(
        Ok(Some(app)),
        Ok(launch_result),
        running_pids,
    ));

    let manager = AppLifecycleManager::new(runtime);
    manager.launch_provider(ProviderId::ChatGPT).unwrap();

    // Verify currently Running
    let state_before_scan = manager.get_provider_state(ProviderId::ChatGPT).unwrap();
    assert_eq!(
        state_before_scan.lifecycle_state,
        ApplicationLifecycleState::Running
    );

    // Run discovery scan while process is alive
    let _ = manager.discover_all_providers().unwrap();

    // Running state must NOT be corrupted to Installed!
    let state_after_scan = manager.get_provider_state(ProviderId::ChatGPT).unwrap();
    assert_eq!(
        state_after_scan.lifecycle_state,
        ApplicationLifecycleState::Running,
        "System scan must not corrupt verified running application to Installed"
    );
    assert!(state_after_scan.process.is_some());
    assert_eq!(state_after_scan.process.unwrap().pid, 600);
}

#[test]
fn test_discover_all_providers_cleans_up_stale_pid_when_dead() {
    let app = InstalledApplication {
        provider_id: ProviderId::ChatGPT,
        display_name: "ChatGPT".to_string(),
        version: Some("1.0.7".to_string()),
        launch_type: LaunchType::Snap,
        executable_path: "/snap/bin/chatgpt-desktop".to_string(),
        launch_args: vec![],
        icon_path: None,
        package_id: Some("chatgpt-desktop".to_string()),
    };

    let launch_result = LaunchResult {
        provider_id: ProviderId::ChatGPT,
        status: LaunchStatus::Running,
        process: Some(ProcessIdentity {
            pid: 700,
            process_name: "chatgpt-desktop".to_string(),
            start_time_ms: Some(1000),
            start_time_ticks: Some(12345),
            executable_path: Some("/snap/bin/chatgpt-desktop".to_string()),
            ownership: ProcessOwnership::StartedByAIHub,
        }),
        details: Some("Spawned".to_string()),
        launched_at_ms: 1000,
    };

    let mut running_pids = HashSet::new();
    running_pids.insert(700);

    let runtime = Box::new(MockRuntimePlatform::new(
        Ok(Some(app)),
        Ok(launch_result),
        running_pids,
    ));

    let manager = AppLifecycleManager::new(runtime);
    manager.launch_provider(ProviderId::ChatGPT).unwrap();

    // Now simulate process termination outside AI-Hub by stopping tracking in runtime
    let _ = manager.stop_provider(ProviderId::ChatGPT).unwrap();

    // Now re-discover
    let _ = manager.discover_all_providers().unwrap();
    let state = manager.get_provider_state(ProviderId::ChatGPT).unwrap();
    assert_eq!(state.lifecycle_state, ApplicationLifecycleState::Installed);
    assert_eq!(state.process, None);
}

#[test]
fn test_get_system_resources_reads_meminfo_and_flags_pressure() {
    use crate::runtime::linux::ProcessInspection;

    struct LowMemLauncher;
    impl std::fmt::Debug for LowMemLauncher {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "LowMemLauncher")
        }
    }
    impl ProcessLauncher for LowMemLauncher {
        fn spawn(&self, _executable: &str, _args: &[String]) -> Result<u32, RuntimeError> {
            Ok(1)
        }
        fn is_running(&self, _pid: u32) -> bool {
            false
        }
        fn inspect_process(&self, _pid: u32) -> Result<ProcessInspection, RuntimeError> {
            Ok(ProcessInspection::default())
        }
        fn send_signal(&self, _pid: u32, _signal: i32) -> Result<(), RuntimeError> {
            Ok(())
        }
        fn get_current_uid(&self) -> u32 {
            1000
        }
        fn read_meminfo(&self) -> Result<String, RuntimeError> {
            // Total 4 GB, only 300 MB available (> 92% used -> should trigger memory pressure warning)
            Ok("\
MemTotal:        4096000 kB
MemFree:          100000 kB
MemAvailable:     307200 kB
Buffers:           50000 kB
Cached:           150000 kB
SwapTotal:       2048000 kB
SwapFree:        1024000 kB
"
            .to_string())
        }
    }

    let runtime = LinuxRuntime::with_launcher(Box::new(LowMemLauncher));
    let snapshot = runtime
        .get_system_resources()
        .expect("Resources must be read");

    assert!(snapshot.is_available);
    assert!(
        snapshot.memory_pressure_warning,
        "Should flag memory pressure when available < 512 MB"
    );
    assert!(snapshot.memory_pressure_message.is_some());
    let sys_mem = snapshot.system_memory.expect("System memory parsed");
    assert_eq!(sys_mem.total_bytes, 4096000 * 1024);
    assert_eq!(sys_mem.available_bytes, 307200 * 1024);
}

#[test]
fn test_parse_stat_state() {
    use crate::runtime::linux::parse_stat_state;

    let stat_running = "1234 (chatgpt-desktop) R 100 100 100 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0";
    assert_eq!(parse_stat_state(stat_running), Some('R'));

    let stat_sleeping = "1234 (gemini-desktop) S 100 100 100 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0";
    assert_eq!(parse_stat_state(stat_sleeping), Some('S'));

    let stat_zombie = "1234 (gemini-desktop) Z 100 100 100 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0";
    assert_eq!(parse_stat_state(stat_zombie), Some('Z'));

    let stat_dead = "1234 (gemini-desktop) X 100 100 100 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0";
    assert_eq!(parse_stat_state(stat_dead), Some('X'));

    assert_eq!(parse_stat_state("invalid stat"), None);
}

#[test]
fn test_reconcile_provider_states_detects_manual_exit() {
    let app = InstalledApplication {
        provider_id: ProviderId::Gemini,
        display_name: "Gemini".to_string(),
        version: Some("0.6.0".to_string()),
        launch_type: LaunchType::Snap,
        executable_path: "/snap/bin/gemini-desktop".to_string(),
        launch_args: vec![],
        icon_path: None,
        package_id: Some("gemini-desktop".to_string()),
    };

    let launch_result = LaunchResult {
        provider_id: ProviderId::Gemini,
        status: LaunchStatus::Running,
        process: Some(ProcessIdentity {
            pid: 800,
            process_name: "gemini-desktop".to_string(),
            start_time_ms: Some(1000),
            start_time_ticks: Some(12345),
            executable_path: Some("/snap/bin/gemini-desktop".to_string()),
            ownership: ProcessOwnership::StartedByAIHub,
        }),
        details: Some("Spawned".to_string()),
        launched_at_ms: 1000,
    };

    let mut running_pids = HashSet::new();
    running_pids.insert(800);

    let runtime = Box::new(MockRuntimePlatform::new(
        Ok(Some(app)),
        Ok(launch_result),
        running_pids,
    ));

    let manager = AppLifecycleManager::new(runtime);
    manager.launch_provider(ProviderId::Gemini).unwrap();

    let state_before = manager.get_provider_state(ProviderId::Gemini).unwrap();
    assert_eq!(
        state_before.lifecycle_state,
        ApplicationLifecycleState::Running
    );
    assert!(state_before.process.is_some());

    // Simulate external manual exit by stopping tracking in runtime
    let _ = manager.stop_provider(ProviderId::Gemini);

    // Call reconcile_provider_states
    let reconciled = manager.reconcile_provider_states().unwrap();
    let gemini_reconciled = reconciled.get(&ProviderId::Gemini).unwrap();
    assert_eq!(
        gemini_reconciled.lifecycle_state,
        ApplicationLifecycleState::Installed
    );
    assert_eq!(gemini_reconciled.process, None);
    assert!(!gemini_reconciled.is_active);
}

#[test]
fn test_stop_provider_when_process_already_exited_reconciles_cleanly() {
    let app = InstalledApplication {
        provider_id: ProviderId::ChatGPT,
        display_name: "ChatGPT".to_string(),
        version: Some("1.0.7".to_string()),
        launch_type: LaunchType::Snap,
        executable_path: "/snap/bin/chatgpt-desktop".to_string(),
        launch_args: vec![],
        icon_path: None,
        package_id: Some("chatgpt-desktop".to_string()),
    };

    let launch_result = LaunchResult {
        provider_id: ProviderId::ChatGPT,
        status: LaunchStatus::Running,
        process: Some(ProcessIdentity {
            pid: 850,
            process_name: "chatgpt-desktop".to_string(),
            start_time_ms: Some(1000),
            start_time_ticks: Some(12345),
            executable_path: Some("/snap/bin/chatgpt-desktop".to_string()),
            ownership: ProcessOwnership::StartedByAIHub,
        }),
        details: Some("Spawned".to_string()),
        launched_at_ms: 1000,
    };

    let mut running_pids = HashSet::new();
    running_pids.insert(850);

    let runtime = Box::new(MockRuntimePlatform::new(
        Ok(Some(app)),
        Ok(launch_result),
        running_pids,
    ));

    let manager = AppLifecycleManager::new(runtime);
    manager.launch_provider(ProviderId::ChatGPT).unwrap();

    // Now simulate process already exited before user clicks Stop
    let stopped = manager.stop_provider(ProviderId::ChatGPT).unwrap();
    assert_eq!(
        stopped.lifecycle_state,
        ApplicationLifecycleState::Installed
    );
    assert_eq!(stopped.process, None);

    // Second stop should return ApplicationNotRunning cleanly since no process is tracked
    let second_stop = manager.stop_provider(ProviderId::ChatGPT);
    assert!(matches!(
        second_stop,
        Err(RuntimeError::ApplicationNotRunning(_))
    ));
}

#[test]
fn test_two_phase_graceful_stop_sigterm_then_sigquit() {
    use crate::runtime::linux::ProcessInspection;

    #[derive(Debug)]
    struct MockElectronLauncher {
        signals_received: Arc<RwLock<Vec<i32>>>,
        is_alive: Arc<RwLock<bool>>,
    }

    impl ProcessLauncher for MockElectronLauncher {
        fn spawn(&self, _executable: &str, _args: &[String]) -> Result<u32, RuntimeError> {
            Ok(900)
        }
        fn is_running(&self, _pid: u32) -> bool {
            *self.is_alive.read().unwrap()
        }
        fn inspect_process(&self, pid: u32) -> Result<ProcessInspection, RuntimeError> {
            Ok(ProcessInspection {
                pid,
                exists: *self.is_alive.read().unwrap(),
                uid: Some(1000),
                start_time_ticks: Some(12345),
                comm: Some("gemini-desktop".to_string()),
                cmdline: Some("/snap/bin/gemini-desktop".to_string()),
                exe_path: Some("/snap/gemini-desktop/current/gemini".to_string()),
                state: Some('S'),
                children: vec![901, 902],
            })
        }
        fn send_signal(&self, _pid: u32, signal: i32) -> Result<(), RuntimeError> {
            self.signals_received.write().unwrap().push(signal);
            if signal == 3 {
                *self.is_alive.write().unwrap() = false;
            }
            Ok(())
        }
        fn get_current_uid(&self) -> u32 {
            1000
        }
        fn read_meminfo(&self) -> Result<String, RuntimeError> {
            Ok("MemTotal: 4000000 kB\nMemAvailable: 2000000 kB\n".to_string())
        }
    }

    let signals = Arc::new(RwLock::new(Vec::new()));
    let is_alive = Arc::new(RwLock::new(true));

    let launcher = Box::new(MockElectronLauncher {
        signals_received: signals.clone(),
        is_alive: is_alive.clone(),
    });

    let runtime = LinuxRuntime::with_launcher(launcher);
    let proc = ProcessIdentity {
        pid: 900,
        process_name: "gemini-desktop".to_string(),
        start_time_ms: Some(1000),
        start_time_ticks: Some(12345),
        executable_path: Some("/snap/bin/gemini-desktop".to_string()),
        ownership: ProcessOwnership::StartedByAIHub,
    };

    let stop_result = runtime.stop_process(&proc, 3, false);
    assert!(
        stop_result.is_ok(),
        "Stop must succeed via graceful signal phase 2"
    );
    assert!(stop_result.unwrap());

    let recorded_signals = signals.read().unwrap().clone();
    assert!(
        recorded_signals.contains(&15),
        "Phase 1 must send SIGTERM (15)"
    );
    assert!(
        recorded_signals.contains(&3),
        "Phase 2 must send SIGQUIT (3) when SIGTERM is intercepted"
    );
    assert!(
        !recorded_signals.contains(&9),
        "Strictly NO force-kill (SIGKILL 9)"
    );
}

#[test]
fn test_uncooperative_process_times_out_truthfully_without_sigkill() {
    use crate::runtime::linux::ProcessInspection;

    #[derive(Debug)]
    struct StubbornLauncher {
        signals_received: Arc<RwLock<Vec<i32>>>,
    }

    impl ProcessLauncher for StubbornLauncher {
        fn spawn(&self, _executable: &str, _args: &[String]) -> Result<u32, RuntimeError> {
            Ok(950)
        }
        fn is_running(&self, _pid: u32) -> bool {
            true // Never stops
        }
        fn inspect_process(&self, pid: u32) -> Result<ProcessInspection, RuntimeError> {
            Ok(ProcessInspection {
                pid,
                exists: true,
                uid: Some(1000),
                start_time_ticks: Some(12345),
                comm: Some("gemini-desktop".to_string()),
                cmdline: Some("/snap/bin/gemini-desktop".to_string()),
                exe_path: Some("/snap/gemini-desktop/current/gemini".to_string()),
                state: Some('S'),
                children: vec![],
            })
        }
        fn send_signal(&self, _pid: u32, signal: i32) -> Result<(), RuntimeError> {
            self.signals_received.write().unwrap().push(signal);
            Ok(())
        }
        fn get_current_uid(&self) -> u32 {
            1000
        }
        fn read_meminfo(&self) -> Result<String, RuntimeError> {
            Ok("MemTotal: 4000000 kB\nMemAvailable: 2000000 kB\n".to_string())
        }
    }

    let signals = Arc::new(RwLock::new(Vec::new()));
    let launcher = Box::new(StubbornLauncher {
        signals_received: signals.clone(),
    });

    let runtime = LinuxRuntime::with_launcher(launcher);
    let proc = ProcessIdentity {
        pid: 950,
        process_name: "gemini-desktop".to_string(),
        start_time_ms: Some(1000),
        start_time_ticks: Some(12345),
        executable_path: Some("/snap/bin/gemini-desktop".to_string()),
        ownership: ProcessOwnership::StartedByAIHub,
    };

    let res = runtime.stop_process(&proc, 3, false);
    assert!(
        matches!(res, Err(RuntimeError::ShutdownTimeout(_))),
        "Must report truthful ShutdownTimeout"
    );

    let recorded = signals.read().unwrap().clone();
    assert!(
        !recorded.contains(&9),
        "Must NEVER deliver SIGKILL 9 under graceful policy"
    );
}

#[test]
fn test_launch_gemini_preserves_chatgpt_running_state() {
    let chatgpt_app = InstalledApplication {
        provider_id: ProviderId::ChatGPT,
        display_name: "ChatGPT".to_string(),
        version: Some("1.0.7".to_string()),
        launch_type: LaunchType::Snap,
        executable_path: "/snap/bin/chatgpt-desktop".to_string(),
        launch_args: vec![],
        icon_path: None,
        package_id: Some("chatgpt-desktop".to_string()),
    };

    let launch_chatgpt = LaunchResult {
        provider_id: ProviderId::ChatGPT,
        status: LaunchStatus::Running,
        process: Some(ProcessIdentity {
            pid: 1001,
            process_name: "chatgpt-desktop".to_string(),
            start_time_ms: Some(1000),
            start_time_ticks: Some(12345),
            executable_path: Some("/snap/bin/chatgpt-desktop".to_string()),
            ownership: ProcessOwnership::StartedByAIHub,
        }),
        details: Some("Spawned ChatGPT".to_string()),
        launched_at_ms: 1000,
    };

    let mut running_pids = HashSet::new();
    running_pids.insert(1001);

    let runtime = Box::new(MockRuntimePlatform::new(
        Ok(Some(chatgpt_app)),
        Ok(launch_chatgpt),
        running_pids,
    ));

    let manager = AppLifecycleManager::new(runtime);
    manager.launch_provider(ProviderId::ChatGPT).unwrap();

    let state_before = manager.get_provider_state(ProviderId::ChatGPT).unwrap();
    assert_eq!(
        state_before.lifecycle_state,
        ApplicationLifecycleState::Running
    );

    // Now reconcile provider states - ChatGPT must remain Running
    let reconciled = manager.reconcile_provider_states().unwrap();
    let chatgpt_reconciled = reconciled.get(&ProviderId::ChatGPT).unwrap();
    assert_eq!(
        chatgpt_reconciled.lifecycle_state,
        ApplicationLifecycleState::Running
    );
    assert!(chatgpt_reconciled.process.is_some());
    assert_eq!(chatgpt_reconciled.process.as_ref().unwrap().pid, 1001);
}

// ============================================================================
// MILESTONE 5: SAFE APPLICATION SWITCHING & RESOURCE SAVER ENFORCEMENT TESTS
// ============================================================================

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Barrier;

struct SwitchingMockRuntime {
    installed_apps: Mutex<HashMap<ProviderId, InstalledApplication>>,
    running_pids: Mutex<HashSet<u32>>,
    pid_to_provider: Mutex<HashMap<u32, ProviderId>>,
    next_pid: AtomicU32,
    stop_fail_provider: Mutex<Option<ProviderId>>,
    launch_fail_provider: Mutex<Option<ProviderId>>,
    stopped_providers: Mutex<Vec<ProviderId>>,
    launched_providers: Mutex<Vec<ProviderId>>,
    barrier_on_stop: Mutex<Option<(Arc<Barrier>, Arc<Barrier>)>>,
}

impl SwitchingMockRuntime {
    fn new() -> Self {
        Self {
            installed_apps: Mutex::new(HashMap::new()),
            running_pids: Mutex::new(HashSet::new()),
            pid_to_provider: Mutex::new(HashMap::new()),
            next_pid: AtomicU32::new(100),
            stop_fail_provider: Mutex::new(None),
            launch_fail_provider: Mutex::new(None),
            stopped_providers: Mutex::new(Vec::new()),
            launched_providers: Mutex::new(Vec::new()),
            barrier_on_stop: Mutex::new(None),
        }
    }

    fn register_app(&self, app: InstalledApplication) {
        self.installed_apps
            .lock()
            .unwrap()
            .insert(app.provider_id, app);
    }
}

impl RuntimePlatform for SwitchingMockRuntime {
    fn name(&self) -> &'static str {
        "switching_mock"
    }

    fn detect_application(
        &self,
        provider: &crate::domain::provider::ProviderDefinition,
    ) -> Result<Option<InstalledApplication>, RuntimeError> {
        let apps = self.installed_apps.lock().unwrap();
        Ok(apps.get(&provider.id).cloned())
    }

    fn discover_all_applications(
        &self,
        _providers: &[crate::domain::provider::ProviderDefinition],
    ) -> Result<crate::domain::discovery::DiscoverySnapshot, RuntimeError> {
        Ok(crate::domain::discovery::DiscoverySnapshot {
            is_snap_available: true,
            scanned_at_ms: 1000,
            total_packages_scanned: 1,
            results: Vec::new(),
            diagnostics: None,
            platform: None,
        })
    }

    fn launch_application(&self, app: &InstalledApplication) -> Result<LaunchResult, RuntimeError> {
        if let Some(fail_id) = self.launch_fail_provider.lock().unwrap().as_ref() {
            if *fail_id == app.provider_id {
                return Err(RuntimeError::LaunchFailed(format!(
                    "Simulated launch failure for {}",
                    app.provider_id.as_str()
                )));
            }
        }

        let pid = self.next_pid.fetch_add(1, Ordering::SeqCst);
        self.running_pids.lock().unwrap().insert(pid);
        self.pid_to_provider
            .lock()
            .unwrap()
            .insert(pid, app.provider_id);
        self.launched_providers
            .lock()
            .unwrap()
            .push(app.provider_id);

        Ok(LaunchResult {
            provider_id: app.provider_id,
            status: LaunchStatus::Running,
            process: Some(ProcessIdentity {
                pid,
                process_name: format!("{}-desktop", app.provider_id.as_str()),
                start_time_ms: Some(1000),
                start_time_ticks: Some(12345),
                executable_path: Some(app.executable_path.clone()),
                ownership: ProcessOwnership::StartedByAIHub,
            }),
            details: Some(format!(
                "Spawned {} with PID {}",
                app.provider_id.as_str(),
                pid
            )),
            launched_at_ms: 1000,
        })
    }

    fn is_process_running(&self, process: &ProcessIdentity) -> Result<bool, RuntimeError> {
        Ok(self.running_pids.lock().unwrap().contains(&process.pid))
    }

    fn validate_process(
        &self,
        process: &ProcessIdentity,
        _provider: &crate::domain::provider::ProviderDefinition,
    ) -> Result<bool, RuntimeError> {
        Ok(self.running_pids.lock().unwrap().contains(&process.pid))
    }

    fn stop_process(
        &self,
        process: &ProcessIdentity,
        _graceful_timeout_secs: u32,
        _allow_force: bool,
    ) -> Result<bool, RuntimeError> {
        if let Some((enter_b, exit_b)) = self.barrier_on_stop.lock().unwrap().take() {
            enter_b.wait();
            exit_b.wait();
        }

        let provider_opt = self
            .pid_to_provider
            .lock()
            .unwrap()
            .get(&process.pid)
            .copied();

        if let Some(provider_id) = provider_opt {
            if let Some(fail_id) = self.stop_fail_provider.lock().unwrap().as_ref() {
                if *fail_id == provider_id {
                    return Err(RuntimeError::ShutdownTimeout(format!(
                        "Graceful shutdown timeout exceeded for PID {}",
                        process.pid
                    )));
                }
            }
            self.stopped_providers.lock().unwrap().push(provider_id);
        }

        self.running_pids.lock().unwrap().remove(&process.pid);
        Ok(true)
    }

    fn get_system_resources(&self) -> Result<crate::domain::ResourceSnapshot, RuntimeError> {
        Ok(crate::domain::ResourceSnapshot {
            is_available: true,
            system_memory: Some(crate::domain::resource::SystemMemory {
                total_bytes: 4 * 1024 * 1024 * 1024,
                available_bytes: 2 * 1024 * 1024 * 1024,
                used_bytes: 2 * 1024 * 1024 * 1024,
                used_percentage: 50,
                swap_total_bytes: 2 * 1024 * 1024 * 1024,
                swap_free_bytes: 1500 * 1024 * 1024,
                swap_used_bytes: 500 * 1024 * 1024,
            }),
            memory_pressure_warning: false,
            memory_pressure_message: None,
            tracked_processes_count: self.running_pids.lock().unwrap().len(),
            process_metrics: Vec::new(),
            diagnostics: Some("Switching mock resources".to_string()),
            timestamp_ms: 1000,
            ..Default::default()
        })
    }
}

#[derive(Clone)]
struct SharedSwitchingMock(Arc<SwitchingMockRuntime>);

impl RuntimePlatform for SharedSwitchingMock {
    fn name(&self) -> &'static str {
        self.0.name()
    }
    fn detect_application(
        &self,
        provider: &crate::domain::provider::ProviderDefinition,
    ) -> Result<Option<InstalledApplication>, RuntimeError> {
        self.0.detect_application(provider)
    }
    fn discover_all_applications(
        &self,
        providers: &[crate::domain::provider::ProviderDefinition],
    ) -> Result<crate::domain::discovery::DiscoverySnapshot, RuntimeError> {
        self.0.discover_all_applications(providers)
    }
    fn launch_application(&self, app: &InstalledApplication) -> Result<LaunchResult, RuntimeError> {
        self.0.launch_application(app)
    }
    fn is_process_running(&self, process: &ProcessIdentity) -> Result<bool, RuntimeError> {
        self.0.is_process_running(process)
    }
    fn validate_process(
        &self,
        process: &ProcessIdentity,
        provider: &crate::domain::provider::ProviderDefinition,
    ) -> Result<bool, RuntimeError> {
        self.0.validate_process(process, provider)
    }
    fn stop_process(
        &self,
        process: &ProcessIdentity,
        timeout: u32,
        force: bool,
    ) -> Result<bool, RuntimeError> {
        self.0.stop_process(process, timeout, force)
    }
    fn get_system_resources(&self) -> Result<crate::domain::ResourceSnapshot, RuntimeError> {
        self.0.get_system_resources()
    }
}

#[test]
fn test_milestone_5_successful_provider_switch_with_resource_saver() {
    let mock = Arc::new(SwitchingMockRuntime::new());
    mock.register_app(InstalledApplication {
        provider_id: ProviderId::ChatGPT,
        display_name: "ChatGPT".to_string(),
        version: Some("1.0.7".to_string()),
        launch_type: LaunchType::Snap,
        executable_path: "/snap/bin/chatgpt-desktop".to_string(),
        launch_args: vec![],
        icon_path: None,
        package_id: Some("chatgpt-desktop".to_string()),
    });
    mock.register_app(InstalledApplication {
        provider_id: ProviderId::Gemini,
        display_name: "Gemini".to_string(),
        version: Some("0.6.0".to_string()),
        launch_type: LaunchType::Snap,
        executable_path: "/snap/bin/gemini-desktop".to_string(),
        launch_args: vec![],
        icon_path: None,
        package_id: Some("gemini-desktop".to_string()),
    });

    let manager = AppLifecycleManager::new(Box::new(SharedSwitchingMock(mock.clone())));

    // Launch ChatGPT
    let initial_launch = manager.launch_provider(ProviderId::ChatGPT).unwrap();
    assert_eq!(initial_launch.status, LaunchStatus::Running);
    assert_eq!(manager.get_active_provider(), Some(ProviderId::ChatGPT));

    let chatgpt_state = manager.get_provider_state(ProviderId::ChatGPT).unwrap();
    assert_eq!(
        chatgpt_state.lifecycle_state,
        ApplicationLifecycleState::Running
    );

    // Switch to Gemini with Resource Saver mode (enabled by default)
    let switched = manager
        .switch_provider(ProviderId::Gemini)
        .expect("Switch must succeed");
    assert_eq!(switched.provider_id, ProviderId::Gemini);
    assert_eq!(switched.lifecycle_state, ApplicationLifecycleState::Running);
    assert!(switched.is_active);
    assert_eq!(manager.get_active_provider(), Some(ProviderId::Gemini));

    // ChatGPT must be stopped and marked Installed
    let chatgpt_after = manager.get_provider_state(ProviderId::ChatGPT).unwrap();
    assert_eq!(
        chatgpt_after.lifecycle_state,
        ApplicationLifecycleState::Installed
    );
    assert_eq!(chatgpt_after.process, None);
    assert!(!chatgpt_after.is_active);

    // Verify mock records
    assert_eq!(
        *mock.stopped_providers.lock().unwrap(),
        vec![ProviderId::ChatGPT]
    );
    assert_eq!(
        *mock.launched_providers.lock().unwrap(),
        vec![ProviderId::ChatGPT, ProviderId::Gemini]
    );
}

#[test]
fn test_milestone_5_switch_aborts_on_stop_failure_never_launches_target() {
    let mock = Arc::new(SwitchingMockRuntime::new());
    mock.register_app(InstalledApplication {
        provider_id: ProviderId::ChatGPT,
        display_name: "ChatGPT".to_string(),
        version: Some("1.0.7".to_string()),
        launch_type: LaunchType::Snap,
        executable_path: "/snap/bin/chatgpt-desktop".to_string(),
        launch_args: vec![],
        icon_path: None,
        package_id: Some("chatgpt-desktop".to_string()),
    });
    mock.register_app(InstalledApplication {
        provider_id: ProviderId::Gemini,
        display_name: "Gemini".to_string(),
        version: Some("0.6.0".to_string()),
        launch_type: LaunchType::Snap,
        executable_path: "/snap/bin/gemini-desktop".to_string(),
        launch_args: vec![],
        icon_path: None,
        package_id: Some("gemini-desktop".to_string()),
    });

    let manager = AppLifecycleManager::new(Box::new(SharedSwitchingMock(mock.clone())));
    manager.launch_provider(ProviderId::ChatGPT).unwrap();

    // Configure stop failure for ChatGPT
    mock.stop_fail_provider
        .lock()
        .unwrap()
        .replace(ProviderId::ChatGPT);

    let res = manager.switch_provider(ProviderId::Gemini);
    assert!(
        matches!(res, Err(RuntimeError::SwitchFailed(msg)) if msg.contains("Graceful shutdown timeout")),
        "Switch must abort truthfully with SwitchFailed"
    );

    // Target (Gemini) was NEVER launched
    assert_eq!(
        *mock.launched_providers.lock().unwrap(),
        vec![ProviderId::ChatGPT]
    );

    // Target (Gemini) lifecycle state is reverted to Installed, NOT left in Switching
    let gemini_state = manager.get_provider_state(ProviderId::Gemini).unwrap();
    assert_eq!(
        gemini_state.lifecycle_state,
        ApplicationLifecycleState::Installed
    );
}

#[test]
fn test_milestone_5_switch_target_not_installed_fails_before_stopping_previous() {
    let mock = Arc::new(SwitchingMockRuntime::new());
    mock.register_app(InstalledApplication {
        provider_id: ProviderId::ChatGPT,
        display_name: "ChatGPT".to_string(),
        version: Some("1.0.7".to_string()),
        launch_type: LaunchType::Snap,
        executable_path: "/snap/bin/chatgpt-desktop".to_string(),
        launch_args: vec![],
        icon_path: None,
        package_id: Some("chatgpt-desktop".to_string()),
    });

    let manager = AppLifecycleManager::new(Box::new(SharedSwitchingMock(mock.clone())));
    manager.launch_provider(ProviderId::ChatGPT).unwrap();

    // Grok is not installed
    let res = manager.switch_provider(ProviderId::Grok);
    assert!(
        matches!(res, Err(RuntimeError::ApplicationNotInstalled(_))),
        "Must validate target installation before stopping active apps"
    );

    // ChatGPT was NOT stopped
    assert_eq!(mock.stopped_providers.lock().unwrap().len(), 0);
    let chatgpt_state = manager.get_provider_state(ProviderId::ChatGPT).unwrap();
    assert_eq!(
        chatgpt_state.lifecycle_state,
        ApplicationLifecycleState::Running
    );
}

#[test]
fn test_milestone_5_switch_target_launch_failure_leaves_previous_stopped_and_target_error() {
    let mock = Arc::new(SwitchingMockRuntime::new());
    mock.register_app(InstalledApplication {
        provider_id: ProviderId::ChatGPT,
        display_name: "ChatGPT".to_string(),
        version: Some("1.0.7".to_string()),
        launch_type: LaunchType::Snap,
        executable_path: "/snap/bin/chatgpt-desktop".to_string(),
        launch_args: vec![],
        icon_path: None,
        package_id: Some("chatgpt-desktop".to_string()),
    });
    mock.register_app(InstalledApplication {
        provider_id: ProviderId::Gemini,
        display_name: "Gemini".to_string(),
        version: Some("0.6.0".to_string()),
        launch_type: LaunchType::Snap,
        executable_path: "/snap/bin/gemini-desktop".to_string(),
        launch_args: vec![],
        icon_path: None,
        package_id: Some("gemini-desktop".to_string()),
    });

    let manager = AppLifecycleManager::new(Box::new(SharedSwitchingMock(mock.clone())));
    manager.launch_provider(ProviderId::ChatGPT).unwrap();

    // Configure launch failure for Gemini
    mock.launch_fail_provider
        .lock()
        .unwrap()
        .replace(ProviderId::Gemini);

    let res = manager.switch_provider(ProviderId::Gemini);
    assert!(
        matches!(res, Err(RuntimeError::SwitchFailed(msg)) if msg.contains("launch failure")),
        "Switch must report SwitchFailed on target launch error"
    );

    // Previous app (ChatGPT) was successfully stopped
    assert_eq!(
        *mock.stopped_providers.lock().unwrap(),
        vec![ProviderId::ChatGPT]
    );

    // Gemini is marked Error
    let gemini_state = manager.get_provider_state(ProviderId::Gemini).unwrap();
    assert_eq!(
        gemini_state.lifecycle_state,
        ApplicationLifecycleState::Error
    );
    assert!(gemini_state
        .error_message
        .unwrap()
        .contains("launch failure"));

    // ChatGPT remains stopped (Installed)
    let chatgpt_state = manager.get_provider_state(ProviderId::ChatGPT).unwrap();
    assert_eq!(
        chatgpt_state.lifecycle_state,
        ApplicationLifecycleState::Installed
    );
}

#[test]
fn test_milestone_5_switch_to_already_running_provider() {
    let mock = Arc::new(SwitchingMockRuntime::new());
    mock.register_app(InstalledApplication {
        provider_id: ProviderId::ChatGPT,
        display_name: "ChatGPT".to_string(),
        version: Some("1.0.7".to_string()),
        launch_type: LaunchType::Snap,
        executable_path: "/snap/bin/chatgpt-desktop".to_string(),
        launch_args: vec![],
        icon_path: None,
        package_id: Some("chatgpt-desktop".to_string()),
    });

    let manager = AppLifecycleManager::new(Box::new(SharedSwitchingMock(mock.clone())));
    manager.launch_provider(ProviderId::ChatGPT).unwrap();

    // Switching to already-running provider activates target and performs no unnecessary stop/start
    let res = manager
        .switch_provider(ProviderId::ChatGPT)
        .expect("Switch to running provider should succeed");
    assert_eq!(res.lifecycle_state, ApplicationLifecycleState::Running);
    assert_eq!(manager.get_active_provider(), Some(ProviderId::ChatGPT));

    assert_eq!(mock.stopped_providers.lock().unwrap().len(), 0);
    assert_eq!(mock.launched_providers.lock().unwrap().len(), 1);
}

#[test]
fn test_milestone_5_multi_instance_when_resource_saver_disabled() {
    let mock = Arc::new(SwitchingMockRuntime::new());
    mock.register_app(InstalledApplication {
        provider_id: ProviderId::ChatGPT,
        display_name: "ChatGPT".to_string(),
        version: Some("1.0.7".to_string()),
        launch_type: LaunchType::Snap,
        executable_path: "/snap/bin/chatgpt-desktop".to_string(),
        launch_args: vec![],
        icon_path: None,
        package_id: Some("chatgpt-desktop".to_string()),
    });
    mock.register_app(InstalledApplication {
        provider_id: ProviderId::Gemini,
        display_name: "Gemini".to_string(),
        version: Some("0.6.0".to_string()),
        launch_type: LaunchType::Snap,
        executable_path: "/snap/bin/gemini-desktop".to_string(),
        launch_args: vec![],
        icon_path: None,
        package_id: Some("gemini-desktop".to_string()),
    });

    let manager = AppLifecycleManager::new(Box::new(SharedSwitchingMock(mock.clone())));

    // Disable Resource Saver mode
    let mut settings = manager.get_runtime_settings();
    settings.resource_saver_mode = false;
    manager.update_runtime_settings(settings).unwrap();

    // Launch ChatGPT
    manager.launch_provider(ProviderId::ChatGPT).unwrap();

    // Switch to Gemini with Resource Saver mode OFF
    let switched = manager.switch_provider(ProviderId::Gemini).unwrap();
    assert_eq!(switched.lifecycle_state, ApplicationLifecycleState::Running);

    // ChatGPT was NOT stopped
    assert_eq!(mock.stopped_providers.lock().unwrap().len(), 0);

    // Both providers are currently running
    let chatgpt = manager.get_provider_state(ProviderId::ChatGPT).unwrap();
    let gemini = manager.get_provider_state(ProviderId::Gemini).unwrap();
    assert_eq!(chatgpt.lifecycle_state, ApplicationLifecycleState::Running);
    assert_eq!(gemini.lifecycle_state, ApplicationLifecycleState::Running);
}

#[test]
fn test_milestone_5_overlapping_switch_rejected_operation_in_progress() {
    let mock = Arc::new(SwitchingMockRuntime::new());
    mock.register_app(InstalledApplication {
        provider_id: ProviderId::ChatGPT,
        display_name: "ChatGPT".to_string(),
        version: Some("1.0.7".to_string()),
        launch_type: LaunchType::Snap,
        executable_path: "/snap/bin/chatgpt-desktop".to_string(),
        launch_args: vec![],
        icon_path: None,
        package_id: Some("chatgpt-desktop".to_string()),
    });
    mock.register_app(InstalledApplication {
        provider_id: ProviderId::Gemini,
        display_name: "Gemini".to_string(),
        version: Some("0.6.0".to_string()),
        launch_type: LaunchType::Snap,
        executable_path: "/snap/bin/gemini-desktop".to_string(),
        launch_args: vec![],
        icon_path: None,
        package_id: Some("gemini-desktop".to_string()),
    });
    mock.register_app(InstalledApplication {
        provider_id: ProviderId::Claude,
        display_name: "Claude".to_string(),
        version: Some("1.0.0".to_string()),
        launch_type: LaunchType::Snap,
        executable_path: "/snap/bin/claude-desktop".to_string(),
        launch_args: vec![],
        icon_path: None,
        package_id: Some("claude-desktop".to_string()),
    });

    let enter_barrier = Arc::new(Barrier::new(2));
    let exit_barrier = Arc::new(Barrier::new(2));
    mock.barrier_on_stop
        .lock()
        .unwrap()
        .replace((enter_barrier.clone(), exit_barrier.clone()));

    let manager = Arc::new(AppLifecycleManager::new(Box::new(SharedSwitchingMock(
        mock.clone(),
    ))));
    manager.launch_provider(ProviderId::ChatGPT).unwrap();

    let m1 = manager.clone();
    let handle = std::thread::spawn(move || m1.switch_provider(ProviderId::Gemini));

    // Wait until thread 1 enters stop_process and is holding the is_switching lock
    enter_barrier.wait();

    // Now attempt a concurrent switch from another thread while thread 1 is guaranteed paused inside stop_process
    let concurrent_res = manager.switch_provider(ProviderId::Claude);
    assert!(
        matches!(concurrent_res, Err(RuntimeError::OperationInProgress(_))),
        "Concurrent switch must be immediately rejected with OperationInProgress"
    );

    // Release thread 1 to complete its switch
    exit_barrier.wait();

    // Thread 1 completes successfully
    let t1_res = handle.join().expect("Thread 1 must join cleanly");
    assert!(t1_res.is_ok(), "Thread 1 switch should succeed");
}

#[test]
fn test_milestone_5_1_enforced_mode_chatgpt_to_gemini() {
    let mock = Arc::new(SwitchingMockRuntime::new());
    mock.register_app(InstalledApplication {
        provider_id: ProviderId::ChatGPT,
        display_name: "ChatGPT".to_string(),
        version: Some("1.0.7".to_string()),
        launch_type: LaunchType::Snap,
        executable_path: "/snap/bin/chatgpt-desktop".to_string(),
        launch_args: vec![],
        icon_path: None,
        package_id: Some("chatgpt-desktop".to_string()),
    });
    mock.register_app(InstalledApplication {
        provider_id: ProviderId::Gemini,
        display_name: "Gemini".to_string(),
        version: Some("0.6.0".to_string()),
        launch_type: LaunchType::Snap,
        executable_path: "/snap/bin/gemini-desktop".to_string(),
        launch_args: vec![],
        icon_path: None,
        package_id: Some("gemini-desktop".to_string()),
    });

    let manager = AppLifecycleManager::new(Box::new(SharedSwitchingMock(mock.clone())));
    manager.launch_provider(ProviderId::ChatGPT).unwrap();

    let switched = manager.switch_provider(ProviderId::Gemini).unwrap();
    assert_eq!(switched.lifecycle_state, ApplicationLifecycleState::Running);

    let chatgpt = manager.get_provider_state(ProviderId::ChatGPT).unwrap();
    let gemini = manager.get_provider_state(ProviderId::Gemini).unwrap();
    assert_eq!(gemini.lifecycle_state, ApplicationLifecycleState::Running);
    assert_eq!(
        chatgpt.lifecycle_state,
        ApplicationLifecycleState::Installed
    );
    assert!(chatgpt.process.is_none());
}

#[test]
fn test_milestone_5_1_enforced_mode_gemini_to_chatgpt() {
    let mock = Arc::new(SwitchingMockRuntime::new());
    mock.register_app(InstalledApplication {
        provider_id: ProviderId::ChatGPT,
        display_name: "ChatGPT".to_string(),
        version: Some("1.0.7".to_string()),
        launch_type: LaunchType::Snap,
        executable_path: "/snap/bin/chatgpt-desktop".to_string(),
        launch_args: vec![],
        icon_path: None,
        package_id: Some("chatgpt-desktop".to_string()),
    });
    mock.register_app(InstalledApplication {
        provider_id: ProviderId::Gemini,
        display_name: "Gemini".to_string(),
        version: Some("0.6.0".to_string()),
        launch_type: LaunchType::Snap,
        executable_path: "/snap/bin/gemini-desktop".to_string(),
        launch_args: vec![],
        icon_path: None,
        package_id: Some("gemini-desktop".to_string()),
    });

    let manager = AppLifecycleManager::new(Box::new(SharedSwitchingMock(mock.clone())));
    manager.launch_provider(ProviderId::Gemini).unwrap();

    let switched = manager.switch_provider(ProviderId::ChatGPT).unwrap();
    assert_eq!(switched.lifecycle_state, ApplicationLifecycleState::Running);

    let chatgpt = manager.get_provider_state(ProviderId::ChatGPT).unwrap();
    let gemini = manager.get_provider_state(ProviderId::Gemini).unwrap();
    assert_eq!(chatgpt.lifecycle_state, ApplicationLifecycleState::Running);
    assert_eq!(gemini.lifecycle_state, ApplicationLifecycleState::Installed);
    assert!(gemini.process.is_none());
}

#[test]
fn test_milestone_5_1_launching_gemini_while_chatgpt_running_enforces_shutdown_of_chatgpt() {
    let mock = Arc::new(SwitchingMockRuntime::new());
    mock.register_app(InstalledApplication {
        provider_id: ProviderId::ChatGPT,
        display_name: "ChatGPT".to_string(),
        version: Some("1.0.7".to_string()),
        launch_type: LaunchType::Snap,
        executable_path: "/snap/bin/chatgpt-desktop".to_string(),
        launch_args: vec![],
        icon_path: None,
        package_id: Some("chatgpt-desktop".to_string()),
    });
    mock.register_app(InstalledApplication {
        provider_id: ProviderId::Gemini,
        display_name: "Gemini".to_string(),
        version: Some("0.6.0".to_string()),
        launch_type: LaunchType::Snap,
        executable_path: "/snap/bin/gemini-desktop".to_string(),
        launch_args: vec![],
        icon_path: None,
        package_id: Some("gemini-desktop".to_string()),
    });

    let manager = AppLifecycleManager::new(Box::new(SharedSwitchingMock(mock.clone())));

    // 1. Launch ChatGPT
    let launch1 = manager.launch_provider(ProviderId::ChatGPT).unwrap();
    assert_eq!(launch1.status, LaunchStatus::Running);

    // 2. In Enforced mode, invoke ordinary launch_provider for Gemini
    let launch2 = manager.launch_provider(ProviderId::Gemini).unwrap();
    assert_eq!(launch2.status, LaunchStatus::Running);

    // 3. Verify that ChatGPT was stopped and ONLY Gemini is running
    assert_eq!(
        *mock.stopped_providers.lock().unwrap(),
        vec![ProviderId::ChatGPT]
    );

    let chatgpt = manager.get_provider_state(ProviderId::ChatGPT).unwrap();
    let gemini = manager.get_provider_state(ProviderId::Gemini).unwrap();
    assert_eq!(
        gemini.lifecycle_state,
        ApplicationLifecycleState::Running,
        "Gemini must be Running"
    );
    assert_eq!(
        chatgpt.lifecycle_state,
        ApplicationLifecycleState::Installed,
        "ChatGPT must be stopped (Installed)"
    );
    assert!(chatgpt.process.is_none(), "ChatGPT process must be cleared");
}

#[test]
fn test_milestone_5_1_launch_aborts_if_stopping_previous_provider_fails() {
    let mock = Arc::new(SwitchingMockRuntime::new());
    mock.register_app(InstalledApplication {
        provider_id: ProviderId::ChatGPT,
        display_name: "ChatGPT".to_string(),
        version: Some("1.0.7".to_string()),
        launch_type: LaunchType::Snap,
        executable_path: "/snap/bin/chatgpt-desktop".to_string(),
        launch_args: vec![],
        icon_path: None,
        package_id: Some("chatgpt-desktop".to_string()),
    });
    mock.register_app(InstalledApplication {
        provider_id: ProviderId::Gemini,
        display_name: "Gemini".to_string(),
        version: Some("0.6.0".to_string()),
        launch_type: LaunchType::Snap,
        executable_path: "/snap/bin/gemini-desktop".to_string(),
        launch_args: vec![],
        icon_path: None,
        package_id: Some("gemini-desktop".to_string()),
    });

    let manager = AppLifecycleManager::new(Box::new(SharedSwitchingMock(mock.clone())));
    manager.launch_provider(ProviderId::ChatGPT).unwrap();

    // Configure stop failure for ChatGPT
    mock.stop_fail_provider
        .lock()
        .unwrap()
        .replace(ProviderId::ChatGPT);

    // Launching Gemini must abort because stopping ChatGPT failed
    let launch_res = manager.launch_provider(ProviderId::Gemini);
    assert!(
        launch_res.is_err(),
        "Launch must fail if stopping previous provider fails"
    );

    // Gemini was NEVER launched
    assert_eq!(
        *mock.launched_providers.lock().unwrap(),
        vec![ProviderId::ChatGPT]
    );

    // Gemini state remains Installed, not Running
    let gemini_state = manager.get_provider_state(ProviderId::Gemini).unwrap();
    assert_eq!(
        gemini_state.lifecycle_state,
        ApplicationLifecycleState::Installed
    );
}

#[test]
fn test_milestone_5_1_advisory_mode_permits_both_providers_via_launch() {
    let mock = Arc::new(SwitchingMockRuntime::new());
    mock.register_app(InstalledApplication {
        provider_id: ProviderId::ChatGPT,
        display_name: "ChatGPT".to_string(),
        version: Some("1.0.7".to_string()),
        launch_type: LaunchType::Snap,
        executable_path: "/snap/bin/chatgpt-desktop".to_string(),
        launch_args: vec![],
        icon_path: None,
        package_id: Some("chatgpt-desktop".to_string()),
    });
    mock.register_app(InstalledApplication {
        provider_id: ProviderId::Gemini,
        display_name: "Gemini".to_string(),
        version: Some("0.6.0".to_string()),
        launch_type: LaunchType::Snap,
        executable_path: "/snap/bin/gemini-desktop".to_string(),
        launch_args: vec![],
        icon_path: None,
        package_id: Some("gemini-desktop".to_string()),
    });

    let manager = AppLifecycleManager::new(Box::new(SharedSwitchingMock(mock.clone())));

    // Disable Resource Saver mode (Advisory Only)
    let mut settings = manager.get_runtime_settings();
    settings.resource_saver_mode = false;
    manager.update_runtime_settings(settings).unwrap();

    // Launch ChatGPT
    manager.launch_provider(ProviderId::ChatGPT).unwrap();

    // Launch Gemini
    manager.launch_provider(ProviderId::Gemini).unwrap();

    // Both should be Running and zero stopped providers
    assert_eq!(mock.stopped_providers.lock().unwrap().len(), 0);

    let chatgpt = manager.get_provider_state(ProviderId::ChatGPT).unwrap();
    let gemini = manager.get_provider_state(ProviderId::Gemini).unwrap();
    assert_eq!(chatgpt.lifecycle_state, ApplicationLifecycleState::Running);
    assert_eq!(gemini.lifecycle_state, ApplicationLifecycleState::Running);
}

#[test]
fn test_milestone_5_1_launch_already_running_target_does_not_relaunch() {
    let mock = Arc::new(SwitchingMockRuntime::new());
    mock.register_app(InstalledApplication {
        provider_id: ProviderId::ChatGPT,
        display_name: "ChatGPT".to_string(),
        version: Some("1.0.7".to_string()),
        launch_type: LaunchType::Snap,
        executable_path: "/snap/bin/chatgpt-desktop".to_string(),
        launch_args: vec![],
        icon_path: None,
        package_id: Some("chatgpt-desktop".to_string()),
    });

    let manager = AppLifecycleManager::new(Box::new(SharedSwitchingMock(mock.clone())));
    let res1 = manager.launch_provider(ProviderId::ChatGPT).unwrap();
    assert_eq!(res1.status, LaunchStatus::Running);

    // Call launch_provider again on the running app
    let res2 = manager.launch_provider(ProviderId::ChatGPT).unwrap();
    assert_eq!(res2.status, LaunchStatus::AlreadyRunning);

    // Spawning should only have happened once
    assert_eq!(mock.launched_providers.lock().unwrap().len(), 1);
}

// ============================================================================
// Windows Runtime & Platform Unit Tests
// ============================================================================

use crate::domain::{
    discovery::ProviderDiscoveryResult, provider::ProviderDefinition, resource::SystemMemory,
};
use crate::runtime::windows::{is_generic_windows_keyword, WindowsProcessLauncher};

struct TempTestDir {
    path: std::path::PathBuf,
}

impl TempTestDir {
    fn new(prefix: &str) -> Self {
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("ai_hub_{prefix}_{}_{}", std::process::id(), id));
        std::fs::create_dir_all(&dir).expect("create temp test dir");
        Self { path: dir }
    }

    fn path(&self) -> &std::path::Path {
        &self.path
    }
}

impl Drop for TempTestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

#[derive(Debug)]
struct MockWindowsProcessLauncher {
    spawn_result: Mutex<Result<u32, RuntimeError>>,
    running_pids: Mutex<HashSet<u32>>,
    creation_times: Mutex<HashMap<u32, u64>>,
    image_paths: Mutex<HashMap<u32, String>>,
    child_processes: Mutex<HashMap<u32, u32>>,
    main_processes: Mutex<HashMap<String, u32>>,
    helper_pids: Mutex<HashSet<u32>>,
    cmdlines: Mutex<HashMap<u32, String>>,
    close_messages: Mutex<Vec<u32>>,
    terminated_pids: Mutex<Vec<u32>>,
    memory_res: Mutex<Result<SystemMemory, RuntimeError>>,
    discovery_results: Mutex<Vec<ProviderDiscoveryResult>>,
    ignore_close_for_pids: Mutex<HashSet<u32>>,
    transient_misses: Mutex<HashMap<u32, u32>>,
    window_visibility: Mutex<HashMap<u32, bool>>,
    inaccessible_metadata_pids: Mutex<HashSet<u32>>,
    refuse_terminate_for_pids: Mutex<HashSet<u32>>,
}

impl MockWindowsProcessLauncher {
    fn new(pid: u32, is_running: bool, creation_ticks: u64) -> Self {
        let mut pids = HashSet::new();
        let mut times = HashMap::new();
        let mut images = HashMap::new();
        if is_running {
            pids.insert(pid);
        }
        times.insert(pid, creation_ticks);
        images.insert(pid, "C:\\Program Files\\ChatGPT\\ChatGPT.exe".to_string());

        Self {
            spawn_result: Mutex::new(Ok(pid)),
            running_pids: Mutex::new(pids),
            creation_times: Mutex::new(times),
            image_paths: Mutex::new(images),
            child_processes: Mutex::new(HashMap::new()),
            main_processes: Mutex::new(HashMap::new()),
            helper_pids: Mutex::new(HashSet::new()),
            cmdlines: Mutex::new(HashMap::new()),
            close_messages: Mutex::new(Vec::new()),
            terminated_pids: Mutex::new(Vec::new()),
            memory_res: Mutex::new(Ok(SystemMemory {
                total_bytes: 8 * 1024 * 1024 * 1024,
                available_bytes: 4 * 1024 * 1024 * 1024,
                used_bytes: 4 * 1024 * 1024 * 1024,
                used_percentage: 50,
                swap_total_bytes: 4 * 1024 * 1024 * 1024,
                swap_free_bytes: 2 * 1024 * 1024 * 1024,
                swap_used_bytes: 2 * 1024 * 1024 * 1024,
            })),
            discovery_results: Mutex::new(Vec::new()),
            ignore_close_for_pids: Mutex::new(HashSet::new()),
            transient_misses: Mutex::new(HashMap::new()),
            window_visibility: Mutex::new(HashMap::new()),
            inaccessible_metadata_pids: Mutex::new(HashSet::new()),
            refuse_terminate_for_pids: Mutex::new(HashSet::new()),
        }
    }

    fn set_refuse_terminate(&self, pid: u32, refuse: bool) {
        let mut set = self.refuse_terminate_for_pids.lock().unwrap();
        if refuse {
            set.insert(pid);
        } else {
            set.remove(&pid);
        }
    }

    fn set_window_visible(&self, pid: u32, visible: bool) {
        self.window_visibility.lock().unwrap().insert(pid, visible);
    }

    fn add_child(&self, parent: u32, child: u32, child_ticks: u64, child_img: &str) {
        self.child_processes.lock().unwrap().insert(parent, child);
        self.running_pids.lock().unwrap().insert(child);
        self.creation_times
            .lock()
            .unwrap()
            .insert(child, child_ticks);
        self.image_paths
            .lock()
            .unwrap()
            .insert(child, child_img.to_string());
    }

    fn add_helper(&self, parent: u32, helper: u32, helper_ticks: u64, helper_img: &str) {
        self.child_processes.lock().unwrap().insert(parent, helper);
        self.running_pids.lock().unwrap().insert(helper);
        self.helper_pids.lock().unwrap().insert(helper);
        self.creation_times
            .lock()
            .unwrap()
            .insert(helper, helper_ticks);
        self.image_paths
            .lock()
            .unwrap()
            .insert(helper, helper_img.to_string());
    }

    #[allow(dead_code)]
    fn add_helper_with_cmdline(
        &self,
        parent: u32,
        helper: u32,
        helper_ticks: u64,
        helper_img: &str,
        cmdline: &str,
    ) {
        self.add_helper(parent, helper, helper_ticks, helper_img);
        self.cmdlines
            .lock()
            .unwrap()
            .insert(helper, cmdline.to_string());
    }

    #[allow(dead_code)]
    fn set_main_process(&self, candidate: &str, pid: u32) {
        self.main_processes
            .lock()
            .unwrap()
            .insert(candidate.to_lowercase(), pid);
    }

    fn set_ignore_close(&self, pid: u32, ignore: bool) {
        let mut set = self.ignore_close_for_pids.lock().unwrap();
        if ignore {
            set.insert(pid);
        } else {
            set.remove(&pid);
        }
    }

    fn set_transient_misses(&self, pid: u32, count: u32) {
        self.transient_misses.lock().unwrap().insert(pid, count);
    }
}

impl WindowsProcessLauncher for MockWindowsProcessLauncher {
    fn get_process_command_line(&self, pid: u32) -> Result<String, RuntimeError> {
        let cmd = self
            .cmdlines
            .lock()
            .unwrap()
            .get(&pid)
            .cloned()
            .unwrap_or_default();
        Ok(cmd)
    }

    fn is_helper_process(&self, pid: u32) -> bool {
        if self.helper_pids.lock().unwrap().contains(&pid) {
            return true;
        }

        if let Some(path) = self.image_paths.lock().unwrap().get(&pid) {
            let clean = path.strip_prefix(r"\\?\").unwrap_or(path);
            let file_name = WindowsRuntime::windows_file_name(clean)
                .map(|s| s.to_lowercase())
                .unwrap_or_default();
            if file_name.contains("crashpad")
                || file_name.contains("helper")
                || file_name.contains("renderer")
                || file_name.contains("gpu")
                || file_name == "crashpad_handler.exe"
                || file_name == "chrome_crashpad_handler.exe"
                || file_name == "elevated_helper.exe"
            {
                return true;
            }
        }

        if let Some(cmdline) = self.cmdlines.lock().unwrap().get(&pid) {
            let cmd_lower = cmdline.to_lowercase();
            if cmd_lower.contains("--type=")
                || cmd_lower.contains("-type=")
                || cmd_lower.contains("/type=")
                || cmd_lower.contains("--crashpad")
                || cmd_lower.contains("-crashpad")
                || cmd_lower.contains("/crashpad")
                || cmd_lower.contains("--crashpad-handler")
                || cmd_lower.contains("--crash-reporter")
                || cmd_lower.contains("--gpu-preferences")
                || cmd_lower.contains("--service-sandbox-type")
                || cmd_lower.contains("--utility-sub-type")
                || cmd_lower.contains("--renderer-client-id")
                || cmd_lower.contains("--enable-crashpad")
            {
                return true;
            }
        }

        false
    }

    fn find_child_process(
        &self,
        parent_pid: u32,
        _candidate_names: &[String],
    ) -> Result<Option<u32>, RuntimeError> {
        if let Some(&child) = self.child_processes.lock().unwrap().get(&parent_pid) {
            if self.is_helper_process(child) {
                return Ok(None);
            }
            return Ok(Some(child));
        }
        Ok(None)
    }

    fn find_candidate_processes(
        &self,
        candidate_names: &[String],
    ) -> Result<Vec<u32>, RuntimeError> {
        let mut result = Vec::new();
        let mains = self.main_processes.lock().unwrap();
        for cand in candidate_names {
            if let Some(&pid) = mains.get(&cand.to_lowercase()) {
                if self.is_running(pid, None) && !result.contains(&pid) {
                    result.push(pid);
                }
            }
        }

        let images: Vec<(u32, String)> = self
            .image_paths
            .lock()
            .unwrap()
            .iter()
            .map(|(&k, v)| (k, v.clone()))
            .collect();
        let running: Vec<u32> = self.running_pids.lock().unwrap().iter().copied().collect();
        let lower_candidates: Vec<String> =
            candidate_names.iter().map(|c| c.to_lowercase()).collect();

        let child_pids: Vec<u32> = self
            .child_processes
            .lock()
            .unwrap()
            .values()
            .copied()
            .collect();

        let mut matching_pids = Vec::new();
        for (pid, img) in images {
            if running.contains(&pid) && !child_pids.contains(&pid) && !self.is_helper_process(pid)
            {
                let clean = img.strip_prefix(r"\\?\").unwrap_or(&img);
                let img_file = WindowsRuntime::windows_file_name(clean)
                    .map(|n| n.to_lowercase())
                    .unwrap_or_default();
                if lower_candidates.iter().any(|c| img_file == *c) && !result.contains(&pid) {
                    matching_pids.push(pid);
                }
            }
        }

        matching_pids.sort_by_key(|&p| self.get_process_creation_time(p).unwrap_or(u64::MAX));
        result.extend(matching_pids);
        Ok(result)
    }

    fn find_main_process(&self, candidate_names: &[String]) -> Result<Option<u32>, RuntimeError> {
        let pids = self.find_candidate_processes(candidate_names)?;
        Ok(pids.into_iter().next())
    }
    fn spawn(&self, _executable: &str, _args: &[String]) -> Result<u32, RuntimeError> {
        self.spawn_result.lock().unwrap().clone()
    }

    fn get_process_creation_time(&self, pid: u32) -> Result<u64, RuntimeError> {
        self.creation_times
            .lock()
            .unwrap()
            .get(&pid)
            .copied()
            .ok_or_else(|| RuntimeError::ProcessVerificationFailed(format!("PID {pid} not found")))
    }

    fn is_running(&self, pid: u32, recorded_creation_time: Option<u64>) -> bool {
        {
            let mut misses = self.transient_misses.lock().unwrap();
            if let Some(count) = misses.get_mut(&pid) {
                if *count > 0 {
                    *count -= 1;
                    return false;
                }
            }
        }

        let running = self.running_pids.lock().unwrap().contains(&pid);
        if !running {
            return false;
        }
        if let Some(recorded_ticks) = recorded_creation_time {
            let times = self.creation_times.lock().unwrap();
            times.get(&pid).copied() == Some(recorded_ticks)
        } else {
            true
        }
    }

    fn get_process_image_path(&self, pid: u32) -> Result<String, RuntimeError> {
        if self
            .inaccessible_metadata_pids
            .lock()
            .unwrap()
            .contains(&pid)
        {
            return Err(RuntimeError::ProcessVerificationFailed(format!(
                "Access is denied querying image path for PID {}",
                pid
            )));
        }
        self.image_paths
            .lock()
            .unwrap()
            .get(&pid)
            .cloned()
            .ok_or_else(|| {
                RuntimeError::ProcessVerificationFailed(format!("PID {pid} image not found"))
            })
    }

    fn send_close_message(&self, pid: u32) -> Result<bool, RuntimeError> {
        self.close_messages.lock().unwrap().push(pid);
        let ignores = self.ignore_close_for_pids.lock().unwrap().contains(&pid);
        if !ignores {
            self.running_pids.lock().unwrap().remove(&pid);
        }
        Ok(true)
    }

    fn terminate_process(&self, pid: u32) -> Result<(), RuntimeError> {
        if self
            .refuse_terminate_for_pids
            .lock()
            .unwrap()
            .contains(&pid)
        {
            return Err(RuntimeError::ShutdownFailed(format!(
                "Unable to open process PID {pid} with PROCESS_TERMINATE rights (Windows error 5)"
            )));
        }
        self.terminated_pids.lock().unwrap().push(pid);
        self.running_pids.lock().unwrap().remove(&pid);
        Ok(())
    }

    fn query_memory(&self) -> Result<SystemMemory, RuntimeError> {
        self.memory_res.lock().unwrap().clone()
    }

    fn scan_installed_applications(
        &self,
        _providers: &[ProviderDefinition],
    ) -> Vec<ProviderDiscoveryResult> {
        self.discovery_results.lock().unwrap().clone()
    }

    fn cache_process_image_path(&self, pid: u32, path: &str) {
        self.image_paths
            .lock()
            .unwrap()
            .insert(pid, path.to_string());
    }

    fn find_process_fleet(
        &self,
        main_pid: u32,
        _main_creation_ticks: Option<u64>,
    ) -> Result<Vec<u32>, RuntimeError> {
        let mut fleet = Vec::new();
        let mut queue = vec![main_pid];
        let children = self.child_processes.lock().unwrap();
        while let Some(parent) = queue.pop() {
            for (&p, &c) in children.iter() {
                if p == parent && !fleet.contains(&c) {
                    fleet.push(c);
                    queue.push(c);
                }
            }
        }

        // Directory-rooted companion discovery:
        let main_img_opt = self.image_paths.lock().unwrap().get(&main_pid).cloned();
        if let Some(main_img) = main_img_opt {
            let clean = main_img.strip_prefix(r"\\?\").unwrap_or(&main_img);
            if let Some(app_root) =
                WindowsRuntime::get_application_root_dir(std::path::Path::new(clean))
            {
                let images = self.image_paths.lock().unwrap().clone();
                let running = self.running_pids.lock().unwrap().clone();
                for (pid, img) in images {
                    if pid != main_pid && running.contains(&pid) && !fleet.contains(&pid) {
                        let clean_child = img.strip_prefix(r"\\?\").unwrap_or(&img);
                        if WindowsRuntime::is_path_in_directory(
                            std::path::Path::new(clean_child),
                            &app_root,
                        ) {
                            fleet.push(pid);
                        }
                    }
                }
            }
        }

        Ok(fleet)
    }

    fn is_window_visible(&self, pid: u32) -> bool {
        self.window_visibility
            .lock()
            .unwrap()
            .get(&pid)
            .copied()
            .unwrap_or(true)
    }
}

#[derive(Debug)]
struct StubbornWindowsLauncher(MockWindowsProcessLauncher);

impl WindowsProcessLauncher for StubbornWindowsLauncher {
    fn spawn(&self, e: &str, a: &[String]) -> Result<u32, RuntimeError> {
        self.0.spawn(e, a)
    }
    fn get_process_creation_time(&self, p: u32) -> Result<u64, RuntimeError> {
        self.0.get_process_creation_time(p)
    }
    fn is_running(&self, _p: u32, _t: Option<u64>) -> bool {
        true // Refuses to exit
    }
    fn get_process_image_path(&self, p: u32) -> Result<String, RuntimeError> {
        self.0.get_process_image_path(p)
    }
    fn send_close_message(&self, p: u32) -> Result<bool, RuntimeError> {
        self.0.close_messages.lock().unwrap().push(p);
        Ok(true)
    }
    fn terminate_process(&self, p: u32) -> Result<(), RuntimeError> {
        self.0.terminate_process(p)
    }
    fn query_memory(&self) -> Result<SystemMemory, RuntimeError> {
        self.0.query_memory()
    }
    fn scan_installed_applications(
        &self,
        p: &[ProviderDefinition],
    ) -> Vec<ProviderDiscoveryResult> {
        self.0.scan_installed_applications(p)
    }
    fn find_process_fleet(&self, p: u32, t: Option<u64>) -> Result<Vec<u32>, RuntimeError> {
        self.0.find_process_fleet(p, t)
    }
    fn is_window_visible(&self, p: u32) -> bool {
        self.0.is_window_visible(p)
    }
}

#[test]
fn test_windows_runtime_launch_security_validations() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(1234, true, 1000));
    let runtime = WindowsRuntime::with_launcher(mock);

    // Relative path rejected
    let rel_app = InstalledApplication {
        provider_id: ProviderId::ChatGPT,
        display_name: "ChatGPT".to_string(),
        version: None,
        launch_type: LaunchType::WindowsApp,
        executable_path: "chatgpt.exe".to_string(),
        launch_args: vec![],
        icon_path: None,
        package_id: None,
    };
    assert!(matches!(
        runtime.launch_application(&rel_app),
        Err(RuntimeError::InvalidLaunchTarget(_))
    ));

    // Metacharacters rejected
    for bad_char in [";", "|", "&", "`", "^"] {
        let bad_app = InstalledApplication {
            provider_id: ProviderId::ChatGPT,
            display_name: "ChatGPT".to_string(),
            version: None,
            launch_type: LaunchType::WindowsApp,
            executable_path: format!("C:\\app.exe{bad_char}calc.exe"),
            launch_args: vec![],
            icon_path: None,
            package_id: None,
        };
        assert!(matches!(
            runtime.launch_application(&bad_app),
            Err(RuntimeError::InvalidLaunchTarget(_))
        ));
    }
}

#[test]
#[cfg(target_os = "windows")]
fn test_windows_runtime_launch_nonexistent_executable_rejected() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(1234, true, 1000));
    let runtime = WindowsRuntime::with_launcher(mock);

    let app = InstalledApplication {
        provider_id: ProviderId::ChatGPT,
        display_name: "ChatGPT".to_string(),
        version: None,
        launch_type: LaunchType::WindowsApp,
        executable_path: "C:\\nonexistent\\path\\to\\app.exe".to_string(),
        launch_args: vec![],
        icon_path: None,
        package_id: None,
    };
    assert!(matches!(
        runtime.launch_application(&app),
        Err(RuntimeError::LaunchFailed(_))
    ));
}

#[test]
fn test_windows_runtime_graceful_stop_success() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(5555, true, 200000));
    let runtime = WindowsRuntime::with_launcher(mock.clone());

    let proc = ProcessIdentity {
        pid: 5555,
        process_name: "ChatGPT.exe".to_string(),
        start_time_ms: Some(1000),
        start_time_ticks: Some(200000),
        executable_path: Some("C:\\Program Files\\ChatGPT\\ChatGPT.exe".to_string()),
        ownership: ProcessOwnership::StartedByAIHub,
    };

    let ok = runtime.stop_process(&proc, 5, false).unwrap();
    assert!(ok);
    assert_eq!(*mock.close_messages.lock().unwrap(), vec![5555]);
    assert_eq!(mock.terminated_pids.lock().unwrap().len(), 0);
}

#[test]
fn test_windows_runtime_pid_reuse_detected_by_creation_ticks() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(5555, true, 200000));
    let runtime = WindowsRuntime::with_launcher(mock.clone());

    let registry = ProviderRegistry::new();
    let p = registry.get(ProviderId::ChatGPT).unwrap();

    let proc_reused = ProcessIdentity {
        pid: 5555,
        process_name: "ChatGPT.exe".to_string(),
        start_time_ms: Some(1000),
        start_time_ticks: Some(199999), // Mismatched ticks!
        executable_path: Some("C:\\Program Files\\ChatGPT\\ChatGPT.exe".to_string()),
        ownership: ProcessOwnership::StartedByAIHub,
    };

    assert!(!runtime.is_process_running(&proc_reused).unwrap());
    let val_res = runtime.validate_process(&proc_reused, p);
    assert!(matches!(
        val_res,
        Err(RuntimeError::ProcessVerificationFailed(_))
    ));
}

#[test]
fn test_windows_runtime_validate_process_image_matching() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(7777, true, 300000));
    mock.image_paths
        .lock()
        .unwrap()
        .insert(7777, "C:\\Windows\\System32\\notepad.exe".to_string());
    let runtime = WindowsRuntime::with_launcher(mock);

    let registry = ProviderRegistry::new();
    let p = registry.get(ProviderId::ChatGPT).unwrap();

    let proc = ProcessIdentity {
        pid: 7777,
        process_name: "notepad.exe".to_string(),
        start_time_ms: Some(1000),
        start_time_ticks: Some(300000),
        executable_path: Some("C:\\Program Files\\ChatGPT\\ChatGPT.exe".to_string()),
        ownership: ProcessOwnership::StartedByAIHub,
    };

    let val_res = runtime.validate_process(&proc, p);
    assert!(matches!(
        val_res,
        Err(RuntimeError::ProcessVerificationFailed(_))
    ));
}

#[test]
fn test_windows_runtime_stop_uncooperative_times_out_when_force_disabled() {
    let inner = MockWindowsProcessLauncher::new(6666, true, 500000);
    let mock = Arc::new(StubbornWindowsLauncher(inner));
    let runtime = WindowsRuntime::with_launcher(mock.clone());

    let proc = ProcessIdentity {
        pid: 6666,
        process_name: "ChatGPT.exe".to_string(),
        start_time_ms: Some(1000),
        start_time_ticks: Some(500000),
        executable_path: Some("C:\\Program Files\\ChatGPT\\ChatGPT.exe".to_string()),
        ownership: ProcessOwnership::StartedByAIHub,
    };

    let stop_res = runtime.stop_process(&proc, 1, false);
    assert!(matches!(stop_res, Err(RuntimeError::ShutdownTimeout(_))));
    assert_eq!(mock.0.terminated_pids.lock().unwrap().len(), 0);
}

#[test]
fn test_windows_runtime_stop_force_termination_when_allowed() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(4444, true, 600000));
    let runtime = WindowsRuntime::with_launcher(mock.clone());

    let proc = ProcessIdentity {
        pid: 4444,
        process_name: "ChatGPT.exe".to_string(),
        start_time_ms: Some(1000),
        start_time_ticks: Some(600000),
        executable_path: Some("C:\\Program Files\\ChatGPT\\ChatGPT.exe".to_string()),
        ownership: ProcessOwnership::StartedByAIHub,
    };

    let stop_res = runtime.stop_process(&proc, 1, true).unwrap();
    assert!(stop_res);
}

#[test]
fn test_windows_runtime_memory_monitoring_and_pressure_flag() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(1111, false, 700000));
    *mock.memory_res.lock().unwrap() = Ok(SystemMemory {
        total_bytes: 4 * 1024 * 1024 * 1024,
        available_bytes: 400 * 1024 * 1024,
        used_bytes: 3696 * 1024 * 1024,
        used_percentage: 90,
        swap_total_bytes: 2 * 1024 * 1024 * 1024,
        swap_free_bytes: 1024 * 1024 * 1024,
        swap_used_bytes: 1024 * 1024 * 1024,
    });

    let runtime = WindowsRuntime::with_launcher(mock);
    let resources = runtime.get_system_resources().unwrap();

    assert!(resources.is_available);
    assert!(resources.memory_pressure_warning);
    assert!(resources
        .memory_pressure_message
        .unwrap()
        .contains("Resource Saver advisory"));
    assert_eq!(resources.system_memory.unwrap().used_percentage, 90);
}

#[test]
fn test_windows_generic_keyword_filter() {
    assert!(is_generic_windows_keyword("ai"));
    assert!(is_generic_windows_keyword("chat"));
    assert!(is_generic_windows_keyword("bot"));
    assert!(is_generic_windows_keyword("assistant"));
    assert!(is_generic_windows_keyword("desktop"));
    assert!(is_generic_windows_keyword("client"));

    assert!(!is_generic_windows_keyword("chatgpt"));
    assert!(!is_generic_windows_keyword("claude"));
    assert!(!is_generic_windows_keyword("perplexity"));
}

#[test]
fn test_create_default_runtime_selects_expected_platform() {
    use crate::runtime::create_default_runtime;

    let runtime = create_default_runtime();
    #[cfg(target_os = "windows")]
    assert_eq!(runtime.name(), "windows");
    #[cfg(target_os = "linux")]
    assert_eq!(runtime.name(), "linux");
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    assert_eq!(runtime.name(), "unsupported");
}

#[test]
fn test_unsupported_runtime_returns_clear_platform_not_supported_errors() {
    use crate::runtime::UnsupportedRuntime;

    let runtime = UnsupportedRuntime::new("freebsd");
    assert_eq!(runtime.name(), "unsupported");

    let registry = ProviderRegistry::new();
    let p = registry.get(ProviderId::ChatGPT).unwrap();

    let detect_err = runtime.detect_application(p).unwrap_err();
    assert!(
        matches!(detect_err, RuntimeError::PlatformNotSupported(ref msg) if msg.contains("freebsd")),
        "Expected PlatformNotSupported with freebsd, got: {detect_err:?}"
    );

    let disc_err = runtime.discover_all_applications(&[p.clone()]).unwrap_err();
    assert!(matches!(disc_err, RuntimeError::PlatformNotSupported(_)));

    let fake_app = InstalledApplication {
        provider_id: ProviderId::ChatGPT,
        display_name: "ChatGPT".to_string(),
        version: None,
        launch_type: LaunchType::WindowsApp,
        executable_path: "/usr/local/bin/chatgpt".to_string(),
        launch_args: vec![],
        icon_path: None,
        package_id: None,
    };
    let launch_err = runtime.launch_application(&fake_app).unwrap_err();
    assert!(matches!(launch_err, RuntimeError::PlatformNotSupported(_)));

    let fake_proc = ProcessIdentity::new(
        1234,
        "chatgpt".to_string(),
        Some(1000),
        ProcessOwnership::StartedByAIHub,
    );
    assert!(matches!(
        runtime.is_process_running(&fake_proc),
        Err(RuntimeError::PlatformNotSupported(_))
    ));
    assert!(matches!(
        runtime.validate_process(&fake_proc, p),
        Err(RuntimeError::PlatformNotSupported(_))
    ));
    assert!(matches!(
        runtime.stop_process(&fake_proc, 5, false),
        Err(RuntimeError::PlatformNotSupported(_))
    ));
    assert!(matches!(
        runtime.get_system_resources(),
        Err(RuntimeError::PlatformNotSupported(_))
    ));
}

#[test]
fn test_resource_snapshot_platform_field_serialization() {
    let snapshot = crate::domain::ResourceSnapshot {
        is_available: true,
        platform: Some("windows".to_string()),
        timestamp_ms: 12345678,
        ..Default::default()
    };

    let json = serde_json::to_string(&snapshot).unwrap();
    assert!(json.contains("\"platform\":\"windows\""));

    let deserialized: crate::domain::ResourceSnapshot = serde_json::from_str(&json).unwrap();
    assert_eq!(deserialized.platform, Some("windows".to_string()));

    // Backward compatibility: JSON without platform field deserializes to None
    let json_legacy = r#"{"is_available":true,"tracked_processes_count":0,"process_metrics":[],"memory_pressure_warning":false,"timestamp_ms":1234}"#;
    let legacy_deserialized: crate::domain::ResourceSnapshot =
        serde_json::from_str(json_legacy).unwrap();
    assert_eq!(legacy_deserialized.platform, None);
}

#[test]
fn test_windows_shortcut_executable_extraction_logic() {
    use crate::runtime::windows::OsWindowsLauncher;

    let fake_lnk_payload =
        b"\x4c\x00\x00\x00C:\\Program Files\\OpenAI\\ChatGPT\\ChatGPT.exe\x00\x00extra";
    let candidates = vec!["ChatGPT.exe".to_string(), "chatgpt.exe".to_string()];

    // Path does not exist on disk, so extract_executable_from_lnk must return None
    let res = OsWindowsLauncher::extract_executable_from_lnk(fake_lnk_payload, &candidates);
    assert!(res.is_none());
}

#[test]
#[cfg(target_os = "windows")]
fn test_windows_shortcut_odd_byte_aligned_utf16_extraction() {
    use crate::runtime::windows::OsWindowsLauncher;

    // Construct payload where UTF-16 LE starts at an ODD byte index (offset 1)
    let utf16_chars: Vec<u8> = "C:\\Windows\\notepad.exe"
        .encode_utf16()
        .flat_map(|u| u.to_le_bytes())
        .collect();

    let mut odd_aligned_payload = vec![0x99]; // 1 prefix byte => odd offset!
    odd_aligned_payload.extend_from_slice(&utf16_chars);
    odd_aligned_payload.push(0x00);

    let candidates = vec!["notepad.exe".to_string()];
    let res = OsWindowsLauncher::extract_executable_from_lnk(&odd_aligned_payload, &candidates);
    assert_eq!(res, Some("C:\\Windows\\notepad.exe".to_string()));
}

#[test]
fn test_claude_candidate_executables_include_msstore() {
    let registry = ProviderRegistry::new();
    let claude = registry.get(ProviderId::Claude).expect("Claude definition");
    assert!(
        claude
            .candidate_windows_executables
            .contains(&"claude-desktop-msstore.exe".to_string()),
        "Claude candidate_windows_executables must include claude-desktop-msstore.exe"
    );
    assert!(
        claude
            .candidate_windows_registry_keys
            .contains(&"AnthropicPBC.Claude".to_string()),
        "Claude candidate_windows_registry_keys must include AnthropicPBC.Claude"
    );
}

#[test]
fn test_kimi_candidate_executables_and_keys() {
    let registry = ProviderRegistry::new();
    let kimi = registry.get(ProviderId::Kimi).expect("Kimi definition");
    assert!(
        kimi.candidate_windows_executables
            .contains(&"kimi.exe".to_string()),
        "Kimi candidate_windows_executables must include kimi.exe"
    );
    assert!(
        kimi.candidate_windows_executables
            .contains(&"Kimi.exe".to_string()),
        "Kimi candidate_windows_executables must include Kimi.exe"
    );
    assert!(
        kimi.candidate_windows_registry_keys
            .contains(&"Moonshot AI".to_string()),
        "Kimi candidate_windows_registry_keys must include Moonshot AI"
    );
}

#[test]
#[cfg(target_os = "windows")]
fn test_claude_host_scan_discovery_confirmation() {
    use crate::runtime::windows::OsWindowsLauncher;
    use crate::runtime::WindowsProcessLauncher;

    let registry = ProviderRegistry::new();
    let providers = registry.list();

    // Deterministic filesystem scan verification simulating WindowsApps store installation
    let temp_root = TempTestDir::new("claude_discovery");
    let windows_apps = temp_root.path().join("Microsoft").join("WindowsApps");
    std::fs::create_dir_all(&windows_apps).expect("create mock WindowsApps dir");
    let mock_claude = windows_apps.join("claude-desktop-msstore.exe");
    std::fs::write(&mock_claude, b"MZ").expect("write mock Claude executable");

    let deterministic_results =
        OsWindowsLauncher::scan_directories(&providers, &[windows_apps], &[], false);
    let claude = deterministic_results
        .iter()
        .find(|r| r.provider_id == ProviderId::Claude)
        .expect("Claude discovery entry must exist");
    assert_eq!(claude.status, DiscoveryStatus::Confirmed);
    let path = claude.executable_path.as_ref().unwrap();
    assert!(
        path.ends_with("claude-desktop-msstore.exe")
            || path.ends_with("Claude.exe")
            || path.ends_with("claude.exe"),
        "Claude executable path should end with a known binary name, got: {path}"
    );

    // Also verify real host scan completes cleanly for all providers without failing on hosts where Claude is absent
    let launcher = OsWindowsLauncher::new();
    let host_results = launcher.scan_installed_applications(&providers);
    for p in &providers {
        assert!(
            host_results.iter().any(|r| r.provider_id == p.id),
            "Host scan must return an entry for provider {}",
            p.id.as_str()
        );
    }
    if let Some(host_claude) = host_results
        .iter()
        .find(|r| r.provider_id == ProviderId::Claude)
    {
        if host_claude.status == DiscoveryStatus::Confirmed {
            let host_path = host_claude.executable_path.as_ref().unwrap();
            assert!(
                host_path.ends_with("claude-desktop-msstore.exe")
                    || host_path.ends_with("Claude.exe")
                    || host_path.ends_with("claude.exe"),
                "Host Claude executable path should end with a known binary name, got: {host_path}"
            );
        }
    }
}

#[test]
fn test_bug_c_windows_launcher_delegates_to_child_process() {
    // Scenario: Gemini launched via bootstrap launcher (PID 1000) which spawns persistent main Gemini.exe (PID 2000)
    // and PID 1000 exits immediately.
    let mock = Arc::new(MockWindowsProcessLauncher::new(1000, false, 500)); // PID 1000 exited
    mock.add_child(
        1000,
        2000,
        600, // Created after parent
        "C:\\Users\\Mock\\AppData\\Local\\Google\\Gemini\\app-1.18.0\\Gemini.exe",
    );

    let temp_exe = std::env::temp_dir().join("mock_gemini_test_launcher.exe");
    std::fs::write(&temp_exe, b"MZ").expect("write temp mock exe");

    let runtime = WindowsRuntime::with_launcher(mock.clone());
    let app = InstalledApplication {
        provider_id: ProviderId::Gemini,
        display_name: "Gemini".to_string(),
        version: Some("1.18.0".to_string()),
        launch_type: crate::domain::provider::LaunchType::WindowsApp,
        executable_path: temp_exe.to_string_lossy().to_string(),
        launch_args: Vec::new(),
        icon_path: None,
        package_id: None,
    };

    let launch_res = runtime.launch_application(&app).expect("launch success");
    let _ = std::fs::remove_file(&temp_exe);

    assert_eq!(launch_res.status, LaunchStatus::Running);

    let proc = launch_res.process.expect("process tracked");
    assert_eq!(proc.pid, 2000, "Must adopt child PID 2000");
    assert_eq!(proc.ownership, ProcessOwnership::StartedByAIHub);
    assert_eq!(proc.start_time_ticks, Some(600));
}

#[test]
fn test_bug_c_reconcile_provider_states_adopts_child_and_marks_running() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(1000, false, 500));
    mock.add_child(
        1000,
        2000,
        600,
        "C:\\Program Files\\WindowsApps\\OpenAI.ChatGPT-Desktop_fake\\app\\ChatGPT Classic.exe",
    );

    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    // Seed manager state with launcher PID 1000
    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::ChatGPT).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Starting;
        managed.process = Some(ProcessIdentity {
            pid: 1000,
            process_name: "chatgpt-classic.exe".to_string(),
            start_time_ms: Some(1000),
            start_time_ticks: Some(500),
            executable_path: Some("C:\\Mock\\chatgpt-classic.exe".to_string()),
            ownership: ProcessOwnership::StartedByAIHub,
        });
    }

    // Call reconcile_provider_states - must discover child PID 2000 and transition to Running
    let reconciled = manager.reconcile_provider_states().expect("reconcile");
    let chatgpt = reconciled.get(&ProviderId::ChatGPT).unwrap();
    assert_eq!(
        chatgpt.lifecycle_state,
        ApplicationLifecycleState::Running,
        "ChatGPT must transition to Running after child process adoption"
    );
    let proc = chatgpt.process.as_ref().expect("child proc");
    assert_eq!(proc.pid, 2000);
    assert_eq!(proc.ownership, ProcessOwnership::StartedByAIHub);
}

#[test]
fn test_bug_c_stop_provider_terminates_adopted_child() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(1000, false, 500));
    mock.add_child(
        1000,
        2000,
        600,
        "C:\\Program Files\\WindowsApps\\OpenAI.ChatGPT-Desktop_fake\\app\\ChatGPT Classic.exe",
    );

    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::ChatGPT).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Running;
        managed.process = Some(ProcessIdentity {
            pid: 2000,
            process_name: "ChatGPT Classic.exe".to_string(),
            start_time_ms: Some(1000),
            start_time_ticks: Some(600),
            executable_path: Some(
                "C:\\Program Files\\WindowsApps\\OpenAI.ChatGPT-Desktop_fake\\app\\ChatGPT Classic.exe"
                    .to_string(),
            ),
            ownership: ProcessOwnership::StartedByAIHub,
        });
    }

    // Stop provider
    let stopped = manager
        .stop_provider(ProviderId::ChatGPT)
        .expect("stop provider");
    assert_eq!(
        stopped.lifecycle_state,
        ApplicationLifecycleState::Installed
    );
    assert_eq!(stopped.process, None);

    // Verify child PID 2000 received close message
    assert!(mock.close_messages.lock().unwrap().contains(&2000));
}

#[test]
fn test_bug_c_pid_reuse_creation_ticks_rejected_for_child() {
    // Child created BEFORE parent (impossible child / reused PID)
    let mock = Arc::new(MockWindowsProcessLauncher::new(1000, false, 500));
    mock.add_child(
        1000,
        2000,
        400, // EARLIER than parent ticks (500) -> PID reuse!
        "C:\\Users\\Mock\\AppData\\Local\\Google\\Gemini\\app-1.18.0\\Gemini.exe",
    );

    let runtime = WindowsRuntime::with_launcher(mock.clone());
    let parent_proc = ProcessIdentity {
        pid: 1000,
        process_name: "Gemini.exe".to_string(),
        start_time_ms: Some(1000),
        start_time_ticks: Some(500),
        executable_path: Some("C:\\Mock\\Gemini.exe".to_string()),
        ownership: ProcessOwnership::StartedByAIHub,
    };

    let registry = ProviderRegistry::new();
    let def = registry.get(ProviderId::Gemini).unwrap();

    let associated = runtime.find_associated_process(&parent_proc, def).unwrap();
    assert_eq!(
        associated, None,
        "PID reuse with older creation ticks must be rejected"
    );
}

#[test]
fn test_bug_c_unowned_process_cannot_be_associated() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(1000, false, 500));
    mock.add_child(
        1000,
        2000,
        600,
        "C:\\Users\\Mock\\AppData\\Local\\Google\\Gemini\\app-1.18.0\\Gemini.exe",
    );

    let runtime = WindowsRuntime::with_launcher(mock.clone());
    let parent_proc = ProcessIdentity {
        pid: 1000,
        process_name: "Gemini.exe".to_string(),
        start_time_ms: Some(1000),
        start_time_ticks: Some(500),
        executable_path: Some("C:\\Mock\\Gemini.exe".to_string()),
        ownership: ProcessOwnership::AlreadyRunningExternally, // NOT StartedByAIHub
    };

    let registry = ProviderRegistry::new();
    let def = registry.get(ProviderId::Gemini).unwrap();

    let associated = runtime.find_associated_process(&parent_proc, def).unwrap();
    assert_eq!(associated, None, "Unowned process must never be associated");
}

#[test]
fn test_bug_c_get_provider_state_adopts_child_and_marks_running() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(1000, false, 500));
    mock.add_child(
        1000,
        2000,
        600,
        "C:\\Program Files\\WindowsApps\\OpenAI.ChatGPT-Desktop_fake\\app\\ChatGPT Classic.exe",
    );

    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    // Seed manager state with launcher PID 1000
    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::ChatGPT).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Starting;
        managed.process = Some(ProcessIdentity {
            pid: 1000,
            process_name: "chatgpt-classic.exe".to_string(),
            start_time_ms: Some(1000),
            start_time_ticks: Some(500),
            executable_path: Some("C:\\Mock\\chatgpt-classic.exe".to_string()),
            ownership: ProcessOwnership::StartedByAIHub,
        });
    }

    // Call get_provider_state directly: must adopt child PID 2000 and return Running
    let state = manager
        .get_provider_state(ProviderId::ChatGPT)
        .expect("get_provider_state");
    assert_eq!(
        state.lifecycle_state,
        ApplicationLifecycleState::Running,
        "get_provider_state must transition to Running after child process adoption"
    );
    let proc = state.process.as_ref().expect("child proc");
    assert_eq!(proc.pid, 2000);
    assert_eq!(proc.ownership, ProcessOwnership::StartedByAIHub);
}

#[test]
fn test_bug_c_discover_provider_adopts_child_and_marks_running() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(1000, false, 500));
    mock.add_child(
        1000,
        2000,
        600,
        "C:\\Users\\Mock\\AppData\\Local\\Google\\Gemini\\app-1.18.0\\Gemini.exe",
    );

    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    // Seed manager state with launcher PID 1000
    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::Gemini).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Running;
        managed.process = Some(ProcessIdentity {
            pid: 1000,
            process_name: "Gemini.exe".to_string(),
            start_time_ms: Some(1000),
            start_time_ticks: Some(500),
            executable_path: Some("C:\\Mock\\Gemini.exe".to_string()),
            ownership: ProcessOwnership::StartedByAIHub,
        });
    }

    let _ = manager.discover_provider(ProviderId::Gemini);
    let state = manager
        .get_provider_state(ProviderId::Gemini)
        .expect("get state");
    assert_eq!(
        state.lifecycle_state,
        ApplicationLifecycleState::Running,
        "discover_provider must retain Running when delegated child is active"
    );
    let proc = state.process.as_ref().expect("child proc");
    assert_eq!(proc.pid, 2000);
}

#[test]
fn test_bug_c_launch_provider_when_delegated_child_running_reports_already_running() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(1000, false, 500));
    mock.add_child(
        1000,
        2000,
        600,
        "C:\\Program Files\\WindowsApps\\OpenAI.ChatGPT-Desktop_fake\\app\\ChatGPT Classic.exe",
    );

    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    // Seed manager state with launcher PID 1000
    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::ChatGPT).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Running;
        managed.process = Some(ProcessIdentity {
            pid: 1000,
            process_name: "chatgpt-classic.exe".to_string(),
            start_time_ms: Some(1000),
            start_time_ticks: Some(500),
            executable_path: Some("C:\\Mock\\chatgpt-classic.exe".to_string()),
            ownership: ProcessOwnership::StartedByAIHub,
        });
    }

    // Launch provider when child is running: must return AlreadyRunning with child PID
    let res = manager
        .launch_provider(ProviderId::ChatGPT)
        .expect("launch");
    assert_eq!(res.status, LaunchStatus::AlreadyRunning);
    assert_eq!(res.process.as_ref().unwrap().pid, 2000);
}

#[test]
fn test_bug_c_delegating_launcher_detection() {
    use std::path::Path;
    assert!(!WindowsRuntime::is_known_delegating_launcher(
        ProviderId::ChatGPT,
        Path::new("C:\\Users\\Mock\\AppData\\Local\\Microsoft\\WindowsApps\\chatgpt-classic.exe")
    ));
    assert!(!WindowsRuntime::is_known_delegating_launcher(
        ProviderId::ChatGPT,
        Path::new("C:\\Program Files\\ChatGPT\\ChatGPT.exe")
    ));
    assert!(WindowsRuntime::is_known_delegating_launcher(
        ProviderId::Gemini,
        Path::new("C:\\Users\\Mock\\AppData\\Local\\Google\\Gemini\\GeminiAppLauncher.exe")
    ));
    assert!(!WindowsRuntime::is_known_delegating_launcher(
        ProviderId::Claude,
        Path::new("C:\\Program Files\\Claude\\Claude.exe")
    ));
    assert!(!WindowsRuntime::is_known_delegating_launcher(
        ProviderId::Claude,
        Path::new(
            "C:\\Users\\Mock\\AppData\\Local\\Microsoft\\WindowsApps\\claude-desktop-msstore.exe"
        )
    ));
    assert!(!WindowsRuntime::is_known_delegating_launcher(
        ProviderId::Kimi,
        Path::new("C:\\Users\\Mock\\AppData\\Local\\Programs\\Kimi\\Kimi.exe")
    ));
    assert!(!WindowsRuntime::is_known_delegating_launcher(
        ProviderId::Perplexity,
        Path::new("C:\\Users\\Mock\\AppData\\Local\\Perplexity\\comet.exe")
    ));
}

#[test]
#[cfg(target_os = "windows")]
fn test_bug_c_host_chatgpt_and_gemini_discovery() {
    use crate::runtime::windows::OsWindowsLauncher;
    use crate::runtime::WindowsProcessLauncher;

    let registry = ProviderRegistry::new();
    let providers = registry.list();

    // Deterministic filesystem scan verification simulating installed ChatGPT and Gemini
    let temp_root = TempTestDir::new("chatgpt_gemini_discovery");
    let chatgpt_dir = temp_root.path().join("OpenAI").join("ChatGPT");
    let gemini_dir = temp_root.path().join("Google").join("Gemini");
    std::fs::create_dir_all(&chatgpt_dir).expect("create mock ChatGPT dir");
    std::fs::create_dir_all(&gemini_dir).expect("create mock Gemini dir");
    std::fs::write(chatgpt_dir.join("ChatGPT Classic.exe"), b"MZ").expect("write mock ChatGPT");
    std::fs::write(gemini_dir.join("GeminiAppLauncher.exe"), b"MZ").expect("write mock Gemini");

    let deterministic_results = OsWindowsLauncher::scan_directories(
        &providers,
        &[temp_root.path().to_path_buf()],
        &[],
        false,
    );
    let chatgpt = deterministic_results
        .iter()
        .find(|r| r.provider_id == ProviderId::ChatGPT)
        .expect("ChatGPT discovery entry must exist");
    assert_eq!(chatgpt.status, DiscoveryStatus::Confirmed);
    assert!(chatgpt.executable_path.is_some());

    let gemini = deterministic_results
        .iter()
        .find(|r| r.provider_id == ProviderId::Gemini)
        .expect("Gemini discovery entry must exist");
    assert_eq!(gemini.status, DiscoveryStatus::Confirmed);
    assert!(gemini.executable_path.is_some());

    // Also verify real host scan completes cleanly for all providers without failing on clean CI hosts
    let launcher = OsWindowsLauncher::new();
    let results = launcher.scan_installed_applications(&providers);
    for p in &providers {
        assert!(
            results.iter().any(|r| r.provider_id == p.id),
            "Host scan must return an entry for provider {}",
            p.id.as_str()
        );
    }
    for r in &results {
        println!(
            "FOUND: {:?} -> status={:?} path={:?}",
            r.provider_id, r.status, r.executable_path
        );
        if r.status == DiscoveryStatus::Confirmed {
            assert!(r.executable_path.is_some());
        }
    }
}

#[test]
fn test_bug_d_chatgpt_alt_tab_transient_failure_preserves_running_state() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(1000, false, 500));
    mock.add_child(
        1000,
        2000,
        600,
        "C:\\Program Files\\WindowsApps\\OpenAI.ChatGPT-Desktop_fake\\app\\ChatGPT Classic.exe",
    );

    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    // Seed manager state with adopted ChatGPT process PID 2000 in Running state
    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::ChatGPT).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Running;
        managed.last_state_change_ms = 1_000_000;
        managed.process = Some(ProcessIdentity {
            pid: 2000,
            process_name: "ChatGPT Classic.exe".to_string(),
            start_time_ms: Some(1_000_000),
            start_time_ticks: Some(600),
            executable_path: Some(
                "C:\\Program Files\\WindowsApps\\OpenAI.ChatGPT-Desktop_fake\\app\\ChatGPT Classic.exe"
                    .to_string(),
            ),
            ownership: ProcessOwnership::StartedByAIHub,
        });
    }

    // Simulate transient observation misses (e.g. during repeated Alt+Tab / focus switching)
    // 2 consecutive misses on PID 2000
    mock.set_transient_misses(2000, 2);

    // Poll 1: transient observation failure - must remain Running with PID 2000
    let reconciled1 = manager.reconcile_provider_states().expect("poll 1");
    let chatgpt1 = reconciled1.get(&ProviderId::ChatGPT).unwrap();
    assert_eq!(
        chatgpt1.lifecycle_state,
        ApplicationLifecycleState::Running,
        "ChatGPT must remain Running during transient Alt+Tab observation miss"
    );
    assert_eq!(chatgpt1.process.as_ref().unwrap().pid, 2000);

    // Poll 2: get_provider_state during transient miss - must remain Running with PID 2000
    let state = manager
        .get_provider_state(ProviderId::ChatGPT)
        .expect("get_provider_state");
    assert_eq!(
        state.lifecycle_state,
        ApplicationLifecycleState::Running,
        "get_provider_state must remain Running during transient Alt+Tab miss"
    );
    assert_eq!(state.process.as_ref().unwrap().pid, 2000);

    // Poll 3: observation succeeds again (user switched back) - must remain Running with PID 2000
    let reconciled3 = manager.reconcile_provider_states().expect("poll 3");
    let chatgpt3 = reconciled3.get(&ProviderId::ChatGPT).unwrap();
    assert_eq!(chatgpt3.lifecycle_state, ApplicationLifecycleState::Running);
    assert_eq!(chatgpt3.process.as_ref().unwrap().pid, 2000);
}

#[test]
fn test_bug_d_chatgpt_genuinely_terminated_eventually_transitions_to_installed() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(1000, false, 500));
    mock.add_child(
        1000,
        2000,
        600,
        "C:\\Program Files\\WindowsApps\\OpenAI.ChatGPT-Desktop_fake\\app\\ChatGPT Classic.exe",
    );

    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::ChatGPT).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Running;
        managed.last_state_change_ms = 1_000;
        managed.process = Some(ProcessIdentity {
            pid: 2000,
            process_name: "ChatGPT Classic.exe".to_string(),
            start_time_ms: Some(1_000),
            start_time_ticks: Some(600),
            executable_path: Some(
                "C:\\Program Files\\WindowsApps\\OpenAI.ChatGPT-Desktop_fake\\app\\ChatGPT Classic.exe"
                    .to_string(),
            ),
            ownership: ProcessOwnership::StartedByAIHub,
        });
    }

    // Genuine termination: PID 2000 stops running permanently
    mock.running_pids.lock().unwrap().remove(&2000);

    // Run reconciliation 1: first miss, remains Running (in bounded confirmation window)
    let r1 = manager.reconcile_provider_states().expect("r1");
    assert_eq!(
        r1.get(&ProviderId::ChatGPT).unwrap().lifecycle_state,
        ApplicationLifecycleState::Running
    );

    // Run reconciliation 2: second miss, remains Running
    let r2 = manager.reconcile_provider_states().expect("r2");
    assert_eq!(
        r2.get(&ProviderId::ChatGPT).unwrap().lifecycle_state,
        ApplicationLifecycleState::Running
    );

    // Simulate elapsed time past bounded confirmation window (>= 8000ms, >= 3 misses)
    {
        let mut tracker = manager.unobserved_tracker.write().unwrap();
        tracker.insert(ProviderId::ChatGPT, (100, 3));
    }

    // Run reconciliation 3: confirmed terminated -> transitions to Installed cleanly
    let r3 = manager.reconcile_provider_states().expect("r3");
    let chatgpt3 = r3.get(&ProviderId::ChatGPT).unwrap();
    assert_eq!(
        chatgpt3.lifecycle_state,
        ApplicationLifecycleState::Installed,
        "ChatGPT must transition to Installed once confirmed terminated"
    );
    assert!(chatgpt3.process.is_none());
}

#[test]
fn test_bug_e_claude_delegating_launcher_adoption_and_transient_resilience() {
    // Assert claude-desktop-msstore.exe is NOT a delegating launcher (Phase 3.3 verified behavior)
    assert!(!WindowsRuntime::is_known_delegating_launcher(
        ProviderId::Claude,
        std::path::Path::new(
            "C:\\Users\\Mock\\AppData\\Local\\Microsoft\\WindowsApps\\claude-desktop-msstore.exe"
        )
    ));

    // Launcher PID 1000 spawns Claude.exe PID 2000, then PID 1000 exits
    let mock = Arc::new(MockWindowsProcessLauncher::new(1000, false, 500));
    mock.add_child(
        1000,
        2000,
        600,
        "C:\\Program Files\\WindowsApps\\AnthropicPBC.Claude_fake\\app\\Claude.exe",
    );

    let temp_exe = std::env::temp_dir().join("mock_claude_msstore_launcher.exe");
    std::fs::write(&temp_exe, b"MZ").expect("write temp mock exe");

    let runtime = WindowsRuntime::with_launcher(mock.clone());
    let app = InstalledApplication {
        provider_id: ProviderId::Claude,
        display_name: "Claude".to_string(),
        version: Some("5.0.0".to_string()),
        launch_type: crate::domain::provider::LaunchType::WindowsApp,
        executable_path: temp_exe.to_string_lossy().to_string(),
        launch_args: Vec::new(),
        icon_path: None,
        package_id: None,
    };

    let launch_res = runtime.launch_application(&app).expect("launch success");
    let _ = std::fs::remove_file(&temp_exe);

    assert_eq!(launch_res.status, LaunchStatus::Running);
    let proc = launch_res.process.expect("tracked process");
    assert_eq!(
        proc.pid, 2000,
        "Claude must adopt persistent worker PID 2000"
    );
    assert_eq!(proc.ownership, ProcessOwnership::StartedByAIHub);

    let manager = AppLifecycleManager::new(Box::new(runtime));
    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::Claude).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Running;
        managed.process = Some(proc);
        managed.last_state_change_ms = 1_000_000;
    }

    // Simulate transient observation miss on PID 2000
    mock.set_transient_misses(2000, 2);

    let reconciled = manager.reconcile_provider_states().expect("reconcile");
    let claude = reconciled.get(&ProviderId::Claude).unwrap();
    assert_eq!(
        claude.lifecycle_state,
        ApplicationLifecycleState::Running,
        "Claude must remain Running across transient observation misses"
    );
    assert_eq!(claude.process.as_ref().unwrap().pid, 2000);
}

#[test]
fn test_bug_f_kimi_delegating_launcher_adoption_and_stop_success() {
    assert!(!WindowsRuntime::is_known_delegating_launcher(
        ProviderId::Kimi,
        std::path::Path::new("C:\\Users\\Mock\\AppData\\Local\\Programs\\Kimi\\Kimi.exe")
    ));
    assert!(!WindowsRuntime::is_known_delegating_launcher(
        ProviderId::Kimi,
        std::path::Path::new("C:\\Mock\\kimi-desktop.exe")
    ));

    // Launcher PID 1000 spawns Kimi worker PID 2000, then PID 1000 exits
    let mock = Arc::new(MockWindowsProcessLauncher::new(1000, false, 500));
    mock.add_child(
        1000,
        2000,
        600,
        "C:\\Users\\HP\\AppData\\Local\\Programs\\Kimi\\Kimi.exe",
    );

    let temp_exe = std::env::temp_dir().join("mock_kimi_launcher.exe");
    std::fs::write(&temp_exe, b"MZ").expect("write temp mock exe");

    let runtime = WindowsRuntime::with_launcher(mock.clone());
    let app = InstalledApplication {
        provider_id: ProviderId::Kimi,
        display_name: "Kimi".to_string(),
        version: Some("3.2.20".to_string()),
        launch_type: crate::domain::provider::LaunchType::WindowsApp,
        executable_path: temp_exe.to_string_lossy().to_string(),
        launch_args: Vec::new(),
        icon_path: None,
        package_id: None,
    };

    let launch_res = runtime.launch_application(&app).expect("launch success");
    let _ = std::fs::remove_file(&temp_exe);

    assert_eq!(launch_res.status, LaunchStatus::Running);
    let proc = launch_res.process.expect("tracked process");
    assert_eq!(proc.pid, 2000, "Kimi must adopt worker PID 2000");
    assert_eq!(proc.ownership, ProcessOwnership::StartedByAIHub);

    let manager = AppLifecycleManager::new(Box::new(runtime));
    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::Kimi).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Running;
        managed.process = Some(proc);
        managed.last_state_change_ms = 1_000_000;
    }

    // Stop Kimi: must gracefully close worker PID 2000 and verify actual exit
    let stopped = manager
        .stop_provider(ProviderId::Kimi)
        .expect("stop success");
    assert_eq!(
        stopped.lifecycle_state,
        ApplicationLifecycleState::Installed,
        "Kimi must report Installed (Stopped) after verified exit"
    );
    assert!(stopped.process.is_none());
    assert!(mock.close_messages.lock().unwrap().contains(&2000));
}

#[test]
fn test_bug_f_kimi_stop_ignored_wm_close_times_out_and_preserves_process() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(2000, true, 600));
    mock.image_paths.lock().unwrap().insert(
        2000,
        "C:\\Users\\HP\\AppData\\Local\\Programs\\Kimi\\Kimi.exe".to_string(),
    );
    // Simulate Kimi ignoring WM_CLOSE (e.g. closes to tray) and force termination failing
    mock.set_ignore_close(2000, true);
    mock.set_refuse_terminate(2000, true);

    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::Kimi).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Running;
        managed.process = Some(ProcessIdentity {
            pid: 2000,
            process_name: "Kimi.exe".to_string(),
            start_time_ms: Some(1000),
            start_time_ticks: Some(600),
            executable_path: Some(
                "C:\\Users\\HP\\AppData\\Local\\Programs\\Kimi\\Kimi.exe".to_string(),
            ),
            ownership: ProcessOwnership::StartedByAIHub,
        });
        managed.last_state_change_ms = 1_000_000;
    }

    // Stop provider: must return error and NOT report Stopped
    let err = manager
        .stop_provider(ProviderId::Kimi)
        .expect_err("must fail when termination cannot be completed");
    match err {
        RuntimeError::ShutdownTimeout(msg) | RuntimeError::ShutdownFailed(msg) => {
            assert!(msg.contains("2000"), "Error must mention PID 2000: {msg}");
        }
        other => panic!("Expected ShutdownFailed or ShutdownTimeout, got: {other:?}"),
    }

    // Verify state: process PID 2000 is PRESERVED, state is Error (NOT Installed)
    let apps = manager.managed_apps.read().unwrap();
    let kimi = apps.get(&ProviderId::Kimi).unwrap();
    assert_eq!(kimi.lifecycle_state, ApplicationLifecycleState::Error);
    assert!(
        kimi.process.is_some(),
        "Managed process record must be preserved on timeout"
    );
    assert_eq!(kimi.process.as_ref().unwrap().pid, 2000);
    assert!(kimi.error_message.is_some());
}

#[test]
fn test_bug_f_kimi_stop_rejects_unowned_or_independent_process() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(2000, true, 600));
    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::Kimi).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Running;
        // Ownership is AlreadyRunningExternally (user launched outside AI-Hub)
        managed.process = Some(ProcessIdentity {
            pid: 2000,
            process_name: "Kimi.exe".to_string(),
            start_time_ms: Some(1000),
            start_time_ticks: Some(600),
            executable_path: Some(
                "C:\\Users\\HP\\AppData\\Local\\Programs\\Kimi\\Kimi.exe".to_string(),
            ),
            ownership: ProcessOwnership::AlreadyRunningExternally,
        });
        managed.last_state_change_ms = 1_000_000;
    }

    let err = manager
        .stop_provider(ProviderId::Kimi)
        .expect_err("must reject unowned process");
    match err {
        RuntimeError::ProcessOwnershipUnknown(msg) => {
            assert!(
                msg.contains("not started by AI-Hub"),
                "Expected ownership error: {msg}"
            );
        }
        other => panic!("Expected ProcessOwnershipUnknown, got: {other:?}"),
    }

    // Unrelated / independent process was never sent close message
    assert!(mock.close_messages.lock().unwrap().is_empty());
}

#[test]
fn test_bug_f_pid_reuse_detected_and_safely_reconciled_without_signaling() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(2000, true, 999)); // Current ticks 999 != recorded 600
    mock.image_paths.lock().unwrap().insert(
        2000,
        "C:\\Users\\HP\\AppData\\Local\\Programs\\Kimi\\Kimi.exe".to_string(),
    );
    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::Kimi).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Running;
        managed.process = Some(ProcessIdentity {
            pid: 2000,
            process_name: "Kimi.exe".to_string(),
            start_time_ms: Some(1000),
            start_time_ticks: Some(600), // Mismatch with 999
            executable_path: Some(
                "C:\\Users\\HP\\AppData\\Local\\Programs\\Kimi\\Kimi.exe".to_string(),
            ),
            ownership: ProcessOwnership::StartedByAIHub,
        });
        managed.last_state_change_ms = 1_000_000;
    }

    // Stop provider: creation ticks mismatch indicates original process exited and PID 2000 belongs to another process.
    // Must reconcile cleanly to Installed without sending close signal to unrelated PID 2000.
    let stopped = manager
        .stop_provider(ProviderId::Kimi)
        .expect("stop should reconcile cleanly");
    assert_eq!(
        stopped.lifecycle_state,
        ApplicationLifecycleState::Installed
    );
    assert!(stopped.process.is_none());

    // Never send close signal to reused PID
    assert!(mock.close_messages.lock().unwrap().is_empty());
}

#[test]
fn test_concurrent_stop_returns_operation_in_progress() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(2000, true, 600));
    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::Kimi).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Stopping;
        managed.process = Some(ProcessIdentity {
            pid: 2000,
            process_name: "Kimi.exe".to_string(),
            start_time_ms: Some(1000),
            start_time_ticks: Some(600),
            executable_path: Some("C:\\Mock\\Kimi.exe".to_string()),
            ownership: ProcessOwnership::StartedByAIHub,
        });
    }

    let err = manager
        .stop_provider(ProviderId::Kimi)
        .expect_err("second concurrent stop must fail with OperationInProgress");
    match err {
        RuntimeError::OperationInProgress(msg) => {
            assert!(
                msg.contains("already in progress"),
                "Expected OperationInProgress: {msg}"
            );
        }
        other => panic!("Expected OperationInProgress, got: {other:?}"),
    }
}

#[test]
fn test_recovery_from_error_state_when_process_subsequently_exits() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(2000, true, 600));
    mock.image_paths.lock().unwrap().insert(
        2000,
        "C:\\Users\\HP\\AppData\\Local\\Programs\\Kimi\\Kimi.exe".to_string(),
    );
    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::Kimi).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Error;
        managed.error_message =
            Some("Process PID 2000 did not terminate within 5 seconds".to_string());
        managed.process = Some(ProcessIdentity {
            pid: 2000,
            process_name: "Kimi.exe".to_string(),
            start_time_ms: Some(1000),
            start_time_ticks: Some(600),
            executable_path: Some(
                "C:\\Users\\HP\\AppData\\Local\\Programs\\Kimi\\Kimi.exe".to_string(),
            ),
            ownership: ProcessOwnership::StartedByAIHub,
        });
        managed.last_state_change_ms = 1_000_000;
    }

    // Process is killed by user/system
    mock.running_pids.lock().unwrap().remove(&2000);

    // Simulate bounded reconciliation passing threshold
    {
        let mut tracker = manager.unobserved_tracker.write().unwrap();
        tracker.insert(ProviderId::Kimi, (100, 3));
    }

    let reconciled = manager.reconcile_provider_states().expect("reconcile");
    let kimi = reconciled.get(&ProviderId::Kimi).unwrap();
    assert_eq!(
        kimi.lifecycle_state,
        ApplicationLifecycleState::Installed,
        "Provider must recover from Error to Installed once process exits"
    );
    assert!(kimi.process.is_none());
    assert!(kimi.error_message.is_none());
}

#[test]
fn test_discover_all_providers_preserves_error_with_running_process() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(2000, true, 600));
    mock.image_paths.lock().unwrap().insert(
        2000,
        "C:\\Users\\HP\\AppData\\Local\\Programs\\Kimi\\Kimi.exe".to_string(),
    );
    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::Kimi).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Error;
        managed.error_message = Some("Shutdown timed out".to_string());
        managed.process = Some(ProcessIdentity {
            pid: 2000,
            process_name: "Kimi.exe".to_string(),
            start_time_ms: Some(1000),
            start_time_ticks: Some(600),
            executable_path: Some(
                "C:\\Users\\HP\\AppData\\Local\\Programs\\Kimi\\Kimi.exe".to_string(),
            ),
            ownership: ProcessOwnership::StartedByAIHub,
        });
        managed.last_state_change_ms = 1_000_000;
    }

    // discover_all_providers should NOT clobber the Error state since process is still running
    let _snapshot = manager.discover_all_providers().expect("discover all");

    let apps = manager.managed_apps.read().unwrap();
    let kimi = apps.get(&ProviderId::Kimi).unwrap();
    assert_eq!(
        kimi.lifecycle_state,
        ApplicationLifecycleState::Error,
        "discover_all_providers must preserve Error state with running process"
    );
    assert!(kimi.process.is_some());
    assert_eq!(kimi.process.as_ref().unwrap().pid, 2000);
}

// =========================================================================
// Phase 3.3 Regression Tests (Fixes A - E)
// =========================================================================

#[test]
fn test_phase3_1_chatgpt_main_pid_retained_instead_of_crashpad_child() {
    // 1. ChatGPT main PID is retained instead of crashpad child
    let mock = Arc::new(MockWindowsProcessLauncher::new(19100, true, 1000));
    mock.image_paths
        .lock()
        .unwrap()
        .insert(19100, "C:\\Program Files\\ChatGPT\\ChatGPT.exe".to_string());
    // Add crashpad helper child
    mock.add_helper(
        19100,
        19105,
        1100,
        "C:\\Program Files\\ChatGPT\\crashpad_handler.exe",
    );
    mock.cmdlines.lock().unwrap().insert(
        19105,
        "\"C:\\Program Files\\ChatGPT\\crashpad_handler.exe\" --type=crashpad-handler".to_string(),
    );

    let temp_exe = std::env::temp_dir().join("mock_chatgpt_main.exe");
    std::fs::write(&temp_exe, b"MZ").expect("write temp mock exe");

    let runtime = WindowsRuntime::with_launcher(mock.clone());
    let app = InstalledApplication {
        provider_id: ProviderId::ChatGPT,
        display_name: "ChatGPT".to_string(),
        version: Some("1.0.0".to_string()),
        launch_type: crate::domain::provider::LaunchType::WindowsApp,
        executable_path: temp_exe.to_string_lossy().to_string(),
        launch_args: Vec::new(),
        icon_path: None,
        package_id: None,
    };

    let launch_res = runtime.launch_application(&app).expect("launch success");
    let _ = std::fs::remove_file(&temp_exe);

    assert_eq!(launch_res.status, LaunchStatus::Running);
    let proc = launch_res.process.expect("process tracked");
    assert_eq!(
        proc.pid, 19100,
        "ChatGPT main PID 19100 must be retained instead of crashpad child 19105"
    );
}

#[test]
fn test_phase3_2_kimi_main_pid_retained_instead_of_renderer_gpu_child() {
    // 2. Kimi main PID is retained instead of renderer/GPU child
    let mock = Arc::new(MockWindowsProcessLauncher::new(28956, true, 2000));
    mock.image_paths.lock().unwrap().insert(
        28956,
        "C:\\Users\\HP\\AppData\\Local\\Programs\\Kimi\\Kimi.exe".to_string(),
    );
    // Add GPU and renderer children with same image name
    mock.add_helper(
        28956,
        28960,
        2100,
        "C:\\Users\\HP\\AppData\\Local\\Programs\\Kimi\\Kimi.exe",
    );
    mock.cmdlines.lock().unwrap().insert(
        28960,
        "\"C:\\Users\\HP\\AppData\\Local\\Programs\\Kimi\\Kimi.exe\" --type=gpu-process"
            .to_string(),
    );
    mock.add_helper(
        28956,
        28962,
        2200,
        "C:\\Users\\HP\\AppData\\Local\\Programs\\Kimi\\Kimi.exe",
    );
    mock.cmdlines.lock().unwrap().insert(
        28962,
        "\"C:\\Users\\HP\\AppData\\Local\\Programs\\Kimi\\Kimi.exe\" --type=renderer".to_string(),
    );

    let temp_exe = std::env::temp_dir().join("mock_kimi_main.exe");
    std::fs::write(&temp_exe, b"MZ").expect("write temp mock exe");

    let runtime = WindowsRuntime::with_launcher(mock.clone());
    let app = InstalledApplication {
        provider_id: ProviderId::Kimi,
        display_name: "Kimi".to_string(),
        version: Some("3.2.20".to_string()),
        launch_type: crate::domain::provider::LaunchType::WindowsApp,
        executable_path: temp_exe.to_string_lossy().to_string(),
        launch_args: Vec::new(),
        icon_path: None,
        package_id: None,
    };

    let launch_res = runtime.launch_application(&app).expect("launch success");
    let _ = std::fs::remove_file(&temp_exe);

    assert_eq!(launch_res.status, LaunchStatus::Running);
    let proc = launch_res.process.expect("process tracked");
    assert_eq!(
        proc.pid, 28956,
        "Kimi main PID 28956 must be retained instead of renderer/GPU children"
    );
}

#[test]
fn test_phase3_3_claude_main_pid_retained_instead_of_crashpad_child() {
    // 3. Claude main PID is retained instead of crashpad child
    let mock = Arc::new(MockWindowsProcessLauncher::new(3744, true, 3000));
    mock.image_paths.lock().unwrap().insert(
        3744,
        "C:\\Program Files\\WindowsApps\\AnthropicPBC.Claude_fake\\app\\Claude.exe".to_string(),
    );
    // Add crashpad child
    mock.add_helper(
        3744,
        3750,
        3100,
        "C:\\Program Files\\WindowsApps\\AnthropicPBC.Claude_fake\\app\\Claude.exe",
    );
    mock.cmdlines.lock().unwrap().insert(
        3750,
        "\"C:\\Program Files\\WindowsApps\\AnthropicPBC.Claude_fake\\app\\Claude.exe\" --type=crashpad-handler".to_string(),
    );

    let temp_exe = std::env::temp_dir().join("mock_claude_main.exe");
    std::fs::write(&temp_exe, b"MZ").expect("write temp mock exe");

    let runtime = WindowsRuntime::with_launcher(mock.clone());
    let app = InstalledApplication {
        provider_id: ProviderId::Claude,
        display_name: "Claude".to_string(),
        version: Some("5.0.0".to_string()),
        launch_type: crate::domain::provider::LaunchType::WindowsApp,
        executable_path: temp_exe.to_string_lossy().to_string(),
        launch_args: Vec::new(),
        icon_path: None,
        package_id: None,
    };

    let launch_res = runtime.launch_application(&app).expect("launch success");
    let _ = std::fs::remove_file(&temp_exe);

    assert_eq!(launch_res.status, LaunchStatus::Running);
    let proc = launch_res.process.expect("process tracked");
    assert_eq!(
        proc.pid, 3744,
        "Claude main PID 3744 must be retained instead of crashpad child 3750"
    );
}

#[test]
fn test_phase3_4_helper_process_exiting_does_not_mark_stopped() {
    // 4. A helper process exiting does not mark the provider Stopped
    let mock = Arc::new(MockWindowsProcessLauncher::new(19100, true, 1000));
    mock.image_paths
        .lock()
        .unwrap()
        .insert(19100, "C:\\Program Files\\ChatGPT\\ChatGPT.exe".to_string());
    // Main process 19100 ignores close; worker 19105 exits; force termination of 19100 fails
    mock.set_ignore_close(19100, true);
    mock.set_refuse_terminate(19100, true);

    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::ChatGPT).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Running;
        managed.process = Some(ProcessIdentity {
            pid: 19105, // Helper process PID was tracked
            process_name: "ChatGPT.exe".to_string(),
            start_time_ms: Some(1000),
            start_time_ticks: Some(1100),
            executable_path: Some("C:\\Program Files\\ChatGPT\\ChatGPT.exe".to_string()),
            ownership: ProcessOwnership::StartedByAIHub,
        });
        managed.last_state_change_ms = 1_000_000;
    }

    // Stop provider: helper process 19105 exits, but main process 19100 remains active on host!
    let stop_res = manager.stop_provider(ProviderId::ChatGPT);
    assert!(
        stop_res.is_err(),
        "Must not report Stopped if main process 19100 remains active"
    );

    let apps = manager.managed_apps.read().unwrap();
    let chatgpt = apps.get(&ProviderId::ChatGPT).unwrap();
    assert_ne!(
        chatgpt.lifecycle_state,
        ApplicationLifecycleState::Installed,
        "Must NOT mark Installed when main process is still alive"
    );
    assert!(
        chatgpt.process.is_some(),
        "Process identity must be preserved"
    );
}

#[test]
fn test_phase3_5_wm_close_dispatch_success_does_not_imply_process_termination() {
    // 5. WM_CLOSE dispatch success does not imply process termination
    let mock = Arc::new(MockWindowsProcessLauncher::new(28956, true, 2000));
    mock.image_paths.lock().unwrap().insert(
        28956,
        "C:\\Users\\HP\\AppData\\Local\\Programs\\Kimi\\Kimi.exe".to_string(),
    );
    // WM_CLOSE is received by process, but process ignores it (e.g. uncooperative / prompt) and force termination fails
    mock.set_ignore_close(28956, true);
    mock.set_refuse_terminate(28956, true);

    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::Kimi).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Running;
        managed.process = Some(ProcessIdentity {
            pid: 28956,
            process_name: "Kimi.exe".to_string(),
            start_time_ms: Some(2000),
            start_time_ticks: Some(2000),
            executable_path: Some(
                "C:\\Users\\HP\\AppData\\Local\\Programs\\Kimi\\Kimi.exe".to_string(),
            ),
            ownership: ProcessOwnership::StartedByAIHub,
        });
        managed.last_state_change_ms = 1_000_000;
    }

    // Attempt stop
    let res = manager.stop_provider(ProviderId::Kimi);
    assert!(
        res.is_err(),
        "Stop must fail if process does not actually exit"
    );

    // WM_CLOSE message was sent
    assert!(mock.close_messages.lock().unwrap().contains(&28956));

    let apps = manager.managed_apps.read().unwrap();
    let kimi = apps.get(&ProviderId::Kimi).unwrap();
    assert_eq!(
        kimi.lifecycle_state,
        ApplicationLifecycleState::Error,
        "Provider must transition to Error when termination verification fails"
    );
    assert_eq!(kimi.process.as_ref().unwrap().pid, 28956);
}

#[test]
fn test_phase3_6_main_application_remaining_alive_prevents_stopped() {
    // 6. Main application remaining alive prevents Stopped
    let mock = Arc::new(MockWindowsProcessLauncher::new(3744, true, 3000));
    mock.image_paths.lock().unwrap().insert(
        3744,
        "C:\\Program Files\\WindowsApps\\AnthropicPBC.Claude_fake\\app\\Claude.exe".to_string(),
    );
    mock.set_ignore_close(3744, true);
    mock.set_refuse_terminate(3744, true);

    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::Claude).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Running;
        managed.process = Some(ProcessIdentity {
            pid: 3744,
            process_name: "Claude.exe".to_string(),
            start_time_ms: Some(3000),
            start_time_ticks: Some(3000),
            executable_path: Some(
                "C:\\Program Files\\WindowsApps\\AnthropicPBC.Claude_fake\\app\\Claude.exe"
                    .to_string(),
            ),
            ownership: ProcessOwnership::StartedByAIHub,
        });
        managed.last_state_change_ms = 1_000_000;
    }

    let err = manager.stop_provider(ProviderId::Claude).unwrap_err();
    assert!(
        matches!(
            err,
            RuntimeError::ShutdownTimeout(_) | RuntimeError::ShutdownFailed(_)
        ),
        "Expected shutdown timeout or failed, got: {err:?}"
    );

    let apps = manager.managed_apps.read().unwrap();
    let claude = apps.get(&ProviderId::Claude).unwrap();
    assert_ne!(
        claude.lifecycle_state,
        ApplicationLifecycleState::Installed,
        "State must not be Installed while process is alive"
    );
}

#[test]
fn test_phase3_7_confirmed_main_process_termination_permits_stopped() {
    // 7. Confirmed main-process termination permits Stopped
    let mock = Arc::new(MockWindowsProcessLauncher::new(19100, true, 1000));
    mock.image_paths
        .lock()
        .unwrap()
        .insert(19100, "C:\\Program Files\\ChatGPT\\ChatGPT.exe".to_string());
    // Process honors WM_CLOSE and terminates cleanly
    mock.set_ignore_close(19100, false);

    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::ChatGPT).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Running;
        managed.process = Some(ProcessIdentity {
            pid: 19100,
            process_name: "ChatGPT.exe".to_string(),
            start_time_ms: Some(1000),
            start_time_ticks: Some(1000),
            executable_path: Some("C:\\Program Files\\ChatGPT\\ChatGPT.exe".to_string()),
            ownership: ProcessOwnership::StartedByAIHub,
        });
        managed.last_state_change_ms = 1_000_000;
    }

    let stopped = manager
        .stop_provider(ProviderId::ChatGPT)
        .expect("stop success");
    assert_eq!(
        stopped.lifecycle_state,
        ApplicationLifecycleState::Installed
    );
    assert!(
        stopped.process.is_none(),
        "Managed process identity must be cleared upon verified exit"
    );
}

#[test]
fn test_phase3_8_pid_reuse_prevents_signaling_an_unrelated_process() {
    // 8. PID reuse prevents signaling an unrelated process
    let mock = Arc::new(MockWindowsProcessLauncher::new(2000, true, 999)); // Current ticks 999 != recorded 600
    mock.image_paths.lock().unwrap().insert(
        2000,
        "C:\\Windows\\System32\\unrelated_process.exe".to_string(),
    );

    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::Kimi).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Running;
        managed.process = Some(ProcessIdentity {
            pid: 2000,
            process_name: "Kimi.exe".to_string(),
            start_time_ms: Some(1000),
            start_time_ticks: Some(600), // Mismatch with 999!
            executable_path: Some(
                "C:\\Users\\HP\\AppData\\Local\\Programs\\Kimi\\Kimi.exe".to_string(),
            ),
            ownership: ProcessOwnership::StartedByAIHub,
        });
        managed.last_state_change_ms = 1_000_000;
    }

    let stopped = manager
        .stop_provider(ProviderId::Kimi)
        .expect("clean reconciliation");
    assert_eq!(
        stopped.lifecycle_state,
        ApplicationLifecycleState::Installed
    );
    assert!(stopped.process.is_none());

    // Crucial safety assertion: close message must NEVER be delivered to unrelated recycled PID
    assert!(mock.close_messages.lock().unwrap().is_empty());
}

#[test]
fn test_phase3_9_claude_secondary_single_instance_activation_preserves_running_state() {
    // 9. Claude secondary single-instance activation preserves existing Running state
    let mock = Arc::new(MockWindowsProcessLauncher::new(3744, true, 3000));
    mock.image_paths.lock().unwrap().insert(
        3744,
        "C:\\Program Files\\WindowsApps\\AnthropicPBC.Claude_fake\\app\\Claude.exe".to_string(),
    );

    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    // Initial state: Claude is already running with main PID 3744
    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::Claude).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Running;
        managed.process = Some(ProcessIdentity {
            pid: 3744,
            process_name: "Claude.exe".to_string(),
            start_time_ms: Some(3000),
            start_time_ticks: Some(3000),
            executable_path: Some(
                "C:\\Program Files\\WindowsApps\\AnthropicPBC.Claude_fake\\app\\Claude.exe"
                    .to_string(),
            ),
            ownership: ProcessOwnership::StartedByAIHub,
        });
        managed.last_state_change_ms = 1_000_000;
    }

    // Secondary launch request arrives
    let launch_res = manager
        .launch_provider(ProviderId::Claude)
        .expect("launch response");
    assert_eq!(launch_res.status, LaunchStatus::AlreadyRunning);
    assert_eq!(launch_res.process.as_ref().unwrap().pid, 3744);

    // Subsequent periodic reconciliation must NOT downgrade Claude to Installed
    let reconciled = manager.reconcile_provider_states().expect("reconciliation");
    let claude = reconciled.get(&ProviderId::Claude).unwrap();
    assert_eq!(
        claude.lifecycle_state,
        ApplicationLifecycleState::Running,
        "Claude must remain Running after secondary activation"
    );
    assert_eq!(claude.process.as_ref().unwrap().pid, 3744);
}

#[test]
fn test_phase3_10_unresolved_process_identity_does_not_cause_arbitrary_child_adoption() {
    // 10. Unresolved process identity does not cause arbitrary child adoption
    // Launcher PID 1000 exited, and descendants are only helpers (marked as helper)
    let mock = Arc::new(MockWindowsProcessLauncher::new(1000, false, 500));
    mock.add_helper(
        1000,
        9999,
        600,
        "C:\\Program Files\\Gemini\\crashpad_handler.exe",
    );

    let temp_exe = std::env::temp_dir().join("mock_unresolved_test.exe");
    std::fs::write(&temp_exe, b"MZ").expect("write temp mock exe");

    let runtime = WindowsRuntime::with_launcher(mock.clone());
    let app = InstalledApplication {
        provider_id: ProviderId::Gemini,
        display_name: "Gemini".to_string(),
        version: Some("1.0.0".to_string()),
        launch_type: crate::domain::provider::LaunchType::WindowsApp,
        executable_path: temp_exe.to_string_lossy().to_string(),
        launch_args: Vec::new(),
        icon_path: None,
        package_id: None,
    };

    let launch_res = runtime.launch_application(&app).expect("launch response");
    let _ = std::fs::remove_file(&temp_exe);

    // Because PID 9999 was a crashpad helper, it must NOT be adopted!
    assert_ne!(
        launch_res.process.as_ref().map(|p| p.pid),
        Some(9999),
        "Must NOT adopt arbitrary helper PID 9999 as main process"
    );
}

#[test]
fn test_phase3_11_enforced_switching_waits_for_actual_main_process_termination() {
    // 11. Enforced switching waits for actual main-process termination
    let mock = Arc::new(MockWindowsProcessLauncher::new(19100, true, 1000));
    mock.image_paths
        .lock()
        .unwrap()
        .insert(19100, "C:\\Program Files\\ChatGPT\\ChatGPT.exe".to_string());
    mock.image_paths.lock().unwrap().insert(
        28956,
        "C:\\Users\\HP\\AppData\\Local\\Programs\\Kimi\\Kimi.exe".to_string(),
    );
    // ChatGPT refuses to exit on WM_CLOSE
    mock.set_ignore_close(19100, true);

    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    // Enforce Resource Saver mode
    let mut settings = manager.get_runtime_settings();
    settings.resource_saver_mode = true;
    settings.graceful_shutdown_timeout_secs = 1;
    manager.update_runtime_settings(settings).unwrap();

    // ChatGPT is Running
    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::ChatGPT).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Running;
        managed.process = Some(ProcessIdentity {
            pid: 19100,
            process_name: "ChatGPT.exe".to_string(),
            start_time_ms: Some(1000),
            start_time_ticks: Some(1000),
            executable_path: Some("C:\\Program Files\\ChatGPT\\ChatGPT.exe".to_string()),
            ownership: ProcessOwnership::StartedByAIHub,
        });
        managed.last_state_change_ms = 1_000_000;
    }

    // Attempt to switch to Kimi while ChatGPT refuses to exit: MUST fail and NOT launch Kimi!
    let switch_res = manager.switch_provider(ProviderId::Kimi);
    assert!(
        switch_res.is_err(),
        "Switch must abort when previous provider refuses to terminate"
    );

    let apps = manager.managed_apps.read().unwrap();
    let kimi = apps.get(&ProviderId::Kimi).unwrap();
    assert_ne!(
        kimi.lifecycle_state,
        ApplicationLifecycleState::Running,
        "Target provider Kimi must NOT be launched when previous application remains alive"
    );
}

#[test]
fn test_phase3_12_unrelated_processes_remain_untouched() {
    // 12. Unrelated processes remain untouched
    let mock = Arc::new(MockWindowsProcessLauncher::new(19100, true, 1000));
    // Add an unrelated notepad process
    mock.running_pids.lock().unwrap().insert(9999);
    mock.creation_times.lock().unwrap().insert(9999, 5000);
    mock.image_paths
        .lock()
        .unwrap()
        .insert(9999, "C:\\Windows\\System32\\notepad.exe".to_string());

    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::ChatGPT).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Running;
        managed.process = Some(ProcessIdentity {
            pid: 19100,
            process_name: "ChatGPT.exe".to_string(),
            start_time_ms: Some(1000),
            start_time_ticks: Some(1000),
            executable_path: Some("C:\\Program Files\\ChatGPT\\ChatGPT.exe".to_string()),
            ownership: ProcessOwnership::StartedByAIHub,
        });
        managed.last_state_change_ms = 1_000_000;
    }

    manager
        .stop_provider(ProviderId::ChatGPT)
        .expect("stop chatgpt");

    // Unrelated PID 9999 was never signaled or terminated
    assert!(!mock.close_messages.lock().unwrap().contains(&9999));
    assert!(!mock.terminated_pids.lock().unwrap().contains(&9999));
    assert!(mock.running_pids.lock().unwrap().contains(&9999));
}

#[test]
fn test_phase3_13_enforced_switching_aborts_when_uncooperative_error_process_remains_alive() {
    // 13. Enforced switching aborts when a provider in Error state with live process fails to stop
    let mock = Arc::new(MockWindowsProcessLauncher::new(19100, true, 1000));
    mock.image_paths
        .lock()
        .unwrap()
        .insert(19100, "C:\\Program Files\\ChatGPT\\ChatGPT.exe".to_string());
    mock.image_paths.lock().unwrap().insert(
        28956,
        "C:\\Users\\HP\\AppData\\Local\\Programs\\Kimi\\Kimi.exe".to_string(),
    );
    // ChatGPT was in Error state from a previous uncooperative stop, and still ignores close
    mock.set_ignore_close(19100, true);

    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    let mut settings = manager.get_runtime_settings();
    settings.resource_saver_mode = true;
    settings.graceful_shutdown_timeout_secs = 1;
    manager.update_runtime_settings(settings).unwrap();

    // ChatGPT is in Error state with retained active process
    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::ChatGPT).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Error;
        managed.process = Some(ProcessIdentity {
            pid: 19100,
            process_name: "ChatGPT.exe".to_string(),
            start_time_ms: Some(1000),
            start_time_ticks: Some(1000),
            executable_path: Some("C:\\Program Files\\ChatGPT\\ChatGPT.exe".to_string()),
            ownership: ProcessOwnership::StartedByAIHub,
        });
        managed.last_state_change_ms = 1_000_000;
        managed.error_message = Some("Previous shutdown timed out".to_string());
    }

    // Attempt switch to Kimi: must abort because ChatGPT is still alive in Error state!
    let switch_res = manager.switch_provider(ProviderId::Kimi);
    assert!(
        switch_res.is_err(),
        "Must abort switch when uncooperative provider in Error state refuses to stop"
    );

    let apps = manager.managed_apps.read().unwrap();
    let kimi = apps.get(&ProviderId::Kimi).unwrap();
    assert_ne!(
        kimi.lifecycle_state,
        ApplicationLifecycleState::Running,
        "Target provider Kimi must NOT launch while uncooperative process is still alive"
    );
}

#[test]
fn test_phase3_14_reconciliation_adopts_running_main_process_when_tracked_helper_exited() {
    // 14. Periodic reconciliation adopts genuine main process if tracked helper exited
    let mock = Arc::new(MockWindowsProcessLauncher::new(19100, true, 1000));
    mock.image_paths
        .lock()
        .unwrap()
        .insert(19100, "C:\\Program Files\\ChatGPT\\ChatGPT.exe".to_string());

    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    // Initial state: tracked PID 19105 was a dead worker, but main PID 19100 is running on host
    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::ChatGPT).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Running;
        managed.process = Some(ProcessIdentity {
            pid: 19105, // Dead worker PID (not in running_pids)
            process_name: "ChatGPT.exe".to_string(),
            start_time_ms: Some(1000),
            start_time_ticks: Some(1100),
            executable_path: Some("C:\\Program Files\\ChatGPT\\ChatGPT.exe".to_string()),
            ownership: ProcessOwnership::StartedByAIHub,
        });
        managed.last_state_change_ms = 1_000;
    }

    // Simulate elapsed time past bounded confirmation window (>= 8000ms, >= 3 misses)
    {
        let mut tracker = manager.unobserved_tracker.write().unwrap();
        tracker.insert(ProviderId::ChatGPT, (100, 3));
    }

    // Reconcile states
    let reconciled = manager.reconcile_provider_states().unwrap();
    let chatgpt = reconciled.get(&ProviderId::ChatGPT).unwrap();

    // Must adopt main PID 19100 and maintain Running state
    assert_eq!(
        chatgpt.lifecycle_state,
        ApplicationLifecycleState::Running,
        "Provider must remain Running by adopting genuine main process"
    );
    assert_eq!(chatgpt.process.as_ref().unwrap().pid, 19100);
}

#[test]
fn test_phase3_15_command_line_type_helper_filter_rejects_helpers() {
    // 15. Helper process with identical executable name and --type=gpu-process is rejected by command line filter
    let mock = Arc::new(MockWindowsProcessLauncher::new(28956, true, 2000));
    mock.image_paths.lock().unwrap().insert(
        28956,
        "C:\\Users\\HP\\AppData\\Local\\Programs\\Kimi\\Kimi.exe".to_string(),
    );
    // Add child 28960 with same image name and commandline --type=gpu-process (WITHOUT adding to helper_pids)
    mock.child_processes.lock().unwrap().insert(28956, 28960);
    mock.running_pids.lock().unwrap().insert(28960);
    mock.creation_times.lock().unwrap().insert(28960, 2100);
    mock.image_paths.lock().unwrap().insert(
        28960,
        "C:\\Users\\HP\\AppData\\Local\\Programs\\Kimi\\Kimi.exe".to_string(),
    );
    mock.cmdlines.lock().unwrap().insert(
        28960,
        "\"C:\\Users\\HP\\AppData\\Local\\Programs\\Kimi\\Kimi.exe\" --type=gpu-process"
            .to_string(),
    );

    let child = mock
        .find_child_process(28956, &["Kimi.exe".to_string()])
        .unwrap();
    assert_eq!(
        child, None,
        "Process with --type=gpu-process must be rejected as an Electron helper"
    );
}

#[test]
fn test_phase3_16_claude_secondary_launch_application_adopts_existing_main_process_without_transient_pid(
) {
    // 16. Claude secondary launch via launch_application adopts existing main process without adopting transient secondary PID
    // Main Claude process 3744 is already running on host
    let mock = Arc::new(MockWindowsProcessLauncher::new(3800, true, 3500)); // spawn returns secondary PID 3800
    mock.running_pids.lock().unwrap().insert(3744);
    mock.creation_times.lock().unwrap().insert(3744, 3000); // earlier creation time
    mock.image_paths.lock().unwrap().insert(
        3744,
        "C:\\Program Files\\WindowsApps\\AnthropicPBC.Claude_fake\\app\\Claude.exe".to_string(),
    );
    // Transient secondary process 3800
    mock.image_paths.lock().unwrap().insert(
        3800,
        "C:\\Program Files\\WindowsApps\\AnthropicPBC.Claude_fake\\app\\Claude.exe".to_string(),
    );

    let temp_exe = std::env::temp_dir().join("mock_claude_secondary.exe");
    std::fs::write(&temp_exe, b"MZ").expect("write temp mock exe");

    let runtime = WindowsRuntime::with_launcher(mock.clone());
    let app = InstalledApplication {
        provider_id: ProviderId::Claude,
        display_name: "Claude".to_string(),
        version: Some("5.0.0".to_string()),
        launch_type: crate::domain::provider::LaunchType::WindowsApp,
        executable_path: temp_exe.to_string_lossy().to_string(),
        launch_args: Vec::new(),
        icon_path: None,
        package_id: None,
    };

    let launch_res = runtime.launch_application(&app).expect("launch success");
    let _ = std::fs::remove_file(&temp_exe);

    // Must adopt existing main PID 3744 and NOT secondary PID 3800
    assert_eq!(launch_res.status, LaunchStatus::Running);
    let proc = launch_res.process.expect("process tracked");
    assert_eq!(
        proc.pid, 3744,
        "Must adopt existing persistent main PID 3744 instead of transient secondary PID 3800"
    );
}

#[test]
fn test_phase3_17_launch_requested_starting_grace_period_preserved_during_reconciliation() {
    // 17. Provider in Starting with process: None is preserved during grace period and adopts main process once visible
    let mock = Arc::new(MockWindowsProcessLauncher::new(1000, false, 500));
    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;

    // App was just launched with unresolved process identity (< 5000ms ago)
    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::ChatGPT).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Starting;
        managed.process = None;
        managed.last_state_change_ms = now_ms;
    }

    // 1. Reconciliation during startup grace period must NOT demote to Installed
    let reconciled = manager.reconcile_provider_states().unwrap();
    let chatgpt = reconciled.get(&ProviderId::ChatGPT).unwrap();
    assert_eq!(
        chatgpt.lifecycle_state,
        ApplicationLifecycleState::Starting,
        "Starting state must be preserved during recent startup grace period"
    );

    // 2. Application window opens and main process 19100 becomes discoverable
    mock.running_pids.lock().unwrap().insert(19100);
    mock.creation_times.lock().unwrap().insert(19100, 1000);
    mock.image_paths
        .lock()
        .unwrap()
        .insert(19100, "C:\\Program Files\\ChatGPT\\ChatGPT.exe".to_string());

    // Subsequent reconciliation adopts main PID 19100 and transitions to Running
    let reconciled2 = manager.reconcile_provider_states().unwrap();
    let chatgpt2 = reconciled2.get(&ProviderId::ChatGPT).unwrap();
    assert_eq!(
        chatgpt2.lifecycle_state,
        ApplicationLifecycleState::Running,
        "Reconciliation must adopt main process and transition to Running"
    );
    assert_eq!(chatgpt2.process.as_ref().unwrap().pid, 19100);
}

#[test]
fn test_phase3_18_launch_application_rejects_child_with_creation_time_before_parent() {
    // 18. Launch-time association: child process created BEFORE parent process must be rejected
    let mock = Arc::new(MockWindowsProcessLauncher::new(1000, false, 500)); // parent ticks = 500
                                                                            // Child PID 2000 has creation ticks = 400 (< 500), representing an older unrelated process or recycled PID
    mock.child_processes.lock().unwrap().insert(1000, 2000);
    mock.running_pids.lock().unwrap().insert(2000);
    mock.creation_times.lock().unwrap().insert(2000, 400); // BEFORE parent!
    mock.image_paths
        .lock()
        .unwrap()
        .insert(2000, "C:\\Program Files\\ChatGPT\\ChatGPT.exe".to_string());

    let temp_exe = std::env::temp_dir().join("mock_invalid_child.exe");
    std::fs::write(&temp_exe, b"MZ").expect("write temp mock exe");

    let runtime = WindowsRuntime::with_launcher(mock.clone());
    let app = InstalledApplication {
        provider_id: ProviderId::ChatGPT,
        display_name: "ChatGPT".to_string(),
        version: Some("1.0.0".to_string()),
        launch_type: crate::domain::provider::LaunchType::WindowsApp,
        executable_path: temp_exe.to_string_lossy().to_string(),
        launch_args: Vec::new(),
        icon_path: None,
        package_id: None,
    };

    let launch_res = runtime.launch_application(&app).expect("launch response");
    let _ = std::fs::remove_file(&temp_exe);

    // Must NOT adopt child PID 2000 because its creation time precedes the parent launch!
    assert_ne!(
        launch_res.process.as_ref().map(|p| p.pid),
        Some(2000),
        "Must NOT adopt child with creation time earlier than parent launch operation"
    );
}

#[test]
fn test_phase3_19_enforced_switching_aborts_when_previous_provider_is_stopping() {
    // 19. Enforced switching aborts when another provider is already in Stopping state
    let mock = Arc::new(MockWindowsProcessLauncher::new(19100, true, 1000));
    mock.image_paths
        .lock()
        .unwrap()
        .insert(19100, "C:\\Program Files\\ChatGPT\\ChatGPT.exe".to_string());
    mock.image_paths.lock().unwrap().insert(
        28956,
        "C:\\Users\\HP\\AppData\\Local\\Programs\\Kimi\\Kimi.exe".to_string(),
    );

    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    let mut settings = manager.get_runtime_settings();
    settings.resource_saver_mode = true;
    settings.graceful_shutdown_timeout_secs = 5;
    manager.update_runtime_settings(settings).unwrap();

    // ChatGPT is currently Stopping with active process
    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::ChatGPT).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Stopping;
        managed.process = Some(ProcessIdentity {
            pid: 19100,
            process_name: "ChatGPT.exe".to_string(),
            start_time_ms: Some(1000),
            start_time_ticks: Some(1000),
            executable_path: Some("C:\\Program Files\\ChatGPT\\ChatGPT.exe".to_string()),
            ownership: ProcessOwnership::StartedByAIHub,
        });
        managed.last_state_change_ms = 1_000_000;
    }

    // Launching Kimi under Resource Saver mode must abort because ChatGPT is still stopping
    let switch_res = manager.launch_provider(ProviderId::Kimi);
    assert!(
        switch_res.is_err(),
        "Must abort launch/switch when another provider is currently Stopping"
    );

    let apps = manager.managed_apps.read().unwrap();
    let kimi = apps.get(&ProviderId::Kimi).unwrap();
    assert_ne!(
        kimi.lifecycle_state,
        ApplicationLifecycleState::Running,
        "Kimi must NOT be launched while ChatGPT is still Stopping"
    );
}

#[test]
fn test_phase3_20_helper_path_with_folder_named_gpu_or_helper_not_falsely_classified_as_helper() {
    // 20. Main application in directory with 'gpu' or 'helper' in username/folder is NOT classified as helper
    let mock = Arc::new(MockWindowsProcessLauncher::new(28956, true, 2000));
    mock.image_paths.lock().unwrap().insert(
        28956,
        "C:\\Users\\gpu_admin\\AppData\\Local\\Programs\\helper_apps\\Kimi\\Kimi.exe".to_string(),
    );

    assert!(
        !mock.is_helper_process(28956),
        "Main executable in directory containing 'gpu' or 'helper' must not be classified as a helper"
    );
}

#[test]
fn test_phase3_21_validate_process_rejects_helper_process_even_with_matching_image_name() {
    // 21. validate_process rejects helper process even if its executable image matches provider candidate
    let mock = Arc::new(MockWindowsProcessLauncher::new(28960, true, 2000));
    mock.image_paths.lock().unwrap().insert(
        28960,
        "C:\\Users\\HP\\AppData\\Local\\Programs\\Kimi\\Kimi.exe".to_string(),
    );
    mock.cmdlines.lock().unwrap().insert(
        28960,
        "\"C:\\Users\\HP\\AppData\\Local\\Programs\\Kimi\\Kimi.exe\" --type=renderer".to_string(),
    );

    let runtime = WindowsRuntime::with_launcher(mock);
    let registry = ProviderRegistry::new();
    let kimi_def = registry.get(ProviderId::Kimi).unwrap();

    let helper_identity = ProcessIdentity {
        pid: 28960,
        process_name: "Kimi.exe".to_string(),
        start_time_ms: Some(2000),
        start_time_ticks: Some(2000),
        executable_path: Some(
            "C:\\Users\\HP\\AppData\\Local\\Programs\\Kimi\\Kimi.exe".to_string(),
        ),
        ownership: ProcessOwnership::StartedByAIHub,
    };

    let val = runtime.validate_process(&helper_identity, kimi_def);
    assert!(
        val.is_err(),
        "validate_process must reject helper processes even with matching image names"
    );
    let err_str = val.unwrap_err().to_string();
    assert!(
        err_str.contains("helper process"),
        "Error message must specify helper process rejection, got: {err_str}"
    );
}

#[test]
fn test_phase3_22_process_name_ends_with_fake_name_not_adopted() {
    // 22. Attacker/unrelated process like 'fake_chatgpt.exe' is not adopted by find_main_process
    let mock = Arc::new(MockWindowsProcessLauncher::new(9999, true, 1000));
    mock.running_pids.lock().unwrap().insert(9999);
    mock.creation_times.lock().unwrap().insert(9999, 1000);
    mock.image_paths
        .lock()
        .unwrap()
        .insert(9999, "C:\\Malicious\\fake_chatgpt.exe".to_string());

    let candidates = vec!["ChatGPT.exe".to_string(), "chatgpt.exe".to_string()];
    let found = mock.find_main_process(&candidates).unwrap();
    assert_eq!(
        found, None,
        "Attacker process 'fake_chatgpt.exe' must not be matched as ChatGPT.exe"
    );
}

#[test]
fn test_phase3_23_stop_provider_adopts_and_stops_main_process_when_helper_was_tracked() {
    // 23. stop_provider detects tracked process is a helper, discovers main application, and stops main
    let mock = Arc::new(MockWindowsProcessLauncher::new(19100, true, 1000));
    mock.image_paths
        .lock()
        .unwrap()
        .insert(19100, "C:\\Program Files\\ChatGPT\\ChatGPT.exe".to_string());
    // Tracked PID 19105 is an active helper
    mock.running_pids.lock().unwrap().insert(19105);
    mock.creation_times.lock().unwrap().insert(19105, 1100);
    mock.image_paths
        .lock()
        .unwrap()
        .insert(19105, "C:\\Program Files\\ChatGPT\\ChatGPT.exe".to_string());
    mock.cmdlines.lock().unwrap().insert(
        19105,
        "\"C:\\Program Files\\ChatGPT\\ChatGPT.exe\" --type=gpu-process".to_string(),
    );

    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::ChatGPT).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Running;
        managed.process = Some(ProcessIdentity {
            pid: 19105, // Helper process was tracked
            process_name: "ChatGPT.exe".to_string(),
            start_time_ms: Some(1000),
            start_time_ticks: Some(1100),
            executable_path: Some("C:\\Program Files\\ChatGPT\\ChatGPT.exe".to_string()),
            ownership: ProcessOwnership::StartedByAIHub,
        });
        managed.last_state_change_ms = 1_000_000;
    }

    let stopped = manager
        .stop_provider(ProviderId::ChatGPT)
        .expect("stop success");
    assert_eq!(
        stopped.lifecycle_state,
        ApplicationLifecycleState::Installed
    );
    assert!(stopped.process.is_none());

    // WM_CLOSE must be delivered to main PID 19100!
    assert!(
        mock.close_messages.lock().unwrap().contains(&19100),
        "WM_CLOSE must be sent to genuine main process 19100"
    );
}

#[test]
fn test_phase3_24_enforced_switching_aborts_when_another_provider_is_starting_without_pid() {
    // 24. Enforced switching aborts when another provider is in Starting state with process: None
    let mock = Arc::new(MockWindowsProcessLauncher::new(19100, false, 1000));
    mock.image_paths.lock().unwrap().insert(
        28956,
        "C:\\Users\\HP\\AppData\\Local\\Programs\\Kimi\\Kimi.exe".to_string(),
    );

    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    let mut settings = manager.get_runtime_settings();
    settings.resource_saver_mode = true;
    settings.graceful_shutdown_timeout_secs = 5;
    manager.update_runtime_settings(settings).unwrap();

    // ChatGPT is Starting without PID yet
    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::ChatGPT).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Starting;
        managed.process = None;
        managed.last_state_change_ms = 1_000_000;
    }

    // Launching Kimi under Resource Saver mode must abort because ChatGPT is in Starting state
    let switch_res = manager.launch_provider(ProviderId::Kimi);
    assert!(
        switch_res.is_err(),
        "Must abort switch when another provider is in Starting state"
    );

    let apps = manager.managed_apps.read().unwrap();
    let kimi = apps.get(&ProviderId::Kimi).unwrap();
    assert_ne!(
        kimi.lifecycle_state,
        ApplicationLifecycleState::Running,
        "Kimi must NOT launch while ChatGPT is Starting"
    );
}

#[test]
fn test_phase3_4_discovered_running_process_is_unmanaged_and_rejects_termination() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(19100, true, 1000));
    mock.image_paths
        .lock()
        .unwrap()
        .insert(19100, "C:\\Program Files\\ChatGPT\\ChatGPT.exe".to_string());

    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);
    let _ = manager.revoke_pre_existing_authorization(ProviderId::ChatGPT);

    // Initial state reconciliation discovers ChatGPT
    let states = manager.reconcile_provider_states().unwrap();
    let chatgpt = states.get(&ProviderId::ChatGPT).unwrap();
    assert_eq!(chatgpt.lifecycle_state, ApplicationLifecycleState::Running);
    assert_eq!(
        chatgpt.process.as_ref().unwrap().ownership,
        ProcessOwnership::DiscoveredUnmanaged,
        "Discovered process must have DiscoveredUnmanaged ownership"
    );

    // Attempting to stop an unmanaged process must fail safely
    let stop_err = manager
        .stop_provider(ProviderId::ChatGPT)
        .expect_err("Must reject stopping unmanaged process");
    match stop_err {
        RuntimeError::ProcessOwnershipUnknown(msg) => {
            assert!(
                msg.contains("not started by AI-Hub"),
                "Expected ownership error: {msg}"
            );
        }
        other => panic!("Expected ProcessOwnershipUnknown, got: {other:?}"),
    }

    // No close signals dispatched to unmanaged process
    assert!(mock.close_messages.lock().unwrap().is_empty());
}

#[test]
fn test_phase3_4_user_authorization_promotes_to_pre_existing_managed_and_permits_shutdown() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(19100, true, 1000));
    mock.image_paths
        .lock()
        .unwrap()
        .insert(19100, "C:\\Program Files\\ChatGPT\\ChatGPT.exe".to_string());

    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    // Initial discovery
    let _ = manager.reconcile_provider_states().unwrap();

    // User explicitly authorizes AI-Hub to manage ChatGPT
    let auth_app = manager
        .authorize_pre_existing(ProviderId::ChatGPT)
        .expect("authorization succeeds");
    assert_eq!(
        auth_app.process.as_ref().unwrap().ownership,
        ProcessOwnership::PreExistingUserManaged
    );
    assert!(manager.is_pre_existing_authorized(ProviderId::ChatGPT, 19100, Some(1000)));

    // Now stop_provider is authorized and succeeds
    let stopped = manager
        .stop_provider(ProviderId::ChatGPT)
        .expect("authorized stop succeeds");
    assert_eq!(
        stopped.lifecycle_state,
        ApplicationLifecycleState::Installed
    );
    assert!(stopped.process.is_none());
    assert!(mock.close_messages.lock().unwrap().contains(&19100));
}

#[test]
fn test_phase3_4_pid_reuse_revokes_pre_existing_authorization() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(19100, true, 1000));
    mock.image_paths
        .lock()
        .unwrap()
        .insert(19100, "C:\\Program Files\\ChatGPT\\ChatGPT.exe".to_string());

    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    let _ = manager.reconcile_provider_states().unwrap();
    manager
        .authorize_pre_existing(ProviderId::ChatGPT)
        .expect("authorize succeeds");
    assert!(manager.is_pre_existing_authorized(ProviderId::ChatGPT, 19100, Some(1000)));

    // Simulate PID reuse: PID 19100 now has different start ticks (e.g. recycled by Windows)
    mock.creation_times.lock().unwrap().insert(19100, 9999);

    // State reconciliation detects PID reuse and transitions to Error with process cleared
    let states = manager.reconcile_provider_states().unwrap();
    let chatgpt = states.get(&ProviderId::ChatGPT).unwrap();
    assert_eq!(chatgpt.lifecycle_state, ApplicationLifecycleState::Error);
    assert!(chatgpt.process.is_none());

    // Authorization was revoked!
    assert!(!manager.is_pre_existing_authorized(ProviderId::ChatGPT, 19100, Some(1000)));
}

#[test]
fn test_phase3_4_graceful_wm_close_insufficient_when_fleet_persists_controlled_force_kill() {
    // Simulates ChatGPT where WM_CLOSE hides window, but main (19100) and GPU (19105) stay alive
    let mock = Arc::new(MockWindowsProcessLauncher::new(19100, true, 1000));
    mock.image_paths
        .lock()
        .unwrap()
        .insert(19100, "C:\\Program Files\\ChatGPT\\ChatGPT.exe".to_string());
    mock.add_helper(
        19100,
        19105,
        1100,
        "C:\\Program Files\\ChatGPT\\ChatGPT.exe",
    );
    mock.cmdlines.lock().unwrap().insert(
        19105,
        "\"C:\\Program Files\\ChatGPT\\ChatGPT.exe\" --type=gpu-process".to_string(),
    );

    // Both processes ignore WM_CLOSE (simulate Electron hide-to-tray background persistence)
    mock.set_ignore_close(19100, true);
    mock.set_ignore_close(19105, true);

    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    let mut settings = manager.get_runtime_settings();
    settings.allow_force_termination = true;
    settings.graceful_shutdown_timeout_secs = 1;
    manager.update_runtime_settings(settings).unwrap();

    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::ChatGPT).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Running;
        managed.process = Some(ProcessIdentity {
            pid: 19100,
            process_name: "ChatGPT.exe".to_string(),
            start_time_ms: Some(1000),
            start_time_ticks: Some(1000),
            executable_path: Some("C:\\Program Files\\ChatGPT\\ChatGPT.exe".to_string()),
            ownership: ProcessOwnership::StartedByAIHub,
        });
        managed.last_state_change_ms = 1_000_000;
    }

    // Stop provider: Graceful WM_CLOSE fails to terminate fleet -> Stage 4 controlled force termination triggers
    let stopped = manager
        .stop_provider(ProviderId::ChatGPT)
        .expect("force termination succeeds");
    assert_eq!(
        stopped.lifecycle_state,
        ApplicationLifecycleState::Installed
    );
    assert!(stopped.process.is_none());

    // Both main process 19100 and helper 19105 were force-terminated by PID
    let terminated = mock.terminated_pids.lock().unwrap();
    assert!(
        terminated.contains(&19100),
        "Main PID 19100 must be force-terminated"
    );
    assert!(
        terminated.contains(&19105),
        "Helper PID 19105 must be force-terminated"
    );

    // Diagnostics verified
    let diag = stopped.shutdown_diagnostics.expect("diagnostics present");
    assert_eq!(diag.shutdown_stage, "completed");
    assert_eq!(diag.graceful_result, "timed_out");
    assert_eq!(diag.force_result, Some("succeeded".to_string()));
    assert_eq!(diag.remaining_process_count, 0);
}

#[test]
fn test_phase3_4_uncooperative_app_with_force_disabled_records_shutdown_diagnostics_and_errors() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(19100, true, 1000));
    mock.image_paths
        .lock()
        .unwrap()
        .insert(19100, "C:\\Program Files\\ChatGPT\\ChatGPT.exe".to_string());
    mock.add_helper(
        19100,
        19105,
        1100,
        "C:\\Program Files\\ChatGPT\\ChatGPT.exe",
    );
    mock.set_ignore_close(19100, true);
    mock.set_ignore_close(19105, true);
    mock.set_refuse_terminate(19100, true);
    mock.set_refuse_terminate(19105, true);

    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    let mut settings = manager.get_runtime_settings();
    settings.allow_force_termination = false; // Force disabled
    settings.graceful_shutdown_timeout_secs = 1;
    manager.update_runtime_settings(settings).unwrap();

    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::ChatGPT).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Running;
        managed.process = Some(ProcessIdentity {
            pid: 19100,
            process_name: "ChatGPT.exe".to_string(),
            start_time_ms: Some(1000),
            start_time_ticks: Some(1000),
            executable_path: Some("C:\\Program Files\\ChatGPT\\ChatGPT.exe".to_string()),
            ownership: ProcessOwnership::StartedByAIHub,
        });
        managed.last_state_change_ms = 1_000_000;
    }

    // Stop fails with ShutdownFailed because process refused WM_CLOSE and OS denied force termination
    let stop_err = manager
        .stop_provider(ProviderId::ChatGPT)
        .expect_err("stop must fail when uncooperative and force termination is denied");
    assert!(matches!(stop_err, RuntimeError::ShutdownFailed(_)));

    let apps = manager.managed_apps.read().unwrap();
    let chatgpt = apps.get(&ProviderId::ChatGPT).unwrap();
    assert_eq!(chatgpt.lifecycle_state, ApplicationLifecycleState::Error);
    assert!(chatgpt.process.is_some());

    let diag = chatgpt
        .shutdown_diagnostics
        .as_ref()
        .expect("diagnostics present");
    assert_eq!(diag.graceful_result, "timed_out");
    assert_eq!(diag.force_result, Some("failed".to_string()));
    assert_eq!(diag.shutdown_stage, "incomplete");
    assert!(diag.remaining_process_count > 0);
    assert!(diag.remaining_pids.contains(&19100));

    // When OS denial clears, explicit force stop succeeds to overcome the uncooperative state
    drop(apps);
    mock.set_refuse_terminate(19100, false);
    mock.set_refuse_terminate(19105, false);
    let forced = manager
        .force_stop_provider(ProviderId::ChatGPT)
        .expect("explicit force stop succeeds");
    assert_eq!(forced.lifecycle_state, ApplicationLifecycleState::Installed);
    assert!(forced.process.is_none());
    assert!(mock.terminated_pids.lock().unwrap().contains(&19100));
}

#[test]
fn test_phase3_4_enforced_switch_aborts_if_previous_app_is_unmanaged() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(19100, true, 1000));
    mock.image_paths
        .lock()
        .unwrap()
        .insert(19100, "C:\\Program Files\\ChatGPT\\ChatGPT.exe".to_string());
    mock.image_paths.lock().unwrap().insert(
        28956,
        "C:\\Users\\HP\\AppData\\Local\\Programs\\Kimi\\Kimi.exe".to_string(),
    );

    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    let mut settings = manager.get_runtime_settings();
    settings.resource_saver_mode = true;
    manager.update_runtime_settings(settings).unwrap();

    // ChatGPT is discovered running unmanaged
    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::ChatGPT).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Running;
        managed.is_active = true;
        managed.process = Some(ProcessIdentity {
            pid: 19100,
            process_name: "ChatGPT.exe".to_string(),
            start_time_ms: Some(1000),
            start_time_ticks: Some(1000),
            executable_path: Some("C:\\Program Files\\ChatGPT\\ChatGPT.exe".to_string()),
            ownership: ProcessOwnership::DiscoveredUnmanaged,
        });
        managed.last_state_change_ms = 1_000_000;
    }
    manager.set_active_provider(ProviderId::ChatGPT).unwrap();

    // Switching to Kimi in Resource Saver Enforced mode MUST abort because ChatGPT cannot be terminated
    let switch_res = manager.switch_provider(ProviderId::Kimi);
    assert!(
        switch_res.is_err(),
        "Must abort switch when previous provider cannot be stopped"
    );

    // ChatGPT process was not signaled
    assert!(mock.close_messages.lock().unwrap().is_empty());
    assert!(mock.terminated_pids.lock().unwrap().is_empty());

    let apps = manager.managed_apps.read().unwrap();
    let kimi = apps.get(&ProviderId::Kimi).unwrap();
    assert_ne!(kimi.lifecycle_state, ApplicationLifecycleState::Running);
}

#[test]
fn test_phase3_4_self_protection_rejects_terminating_ai_hub_process() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(19100, true, 1000));
    let my_pid = std::process::id();
    mock.running_pids.lock().unwrap().insert(my_pid);
    mock.image_paths.lock().unwrap().insert(
        my_pid,
        "D:\\Pr0jecT\\ai-hub\\apps\\desktop\\src-tauri\\target\\release\\app.exe".to_string(),
    );

    let runtime = WindowsRuntime::with_launcher(mock.clone());
    let self_proc = ProcessIdentity {
        pid: my_pid,
        process_name: "app.exe".to_string(),
        start_time_ms: Some(1000),
        start_time_ticks: Some(1000),
        executable_path: Some(
            "D:\\Pr0jecT\\ai-hub\\apps\\desktop\\src-tauri\\target\\release\\app.exe".to_string(),
        ),
        ownership: ProcessOwnership::StartedByAIHub,
    };

    let stop_err = runtime.stop_process(&self_proc, 1, true).unwrap_err();
    assert!(
        stop_err
            .to_string()
            .contains("Refusing to stop protected or system process")
            || stop_err.to_string().contains("AI-Hub self-process")
    );
    assert!(!mock.terminated_pids.lock().unwrap().contains(&my_pid));
}

#[test]
fn test_phase3_4_kimi_unrelated_webbridge_helper_is_never_terminated() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(28956, true, 2000));
    mock.image_paths.lock().unwrap().insert(
        28956,
        "C:\\Users\\HP\\AppData\\Local\\Programs\\Kimi\\Kimi.exe".to_string(),
    );
    // kimi-webbridge.exe is running on host with PID 28999, but its parent is NOT 28956 (it was spawned under unrelated PID 5000)
    mock.running_pids.lock().unwrap().insert(28999);
    mock.creation_times.lock().unwrap().insert(28999, 2100);
    mock.image_paths.lock().unwrap().insert(
        28999,
        "C:\\Users\\HP\\AppData\\Local\\Programs\\Kimi\\kimi-webbridge.exe".to_string(),
    );
    // Notice: mock.child_processes DOES NOT link 28956 -> 28999, simulating unrelated parentage observed in reality
    mock.set_ignore_close(28956, false); // Kimi itself exits cleanly

    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::Kimi).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Running;
        managed.process = Some(ProcessIdentity {
            pid: 28956,
            process_name: "Kimi.exe".to_string(),
            start_time_ms: Some(2000),
            start_time_ticks: Some(2000),
            executable_path: Some(
                "C:\\Users\\HP\\AppData\\Local\\Programs\\Kimi\\Kimi.exe".to_string(),
            ),
            ownership: ProcessOwnership::StartedByAIHub,
        });
        managed.last_state_change_ms = 1_000_000;
    }

    let stopped = manager
        .stop_provider(ProviderId::Kimi)
        .expect("Kimi stop succeeds");
    assert_eq!(
        stopped.lifecycle_state,
        ApplicationLifecycleState::Installed
    );

    // Kimi main process was terminated/closed, but unrelated kimi-webbridge was NOT touched
    let terminated = mock.terminated_pids.lock().unwrap();
    assert!(
        !terminated.contains(&28999),
        "Unrelated kimi-webbridge PID 28999 must NOT be terminated"
    );
}

#[test]
fn test_phase3_4_stop_provider_pid_reuse_revokes_persisted_authorization() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(19100, true, 1000));
    mock.image_paths
        .lock()
        .unwrap()
        .insert(19100, "C:\\Program Files\\ChatGPT\\ChatGPT.exe".to_string());

    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    let _ = manager.reconcile_provider_states().unwrap();
    manager
        .authorize_pre_existing(ProviderId::ChatGPT)
        .expect("authorized");
    assert!(manager.is_pre_existing_authorized(ProviderId::ChatGPT, 19100, Some(1000)));

    // Process terminates externally and Windows recycles PID 19100 with different ticks
    mock.creation_times.lock().unwrap().insert(19100, 9999);

    // Stop provider directly without reconcile: must detect PID reuse and revoke authorization
    let res = manager.stop_provider(ProviderId::ChatGPT);
    assert!(
        res.is_ok(),
        "Clean reconciliation to Installed upon recycled PID exit"
    );
    assert!(!manager.is_pre_existing_authorized(ProviderId::ChatGPT, 19100, Some(1000)));
}

#[test]
fn test_phase3_4_force_stop_bypasses_graceful_timeout_when_requested() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(19100, true, 1000));
    mock.image_paths
        .lock()
        .unwrap()
        .insert(19100, "C:\\Program Files\\ChatGPT\\ChatGPT.exe".to_string());
    mock.set_ignore_close(19100, true);

    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::ChatGPT).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Running;
        managed.process = Some(ProcessIdentity {
            pid: 19100,
            process_name: "ChatGPT.exe".to_string(),
            start_time_ms: Some(1000),
            start_time_ticks: Some(1000),
            executable_path: Some("C:\\Program Files\\ChatGPT\\ChatGPT.exe".to_string()),
            ownership: ProcessOwnership::StartedByAIHub,
        });
        managed.last_state_change_ms = 1_000_000;
    }

    let start = std::time::Instant::now();
    let stopped = manager
        .force_stop_provider(ProviderId::ChatGPT)
        .expect("force stop succeeds");
    let elapsed = start.elapsed();

    // Must be fast (< 2s) because graceful WM_CLOSE timeout was bypassed
    assert!(
        elapsed.as_millis() < 2500,
        "force_stop_provider must bypass graceful timeout"
    );
    assert_eq!(
        stopped.lifecycle_state,
        ApplicationLifecycleState::Installed
    );
    let diag = stopped.shutdown_diagnostics.expect("diag present");
    assert_eq!(diag.graceful_result, "bypassed");
    assert_eq!(diag.force_result, Some("succeeded".to_string()));
}

#[test]
fn test_phase3_4_window_closed_detected_with_surviving_background_processes() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(19100, true, 1000));
    mock.image_paths
        .lock()
        .unwrap()
        .insert(19100, "C:\\Program Files\\ChatGPT\\ChatGPT.exe".to_string());
    // Simulate GUI closed: is_window_visible is false
    mock.set_window_visible(19100, false);

    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::ChatGPT).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Running;
        managed.process = Some(ProcessIdentity {
            pid: 19100,
            process_name: "ChatGPT.exe".to_string(),
            start_time_ms: Some(1000),
            start_time_ticks: Some(1000),
            executable_path: Some("C:\\Program Files\\ChatGPT\\ChatGPT.exe".to_string()),
            ownership: ProcessOwnership::StartedByAIHub,
        });
        managed.last_state_change_ms = 1_000_000;
    }

    let states = manager.reconcile_provider_states().unwrap();
    let chatgpt = states.get(&ProviderId::ChatGPT).unwrap();
    assert_eq!(chatgpt.lifecycle_state, ApplicationLifecycleState::Running);
    let diag = chatgpt
        .shutdown_diagnostics
        .as_ref()
        .expect("diagnostics present");
    assert!(
        diag.window_closed,
        "Must detect window closed when GUI is invisible"
    );
    assert!(diag.main_alive, "Main process is still alive");
}

#[test]
fn test_phase3_4_unknown_identity_prevents_force_termination() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(19100, true, 1000));
    // Missing ticks AND image path points to an unrelated system binary
    mock.image_paths
        .lock()
        .unwrap()
        .insert(19100, "C:\\Windows\\System32\\cmd.exe".to_string());

    let runtime = WindowsRuntime::with_launcher(mock.clone());
    let proc = ProcessIdentity {
        pid: 19100,
        process_name: "ChatGPT.exe".to_string(),
        start_time_ms: None,
        start_time_ticks: None, // No ticks
        executable_path: None,
        ownership: ProcessOwnership::StartedByAIHub,
    };

    let err = runtime.stop_process(&proc, 0, true).unwrap_err();
    assert!(
        matches!(err, RuntimeError::ProcessVerificationFailed(_)),
        "Must reject force termination when image does not match and ticks are unknown"
    );
    assert!(!mock.terminated_pids.lock().unwrap().contains(&19100));
}

#[test]
fn test_gemini_bootstrap_and_main_executables_separation() {
    let registry = ProviderRegistry::new();
    let gemini = registry.get(ProviderId::Gemini).expect("Gemini definition");
    assert!(
        gemini.candidate_windows_executables.contains(&"GeminiAppLauncher.exe".to_string()),
        "Gemini candidate_windows_executables must include GeminiAppLauncher.exe for discovery and launching"
    );
    assert!(
        gemini
            .candidate_windows_executables
            .contains(&"Gemini.exe".to_string()),
        "Gemini candidate_windows_executables must include Gemini.exe"
    );
    assert!(
        gemini
            .main_windows_executables()
            .contains(&"GeminiAppLauncher.exe".to_string()),
        "Gemini main_windows_executables must include GeminiAppLauncher.exe"
    );
    assert!(
        gemini
            .main_windows_executables()
            .contains(&"Gemini.exe".to_string()),
        "Gemini main_windows_executables must include Gemini.exe"
    );
}

#[test]
fn test_phase3_4_gemini_exits_while_launcher_remains() {
    // Regression test: Gemini.exe exits on WM_CLOSE while companion GeminiAppLauncher.exe remains resident
    let mock = Arc::new(MockWindowsProcessLauncher::new(2000, true, 2000));
    mock.image_paths.lock().unwrap().insert(
        2000,
        "C:\\Users\\HP\\AppData\\Local\\Google\\Gemini\\app-1.19.0\\Gemini.exe".to_string(),
    );
    mock.creation_times.lock().unwrap().insert(2000, 2000);
    mock.running_pids.lock().unwrap().insert(2000);

    // Surviving companion launcher daemon resident in background
    mock.running_pids.lock().unwrap().insert(1000);
    mock.creation_times.lock().unwrap().insert(1000, 1000);
    mock.image_paths.lock().unwrap().insert(
        1000,
        "C:\\Users\\HP\\AppData\\Local\\Google\\Gemini\\GeminiAppLauncher.exe".to_string(),
    );

    // Gemini.exe terminates cleanly on WM_CLOSE
    mock.set_ignore_close(2000, false);
    mock.set_ignore_close(1000, false);

    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::Gemini).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Running;
        managed.process = Some(ProcessIdentity {
            pid: 2000,
            process_name: "Gemini.exe".to_string(),
            start_time_ms: Some(2000),
            start_time_ticks: Some(2000),
            executable_path: Some(
                "C:\\Users\\HP\\AppData\\Local\\Google\\Gemini\\app-1.19.0\\Gemini.exe".to_string(),
            ),
            ownership: ProcessOwnership::StartedByAIHub,
        });
        managed.last_state_change_ms = 1_000_000;
    }

    let stopped = manager
        .stop_provider(ProviderId::Gemini)
        .expect("Gemini stop must terminate owned companion and succeed");
    assert_eq!(
        stopped.lifecycle_state,
        ApplicationLifecycleState::Installed,
        "Gemini must transition to Installed once all owned processes exit"
    );
    assert!(stopped.process.is_none());
    assert!(stopped.error_message.is_none());
    let diag = stopped
        .shutdown_diagnostics
        .as_ref()
        .expect("completed shutdown diagnostics");
    assert_eq!(diag.shutdown_stage, "completed");
    assert_eq!(diag.remaining_process_count, 0);
    assert!(!diag.main_alive);

    // Background launcher PID 1000 MUST be stopped (closed or terminated)
    let close_msgs = mock.close_messages.lock().unwrap();
    let terminated = mock.terminated_pids.lock().unwrap();
    assert!(
        close_msgs.contains(&1000) || terminated.contains(&1000),
        "Background companion launcher PID 1000 must be signaled or terminated"
    );
    assert!(
        !mock.running_pids.lock().unwrap().contains(&1000),
        "Background launcher PID 1000 must no longer be running"
    );
}

#[test]
fn test_phase3_4_gemini_remains_alive_while_launcher_exits() {
    // 2. Regression test: Persistent main Gemini.exe remains alive while launcher exits
    let mock = Arc::new(MockWindowsProcessLauncher::new(2000, true, 2000));
    mock.image_paths.lock().unwrap().insert(
        2000,
        "C:\\Users\\HP\\AppData\\Local\\Google\\Gemini\\app-1.19.0\\Gemini.exe".to_string(),
    );
    mock.creation_times.lock().unwrap().insert(2000, 2000);
    mock.running_pids.lock().unwrap().insert(2000);

    // Launcher PID 1000 is NOT running (already exited)
    // Gemini.exe ignores close message and force termination fails
    mock.set_ignore_close(2000, true);
    mock.set_refuse_terminate(2000, true);

    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    // Graceful timeout = 1s, allow_force = false
    manager
        .update_runtime_settings(RuntimeSettings {
            resource_saver_mode: false,
            confirm_before_switching: false,
            graceful_shutdown_timeout_secs: 1,
            allow_force_termination: false,
            auto_start_on_boot: false,
            metrics_polling_interval_secs: 5,
        })
        .unwrap();

    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::Gemini).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Running;
        managed.process = Some(ProcessIdentity {
            pid: 2000,
            process_name: "Gemini.exe".to_string(),
            start_time_ms: Some(2000),
            start_time_ticks: Some(2000),
            executable_path: Some(
                "C:\\Users\\HP\\AppData\\Local\\Google\\Gemini\\app-1.19.0\\Gemini.exe".to_string(),
            ),
            ownership: ProcessOwnership::StartedByAIHub,
        });
        managed.last_state_change_ms = 1_000_000;
    }

    let err = manager
        .stop_provider(ProviderId::Gemini)
        .expect_err("stop must fail when Gemini.exe ignores close and force is disabled");
    assert!(
        err.to_string().contains("failed to terminate")
            || err.to_string().contains("did not terminate within")
            || err.to_string().contains("remains running"),
        "Error message must indicate failure to terminate: {err}"
    );

    let apps = manager.managed_apps.read().unwrap();
    let managed = apps.get(&ProviderId::Gemini).unwrap();
    assert_eq!(managed.lifecycle_state, ApplicationLifecycleState::Error);
    assert_eq!(managed.process.as_ref().unwrap().pid, 2000);
    let diag = managed.shutdown_diagnostics.as_ref().expect("diagnostics");
    assert_eq!(diag.main_pid, Some(2000));
    assert!(diag.main_alive);
    assert_eq!(diag.remaining_process_count, 1);
}

#[test]
fn test_phase3_4_gemini_both_processes_exit() {
    // 3. Regression test: Both processes exit cleanly
    let mock = Arc::new(MockWindowsProcessLauncher::new(2000, true, 2000));
    mock.image_paths.lock().unwrap().insert(
        2000,
        "C:\\Users\\HP\\AppData\\Local\\Google\\Gemini\\app-1.19.0\\Gemini.exe".to_string(),
    );
    mock.creation_times.lock().unwrap().insert(2000, 2000);
    mock.running_pids.lock().unwrap().insert(2000);

    mock.image_paths.lock().unwrap().insert(
        1000,
        "C:\\Users\\HP\\AppData\\Local\\Google\\Gemini\\GeminiAppLauncher.exe".to_string(),
    );
    mock.creation_times.lock().unwrap().insert(1000, 1000);
    mock.running_pids.lock().unwrap().insert(1000);

    // Both processes exit cleanly
    mock.set_ignore_close(2000, false);
    mock.set_ignore_close(1000, false);

    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::Gemini).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Running;
        managed.process = Some(ProcessIdentity {
            pid: 2000,
            process_name: "Gemini.exe".to_string(),
            start_time_ms: Some(2000),
            start_time_ticks: Some(2000),
            executable_path: Some(
                "C:\\Users\\HP\\AppData\\Local\\Google\\Gemini\\app-1.19.0\\Gemini.exe".to_string(),
            ),
            ownership: ProcessOwnership::StartedByAIHub,
        });
        managed.last_state_change_ms = 1_000_000;
    }

    let stopped = manager
        .stop_provider(ProviderId::Gemini)
        .expect("Gemini stop succeeds");
    assert_eq!(
        stopped.lifecycle_state,
        ApplicationLifecycleState::Installed
    );
    assert!(stopped.process.is_none());

    let registry = ProviderRegistry::new();
    let gemini_def = registry.get(ProviderId::Gemini).unwrap();
    let runtime_check = WindowsRuntime::with_launcher(mock.clone());
    let found = runtime_check.find_running_process(gemini_def).unwrap();
    assert_eq!(found, None);
}

#[test]
fn test_phase3_4_gemini_unrelated_same_name_process_exists() {
    // 4. Regression test: An unrelated process whose filename contains Gemini exists on host
    let mock = Arc::new(MockWindowsProcessLauncher::new(2000, true, 2000));
    mock.image_paths.lock().unwrap().insert(
        2000,
        "C:\\Users\\HP\\AppData\\Local\\Google\\Gemini\\app-1.19.0\\Gemini.exe".to_string(),
    );
    mock.creation_times.lock().unwrap().insert(2000, 2000);
    mock.running_pids.lock().unwrap().insert(2000);

    // Unrelated background process containing Gemini in its filename running on host
    mock.running_pids.lock().unwrap().insert(3000);
    mock.creation_times.lock().unwrap().insert(3000, 2500);
    mock.image_paths.lock().unwrap().insert(
        3000,
        "C:\\Program Files\\Google\\GeminiService\\GeminiService.exe".to_string(),
    );

    mock.set_ignore_close(2000, false);

    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::Gemini).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Running;
        managed.process = Some(ProcessIdentity {
            pid: 2000,
            process_name: "Gemini.exe".to_string(),
            start_time_ms: Some(2000),
            start_time_ticks: Some(2000),
            executable_path: Some(
                "C:\\Users\\HP\\AppData\\Local\\Google\\Gemini\\app-1.19.0\\Gemini.exe".to_string(),
            ),
            ownership: ProcessOwnership::StartedByAIHub,
        });
        managed.last_state_change_ms = 1_000_000;
    }

    let stopped = manager
        .stop_provider(ProviderId::Gemini)
        .expect("managed process stops cleanly");
    assert_eq!(
        stopped.lifecycle_state,
        ApplicationLifecycleState::Installed
    );

    // Unrelated process PID 3000 must NOT be signaled or terminated
    let close_msgs = mock.close_messages.lock().unwrap();
    let term_pids = mock.terminated_pids.lock().unwrap();
    assert!(
        !close_msgs.contains(&3000),
        "PID 3000 must not receive WM_CLOSE"
    );
    assert!(
        !term_pids.contains(&3000),
        "PID 3000 must not be terminated merely because its filename contains Gemini"
    );
    assert!(
        mock.running_pids.lock().unwrap().contains(&3000),
        "PID 3000 must remain running"
    );

    // Also verify: An unmanaged pre-existing Gemini.exe process (PID 4000) rejects unauthorized termination
    mock.running_pids.lock().unwrap().insert(4000);
    mock.creation_times.lock().unwrap().insert(4000, 3500);
    mock.image_paths.lock().unwrap().insert(
        4000,
        "C:\\Users\\HP\\AppData\\Local\\Google\\Gemini\\app-1.19.0\\Gemini.exe".to_string(),
    );
    let _ = manager.reconcile_provider_states().unwrap();
    let stop_unmanaged_err = manager.stop_provider(ProviderId::Gemini).expect_err(
        "Unmanaged process must reject termination without explicit user authorization",
    );
    assert!(matches!(
        stop_unmanaged_err,
        RuntimeError::ProcessOwnershipUnknown(_)
    ));
    assert!(!term_pids.contains(&4000));
}

#[test]
fn test_phase3_4_gemini_pid_reuse_detected() {
    // 5. Regression test: PID reuse occurs
    let mock = Arc::new(MockWindowsProcessLauncher::new(2000, true, 2000));
    mock.image_paths.lock().unwrap().insert(
        2000,
        "C:\\Users\\HP\\AppData\\Local\\Google\\Gemini\\app-1.19.0\\Gemini.exe".to_string(),
    );
    mock.creation_times.lock().unwrap().insert(2000, 2000);
    mock.running_pids.lock().unwrap().insert(2000);

    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::Gemini).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Running;
        managed.process = Some(ProcessIdentity {
            pid: 2000,
            process_name: "Gemini.exe".to_string(),
            start_time_ms: Some(2000),
            start_time_ticks: Some(2000),
            executable_path: Some(
                "C:\\Users\\HP\\AppData\\Local\\Google\\Gemini\\app-1.19.0\\Gemini.exe".to_string(),
            ),
            ownership: ProcessOwnership::StartedByAIHub,
        });
        managed.last_state_change_ms = 1_000_000;
    }

    // Process terminates externally and Windows reuses PID 2000 with different creation ticks 9999
    mock.creation_times.lock().unwrap().insert(2000, 9999);

    let stopped = manager
        .stop_provider(ProviderId::Gemini)
        .expect("stop reconciles cleanly upon recycled PID detection");
    assert_eq!(
        stopped.lifecycle_state,
        ApplicationLifecycleState::Installed,
        "Gemini must transition to Installed when original process is confirmed dead"
    );

    // AI-Hub must NOT terminate the recycled PID 2000!
    let term_pids = mock.terminated_pids.lock().unwrap();
    assert!(
        !term_pids.contains(&2000),
        "Recycled PID 2000 must NOT be terminated by force shutdown"
    );
}

#[test]
fn test_phase3_4_gemini_validate_process_accepts_launcher_companion_with_valid_path() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(1000, true, 1000));
    mock.image_paths.lock().unwrap().insert(
        1000,
        "C:\\Users\\HP\\AppData\\Local\\Google\\Gemini\\GeminiAppLauncher.exe".to_string(),
    );
    mock.creation_times.lock().unwrap().insert(1000, 1000);
    mock.running_pids.lock().unwrap().insert(1000);

    let runtime = WindowsRuntime::with_launcher(mock.clone());
    let registry = ProviderRegistry::new();
    let gemini_def = registry.get(ProviderId::Gemini).unwrap();

    // 1. StartedByAIHub launcher companion in valid installation path MUST be accepted
    let started_launcher = ProcessIdentity {
        pid: 1000,
        process_name: "GeminiAppLauncher.exe".to_string(),
        start_time_ms: Some(1000),
        start_time_ticks: Some(1000),
        executable_path: Some(
            "C:\\Users\\HP\\AppData\\Local\\Google\\Gemini\\GeminiAppLauncher.exe".to_string(),
        ),
        ownership: ProcessOwnership::StartedByAIHub,
    };
    let res_started = runtime.validate_process(&started_launcher, gemini_def);
    assert!(
        res_started.is_ok() && res_started.unwrap(),
        "validate_process must accept StartedByAIHub GeminiAppLauncher.exe with matching path"
    );

    // 2. Unrelated executable outside the directory root must be rejected
    mock.image_paths.lock().unwrap().insert(
        5000,
        "C:\\Malicious\\Folder\\GeminiAppLauncher.exe".to_string(),
    );
    mock.running_pids.lock().unwrap().insert(5000);
    let unrelated_proc = ProcessIdentity {
        pid: 5000,
        process_name: "GeminiAppLauncher.exe".to_string(),
        start_time_ms: Some(1000),
        start_time_ticks: None,
        executable_path: Some(
            "C:\\Users\\HP\\AppData\\Local\\Google\\Gemini\\GeminiAppLauncher.exe".to_string(),
        ),
        ownership: ProcessOwnership::StartedByAIHub,
    };
    let res_unrelated = runtime.validate_process(&unrelated_proc, gemini_def);
    assert!(
        res_unrelated.is_err(),
        "validate_process must reject executable from unrelated directory"
    );
}

#[test]
fn test_phase3_4_gemini_find_associated_process_adopts_valid_launcher_companion() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(2000, true, 2000));
    mock.image_paths.lock().unwrap().insert(
        2000,
        "C:\\Users\\HP\\AppData\\Local\\Google\\Gemini\\app-1.19.0\\Gemini.exe".to_string(),
    );
    mock.creation_times.lock().unwrap().insert(2000, 2000);
    mock.running_pids.lock().unwrap().insert(2000);

    // GeminiAppLauncher.exe (PID 1000) was spawned as child/associated process
    mock.running_pids.lock().unwrap().insert(1000);
    mock.creation_times.lock().unwrap().insert(1000, 2050);
    mock.image_paths.lock().unwrap().insert(
        1000,
        "C:\\Users\\HP\\AppData\\Local\\Google\\Gemini\\GeminiAppLauncher.exe".to_string(),
    );
    mock.child_processes.lock().unwrap().insert(2000, 1000);

    let runtime = WindowsRuntime::with_launcher(mock.clone());
    let registry = ProviderRegistry::new();
    let gemini_def = registry.get(ProviderId::Gemini).unwrap();

    let parent_ident = ProcessIdentity {
        pid: 2000,
        process_name: "Gemini.exe".to_string(),
        start_time_ms: Some(2000),
        start_time_ticks: Some(2000),
        executable_path: Some(
            "C:\\Users\\HP\\AppData\\Local\\Google\\Gemini\\app-1.19.0\\Gemini.exe".to_string(),
        ),
        ownership: ProcessOwnership::StartedByAIHub,
    };

    let associated = runtime
        .find_associated_process(&parent_ident, gemini_def)
        .expect("find_associated_process succeeds");
    assert!(
        associated.is_some(),
        "find_associated_process can adopt a valid GeminiAppLauncher.exe companion"
    );
    assert_eq!(associated.unwrap().pid, 1000);
}

#[test]
fn test_phase3_4_gemini_launch_application_delegates_to_main_gemini_process() {
    let temp_dir = TempTestDir::new("gemini_launch_delegates");
    let gemini_dir = temp_dir.path().join("Google").join("Gemini");
    std::fs::create_dir_all(&gemini_dir).expect("create temp Gemini dir");
    let launcher_exe_path = gemini_dir.join("GeminiAppLauncher.exe");
    std::fs::write(&launcher_exe_path, b"MZ").expect("write temp GeminiAppLauncher.exe");
    let launcher_exe_str = launcher_exe_path.to_string_lossy().to_string();

    let mock = Arc::new(MockWindowsProcessLauncher::new(1000, true, 1000));
    mock.image_paths
        .lock()
        .unwrap()
        .insert(1000, launcher_exe_str.clone());
    mock.creation_times.lock().unwrap().insert(1000, 1000);
    mock.running_pids.lock().unwrap().insert(1000);

    // Mock spawning GeminiAppLauncher.exe returns PID 1000
    *mock.spawn_result.lock().unwrap() = Ok(1000);

    // Launcher delegates to persistent main process Gemini.exe (PID 2000)
    mock.add_child(
        1000,
        2000,
        1050,
        "C:\\Users\\Mock\\AppData\\Local\\Google\\Gemini\\app-1.19.0\\Gemini.exe",
    );

    let runtime = WindowsRuntime::with_launcher(mock.clone());
    let app = InstalledApplication {
        provider_id: ProviderId::Gemini,
        display_name: "Gemini".to_string(),
        version: Some("1.19.0".to_string()),
        launch_type: LaunchType::WindowsApp,
        executable_path: launcher_exe_str,
        launch_args: vec![],
        icon_path: None,
        package_id: None,
    };

    let result = runtime
        .launch_application(&app)
        .expect("launch_application succeeds");
    assert_eq!(result.status, LaunchStatus::Running);
    let proc = result.process.expect("Process identity must be returned");
    assert_eq!(proc.pid, 2000);
    assert_eq!(proc.process_name, "Gemini.exe");
    assert_eq!(proc.ownership, ProcessOwnership::StartedByAIHub);
}

#[test]
fn test_phase3_4_gemini_launch_application_launcher_only_adopts_launcher() {
    let temp_dir = TempTestDir::new("gemini_launch_only");
    let gemini_dir = temp_dir.path().join("Google").join("Gemini");
    std::fs::create_dir_all(&gemini_dir).expect("create temp Gemini dir");
    let launcher_exe_path = gemini_dir.join("GeminiAppLauncher.exe");
    std::fs::write(&launcher_exe_path, b"MZ").expect("write temp GeminiAppLauncher.exe");
    let launcher_exe_str = launcher_exe_path.to_string_lossy().to_string();

    let mock = Arc::new(MockWindowsProcessLauncher::new(1000, true, 1000));
    mock.image_paths
        .lock()
        .unwrap()
        .insert(1000, launcher_exe_str.clone());
    mock.creation_times.lock().unwrap().insert(1000, 1000);
    mock.running_pids.lock().unwrap().insert(1000);

    // Mock spawning returns PID 1000, and launcher stays alive
    *mock.spawn_result.lock().unwrap() = Ok(1000);

    let runtime = WindowsRuntime::with_launcher(mock.clone());
    let app = InstalledApplication {
        provider_id: ProviderId::Gemini,
        display_name: "Gemini".to_string(),
        version: Some("1.19.0".to_string()),
        launch_type: LaunchType::WindowsApp,
        executable_path: launcher_exe_str,
        launch_args: vec![],
        icon_path: None,
        package_id: None,
    };

    let result = runtime
        .launch_application(&app)
        .expect("launch_application handles launcher alone");
    assert_eq!(result.status, LaunchStatus::Running);
    let proc = result.process.expect("Process identity must be returned");
    assert_eq!(proc.pid, 1000);
    assert_eq!(proc.process_name, "GeminiAppLauncher.exe");
    assert_eq!(proc.ownership, ProcessOwnership::StartedByAIHub);
}

#[test]
fn test_phase3_4_gemini_stop_process_terminates_owned_launcher() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(1000, true, 1000));
    mock.image_paths.lock().unwrap().insert(
        1000,
        "C:\\Users\\HP\\AppData\\Local\\Google\\Gemini\\GeminiAppLauncher.exe".to_string(),
    );
    mock.creation_times.lock().unwrap().insert(1000, 1000);
    mock.running_pids.lock().unwrap().insert(1000);

    let runtime = WindowsRuntime::with_launcher(mock.clone());
    let shim_proc = ProcessIdentity {
        pid: 1000,
        process_name: "GeminiAppLauncher.exe".to_string(),
        start_time_ms: Some(1000),
        start_time_ticks: Some(1000),
        executable_path: Some(
            "C:\\Users\\HP\\AppData\\Local\\Google\\Gemini\\GeminiAppLauncher.exe".to_string(),
        ),
        ownership: ProcessOwnership::StartedByAIHub,
    };

    let res = runtime.stop_process(&shim_proc, 1, true);
    assert!(
        res.is_ok(),
        "stop_process must terminate owned launcher PID 1000"
    );
    let term_pids = mock.terminated_pids.lock().unwrap();
    assert!(
        term_pids.contains(&1000) || !mock.running_pids.lock().unwrap().contains(&1000),
        "PID 1000 must be terminated or stopped"
    );
}

#[test]
fn test_independently_launched_companion_discovery() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(2000, true, 2000));
    mock.image_paths.lock().unwrap().insert(
        2000,
        "C:\\Users\\HP\\AppData\\Local\\Google\\Gemini\\app-1.19.0\\Gemini.exe".to_string(),
    );
    mock.creation_times.lock().unwrap().insert(2000, 2000);
    mock.running_pids.lock().unwrap().insert(2000);

    // Independently launched companion daemon (not in child_processes!)
    mock.image_paths.lock().unwrap().insert(
        1000,
        "C:\\Users\\HP\\AppData\\Local\\Google\\Gemini\\GeminiAppLauncher.exe".to_string(),
    );
    mock.creation_times.lock().unwrap().insert(1000, 1500);
    mock.running_pids.lock().unwrap().insert(1000);

    let runtime = WindowsRuntime::with_launcher(mock.clone());
    let fleet = runtime
        .find_process_fleet(2000, Some(2000))
        .expect("find_process_fleet succeeds");
    assert!(
        fleet.contains(&1000),
        "Directory-rooted discovery must identify independent companion PID 1000"
    );
}

#[test]
fn test_gemini_app_launcher_classification() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(1000, true, 1000));
    mock.image_paths.lock().unwrap().insert(
        1000,
        "C:\\Users\\HP\\AppData\\Local\\Google\\Gemini\\GeminiAppLauncher.exe".to_string(),
    );
    mock.running_pids.lock().unwrap().insert(1000);

    assert!(
        !mock.is_helper_process(1000),
        "GeminiAppLauncher must not be classified as a helper process"
    );
    assert!(
        !WindowsRuntime::is_launcher_shim_name("GeminiAppLauncher.exe"),
        "GeminiAppLauncher must not be classified as a transient bootstrap shim"
    );
    assert!(
        WindowsRuntime::main_candidates_for_provider(ProviderId::Gemini)
            .contains(&"GeminiAppLauncher.exe".to_string()),
        "GeminiAppLauncher must be a recognized main candidate for Gemini"
    );
}

#[test]
fn test_unrelated_process_with_matching_name_rejected_by_directory_root() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(2000, true, 2000));
    mock.image_paths.lock().unwrap().insert(
        2000,
        "C:\\Users\\HP\\AppData\\Local\\Google\\Gemini\\app-1.19.0\\Gemini.exe".to_string(),
    );
    mock.creation_times.lock().unwrap().insert(2000, 2000);
    mock.running_pids.lock().unwrap().insert(2000);

    // Process with name Gemini.exe in completely unrelated folder
    mock.image_paths
        .lock()
        .unwrap()
        .insert(5000, "C:\\Unrelated\\OtherApp\\Gemini.exe".to_string());
    mock.creation_times.lock().unwrap().insert(5000, 2100);
    mock.running_pids.lock().unwrap().insert(5000);

    let runtime = WindowsRuntime::with_launcher(mock.clone());
    let fleet = runtime
        .find_process_fleet(2000, Some(2000))
        .expect("fleet discovery");
    assert!(
        !fleet.contains(&5000),
        "Unrelated process PID 5000 must NOT be included in fleet"
    );

    let registry = ProviderRegistry::new();
    let gemini_def = registry.get(ProviderId::Gemini).unwrap();
    let unrelated_ident = ProcessIdentity {
        pid: 5000,
        process_name: "Gemini.exe".to_string(),
        start_time_ms: Some(2100),
        start_time_ticks: Some(2100),
        executable_path: Some(
            "C:\\Users\\HP\\AppData\\Local\\Google\\Gemini\\app-1.19.0\\Gemini.exe".to_string(),
        ),
        ownership: ProcessOwnership::StartedByAIHub,
    };
    let val_res = runtime.validate_process(&unrelated_ident, gemini_def);
    assert!(
        val_res.is_err(),
        "validate_process must reject PID 5000 whose actual path is unrelated"
    );
}

#[test]
fn test_inaccessible_process_metadata_prevents_unverified_stopped_state() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(2000, true, 2000));
    mock.image_paths.lock().unwrap().insert(
        2000,
        "C:\\Users\\HP\\AppData\\Local\\Google\\Gemini\\app-1.19.0\\Gemini.exe".to_string(),
    );
    mock.creation_times.lock().unwrap().insert(2000, 2000);
    mock.running_pids.lock().unwrap().insert(2000);

    // Simulate inaccessible metadata (e.g. AccessDenied)
    mock.inaccessible_metadata_pids.lock().unwrap().insert(2000);

    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::Gemini).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Running;
        managed.process = Some(ProcessIdentity {
            pid: 2000,
            process_name: "Gemini.exe".to_string(),
            start_time_ms: Some(2000),
            start_time_ticks: Some(2000),
            executable_path: Some(
                "C:\\Users\\HP\\AppData\\Local\\Google\\Gemini\\app-1.19.0\\Gemini.exe".to_string(),
            ),
            ownership: ProcessOwnership::StartedByAIHub,
        });
        managed.last_state_change_ms = 1_000_000;
    }

    let res = manager.stop_provider(ProviderId::Gemini);
    assert!(
        res.is_err(),
        "Stop must fail when metadata is inaccessible and exit cannot be verified"
    );

    let apps = manager.managed_apps.read().unwrap();
    let managed = apps.get(&ProviderId::Gemini).unwrap();
    assert_ne!(
        managed.lifecycle_state,
        ApplicationLifecycleState::Installed,
        "Must NOT report Installed when process metadata is inaccessible"
    );
}

#[test]
fn test_partial_shutdown_and_failed_termination_records_error_and_diagnostics() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(2000, true, 2000));
    mock.image_paths.lock().unwrap().insert(
        2000,
        "C:\\Users\\HP\\AppData\\Local\\Google\\Gemini\\app-1.19.0\\Gemini.exe".to_string(),
    );
    mock.creation_times.lock().unwrap().insert(2000, 2000);
    mock.running_pids.lock().unwrap().insert(2000);

    // Companion daemon PID 1000
    mock.image_paths.lock().unwrap().insert(
        1000,
        "C:\\Users\\HP\\AppData\\Local\\Google\\Gemini\\GeminiAppLauncher.exe".to_string(),
    );
    mock.creation_times.lock().unwrap().insert(1000, 1000);
    mock.running_pids.lock().unwrap().insert(1000);

    // Main process exits on close, but companion PID 1000 refuses close and force termination fails (e.g. Access Denied)
    mock.set_ignore_close(2000, false);
    mock.set_ignore_close(1000, true);
    mock.set_refuse_terminate(1000, true);

    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    // Disable force termination
    manager
        .update_runtime_settings(RuntimeSettings {
            resource_saver_mode: false,
            confirm_before_switching: false,
            graceful_shutdown_timeout_secs: 1,
            allow_force_termination: false,
            auto_start_on_boot: false,
            metrics_polling_interval_secs: 5,
        })
        .unwrap();

    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::Gemini).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Running;
        managed.process = Some(ProcessIdentity {
            pid: 2000,
            process_name: "Gemini.exe".to_string(),
            start_time_ms: Some(2000),
            start_time_ticks: Some(2000),
            executable_path: Some(
                "C:\\Users\\HP\\AppData\\Local\\Google\\Gemini\\app-1.19.0\\Gemini.exe".to_string(),
            ),
            ownership: ProcessOwnership::StartedByAIHub,
        });
        managed.last_state_change_ms = 1_000_000;
    }

    let err = manager.stop_provider(ProviderId::Gemini);
    assert!(
        err.is_err(),
        "Must report error when companion remains alive"
    );

    let apps = manager.managed_apps.read().unwrap();
    let managed = apps.get(&ProviderId::Gemini).unwrap();
    assert_eq!(managed.lifecycle_state, ApplicationLifecycleState::Error);
    let diag = managed.shutdown_diagnostics.as_ref().expect("diagnostics");
    assert_eq!(diag.shutdown_stage, "incomplete");
    assert!(diag.remaining_pids.contains(&1000));
    assert_eq!(diag.remaining_process_count, 1);
}

#[test]
fn test_gui_closure_alone_does_not_imply_successful_shutdown() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(2000, true, 2000));
    mock.image_paths.lock().unwrap().insert(
        2000,
        "C:\\Users\\HP\\AppData\\Local\\Google\\Gemini\\app-1.19.0\\Gemini.exe".to_string(),
    );
    mock.creation_times.lock().unwrap().insert(2000, 2000);
    mock.running_pids.lock().unwrap().insert(2000);

    // Top-level window is closed
    mock.set_window_visible(2000, false);

    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::Gemini).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Running;
        managed.process = Some(ProcessIdentity {
            pid: 2000,
            process_name: "Gemini.exe".to_string(),
            start_time_ms: Some(2000),
            start_time_ticks: Some(2000),
            executable_path: Some(
                "C:\\Users\\HP\\AppData\\Local\\Google\\Gemini\\app-1.19.0\\Gemini.exe".to_string(),
            ),
            ownership: ProcessOwnership::StartedByAIHub,
        });
        managed.last_state_change_ms = 1_000_000;
    }

    let state = manager.get_provider_state(ProviderId::Gemini).unwrap();
    assert_eq!(
        state.lifecycle_state,
        ApplicationLifecycleState::Running,
        "GUI window closure alone must NOT mark provider as Stopped or Installed"
    );
    let diag = state.shutdown_diagnostics.as_ref().expect("diagnostics");
    assert!(diag.window_closed);
    assert!(diag.main_alive);
}

#[test]
fn test_windows_runtime_stop_process_fleet_persists_when_main_exits_immediately() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(2000, true, 2000));
    mock.image_paths.lock().unwrap().insert(
        2000,
        "C:\\Users\\HP\\AppData\\Local\\Google\\Gemini\\app-1.19.0\\Gemini.exe".to_string(),
    );
    mock.creation_times.lock().unwrap().insert(2000, 2000);
    mock.running_pids.lock().unwrap().insert(2000);

    // Companion daemon PID 1000
    mock.image_paths.lock().unwrap().insert(
        1000,
        "C:\\Users\\HP\\AppData\\Local\\Google\\Gemini\\GeminiAppLauncher.exe".to_string(),
    );
    mock.creation_times.lock().unwrap().insert(1000, 1000);
    mock.running_pids.lock().unwrap().insert(1000);

    // Main process exits on close, companion ignores close
    mock.set_ignore_close(2000, false);
    mock.set_ignore_close(1000, true);

    let runtime = WindowsRuntime::with_launcher(mock.clone());
    let proc = ProcessIdentity {
        pid: 2000,
        process_name: "Gemini.exe".to_string(),
        start_time_ms: Some(2000),
        start_time_ticks: Some(2000),
        executable_path: Some(
            "C:\\Users\\HP\\AppData\\Local\\Google\\Gemini\\app-1.19.0\\Gemini.exe".to_string(),
        ),
        ownership: ProcessOwnership::StartedByAIHub,
    };

    // When allow_force is true, companion daemon is force-terminated when it ignores close
    let res = runtime.stop_process(&proc, 1, true);
    assert!(
        res.is_ok(),
        "Stop process should succeed when force-escalation is permitted"
    );
    assert!(
        mock.terminated_pids.lock().unwrap().contains(&1000),
        "Companion PID 1000 must be force-terminated"
    );
}

#[test]
fn test_find_running_process_rejects_unrelated_process_with_matching_name() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(7777, true, 5000));
    // Unrelated Gemini.exe running in a different folder
    mock.image_paths
        .lock()
        .unwrap()
        .insert(7777, "C:\\UnrelatedVendor\\Gemini.exe".to_string());
    mock.creation_times.lock().unwrap().insert(7777, 5000);
    mock.running_pids.lock().unwrap().insert(7777);

    let runtime = WindowsRuntime::with_launcher(mock.clone());
    let registry = ProviderRegistry::new();
    let provider = registry.get(ProviderId::Gemini).unwrap();

    let found = runtime.find_running_process(provider).unwrap();
    assert!(
        found.is_none(),
        "find_running_process must reject candidate running from unrelated directory"
    );
}

#[test]
fn test_pid_reuse_with_surviving_companion_daemon_escalates_and_terminates() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(2000, true, 2000));
    // Main process was PID 2000, but is now PID reused by an unrelated process with different ticks
    mock.image_paths
        .lock()
        .unwrap()
        .insert(2000, "C:\\Windows\\System32\\notepad.exe".to_string());
    mock.creation_times.lock().unwrap().insert(2000, 9999); // different ticks!
    mock.running_pids.lock().unwrap().insert(2000);

    // Companion daemon PID 1000 is still alive in the Gemini directory
    mock.image_paths.lock().unwrap().insert(
        1000,
        "C:\\Users\\HP\\AppData\\Local\\Google\\Gemini\\GeminiAppLauncher.exe".to_string(),
    );
    mock.creation_times.lock().unwrap().insert(1000, 1000);
    mock.running_pids.lock().unwrap().insert(1000);
    mock.set_ignore_close(1000, false); // Exits on close

    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::Gemini).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Running;
        managed.process = Some(ProcessIdentity {
            pid: 2000,
            process_name: "Gemini.exe".to_string(),
            start_time_ms: Some(2000),
            start_time_ticks: Some(2000), // Original ticks was 2000
            executable_path: Some(
                "C:\\Users\\HP\\AppData\\Local\\Google\\Gemini\\app-1.19.0\\Gemini.exe".to_string(),
            ),
            ownership: ProcessOwnership::StartedByAIHub,
        });
        managed.last_state_change_ms = 1_000_000;
    }

    let res = manager.stop_provider(ProviderId::Gemini);
    assert!(
        res.is_ok(),
        "Stop provider should cleanly handle PID reuse and terminate companion daemon"
    );
    // Verify companion PID 1000 received close message
    assert!(
        mock.close_messages.lock().unwrap().contains(&1000),
        "Companion PID 1000 must be closed"
    );
    // Verify state transitioned to Installed
    let state = manager.get_provider_state(ProviderId::Gemini).unwrap();
    assert_eq!(state.lifecycle_state, ApplicationLifecycleState::Installed);
}

#[cfg(windows)]
#[test]
fn test_live_windows_controlled_disposable_process_lifecycle() {
    use crate::runtime::windows::OsWindowsLauncher;

    let launcher = Arc::new(OsWindowsLauncher::default());

    // 1. Spawn a dedicated, disposable test process.
    // Use cmd.exe /c ping 127.0.0.1 -n 30 >nul which runs for ~30s non-destructively
    let exe = "C:\\Windows\\System32\\cmd.exe";
    let args = vec!["/c".to_string(), "ping 127.0.0.1 -n 30 >nul".to_string()];

    let pid = match launcher.spawn(exe, &args) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("Skipping live process test: could not spawn disposable process: {e:?}");
            return;
        }
    };
    assert!(pid > 0, "Spawned PID must be valid");

    // 2. Query process state
    let is_running = launcher.is_running(pid, None);
    assert!(
        is_running,
        "Spawned disposable process should be reported as running"
    );

    let creation_time = launcher.get_process_creation_time(pid);
    assert!(
        creation_time.is_ok(),
        "Process creation time must be retrievable"
    );
    let ticks = creation_time.unwrap();
    assert!(
        ticks > 0,
        "Process creation ticks must be greater than zero"
    );

    let image_path = launcher.get_process_image_path(pid);
    assert!(image_path.is_ok(), "Process image path must be retrievable");
    let path_str = image_path.unwrap().to_lowercase();
    assert!(
        path_str.contains("cmd.exe"),
        "Image path should resolve to cmd.exe"
    );

    // 3. Verify self-protection logic
    let current_pid = std::process::id();
    assert_ne!(pid, current_pid, "Disposable test PID must not be self PID");

    // 4. Controlled termination of disposable process
    let term_res = launcher.terminate_process(pid);
    assert!(
        term_res.is_ok(),
        "Controlled termination of disposable process must succeed"
    );

    // Allow kernel to reap process
    std::thread::sleep(std::time::Duration::from_millis(200));

    // Verify it is no longer running
    let still_running = launcher.is_running(pid, Some(ticks));
    assert!(
        !still_running,
        "Disposable process must be verified terminated"
    );
}

#[test]
fn test_scenario_2_claude_close_to_tray_mandatory_force_termination() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(25000, true, 2000));
    let claude_exe =
        "C:\\Program Files\\WindowsApps\\AnthropicPBC.Claude_0.9.1_x64__7cgc1nefm1m10\\Claude.exe";
    mock.image_paths
        .lock()
        .unwrap()
        .insert(25000, claude_exe.to_string());
    mock.add_helper(25000, 25005, 2100, claude_exe);

    // Both Claude main and renderer/helper intercept WM_CLOSE and stay alive (Electron hide-to-tray)
    mock.set_ignore_close(25000, true);
    mock.set_ignore_close(25005, true);

    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::Claude).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Running;
        managed.process = Some(ProcessIdentity {
            pid: 25000,
            process_name: "Claude.exe".to_string(),
            start_time_ms: Some(2000),
            start_time_ticks: Some(2000),
            executable_path: Some(claude_exe.to_string()),
            ownership: ProcessOwnership::StartedByAIHub,
        });
        managed.last_state_change_ms = 1_000_000;
    }

    // Stop Claude: WM_CLOSE fails to terminate fleet -> immediate mandatory force termination
    let stopped = manager
        .stop_provider(ProviderId::Claude)
        .expect("mandatory force termination must succeed for Claude");
    assert_eq!(
        stopped.lifecycle_state,
        ApplicationLifecycleState::Installed
    );
    assert!(stopped.process.is_none());

    let terminated = mock.terminated_pids.lock().unwrap();
    assert!(
        terminated.contains(&25000),
        "Claude main PID 25000 must be force-terminated"
    );
    assert!(
        terminated.contains(&25005),
        "Claude companion PID 25005 must be force-terminated"
    );

    let diag = stopped.shutdown_diagnostics.expect("diagnostics present");
    assert_eq!(diag.shutdown_stage, "completed");
    assert_eq!(diag.graceful_result, "timed_out");
    assert_eq!(diag.force_result, Some("succeeded".to_string()));
    assert_eq!(diag.remaining_process_count, 0);
}

#[test]
fn test_scenario_4_and_5_kimi_stale_pid_and_pid_reuse_rejected() {
    // Test 1: Stale daemon PID (PID does not exist in OS)
    let mock = Arc::new(MockWindowsProcessLauncher::new(30000, true, 3000));
    let kimi_exe = "C:\\Users\\HP\\AppData\\Local\\Programs\\Kimi\\Kimi.exe";
    mock.image_paths
        .lock()
        .unwrap()
        .insert(30000, kimi_exe.to_string());

    // Daemon PID 30050 in mock is NOT running
    let temp_dir = std::env::temp_dir();
    let test_daemon_dir = temp_dir.join("test_kimi_stale_daemon");
    let _ = std::fs::create_dir_all(&test_daemon_dir);
    let test_pid_file = test_daemon_dir.join("daemon.pid");
    std::fs::write(&test_pid_file, "30050").unwrap();

    // Stale PID 30050 is not in running_pids -> must return None
    let discovered = WindowsRuntime::discover_kimi_webbridge_daemon_from_path(
        &*mock,
        30000,
        Some(3000),
        Some(&test_pid_file),
    );
    assert!(discovered.is_none(), "Stale PID file must return None");

    // Test 2: PID reuse / Pre-existing daemon with ticks < parent ticks
    mock.running_pids.lock().unwrap().insert(30050);
    mock.image_paths.lock().unwrap().insert(
        30050,
        "C:\\Users\\HP\\.kimi-webbridge\\bin\\kimi-webbridge.exe".to_string(),
    );
    // Started at tick 2000, but parent started at 3000 -> started BEFORE parent (reused PID or unrelated daemon)
    mock.creation_times.lock().unwrap().insert(30050, 2000);

    let discovered_reused = WindowsRuntime::discover_kimi_webbridge_daemon_from_path(
        &*mock,
        30000,
        Some(3000),
        Some(&test_pid_file),
    );
    assert!(
        discovered_reused.is_none(),
        "Daemon started before parent (PID reuse) must be rejected"
    );

    // Test 3: PID running but image is NOT kimi-webbridge.exe
    mock.creation_times.lock().unwrap().insert(30050, 3500);
    mock.image_paths
        .lock()
        .unwrap()
        .insert(30050, "C:\\Windows\\System32\\svchost.exe".to_string());
    let discovered_wrong_img = WindowsRuntime::discover_kimi_webbridge_daemon_from_path(
        &*mock,
        30000,
        Some(3000),
        Some(&test_pid_file),
    );
    assert!(
        discovered_wrong_img.is_none(),
        "Daemon with wrong image path must be rejected"
    );

    // Test 4: Genuine authorized daemon (ticks >= parent ticks, correct image)
    mock.image_paths.lock().unwrap().insert(
        30050,
        "C:\\Users\\HP\\.kimi-webbridge\\bin\\kimi-webbridge.exe".to_string(),
    );
    let discovered_valid = WindowsRuntime::discover_kimi_webbridge_daemon_from_path(
        &*mock,
        30000,
        Some(3000),
        Some(&test_pid_file),
    );
    assert!(
        discovered_valid.is_some(),
        "Valid session daemon must be discovered"
    );
    let pid = discovered_valid.unwrap();
    assert_eq!(pid, 30050);

    let _ = std::fs::remove_dir_all(&test_daemon_dir);
}

#[test]
fn test_scenario_8_gemini_crashpad_companion_cleanup() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(2000, true, 2000));
    let gemini_exe = "C:\\Users\\HP\\AppData\\Local\\Google\\Gemini\\app-1.19.0\\Gemini.exe";
    let crashpad_exe =
        "C:\\Users\\HP\\AppData\\Local\\Google\\Gemini\\app-1.19.0\\GeminiCrashpadHandler.exe";
    let launcher_exe = "C:\\Users\\HP\\AppData\\Local\\Google\\Gemini\\GeminiAppLauncher.exe";

    mock.image_paths
        .lock()
        .unwrap()
        .insert(2000, gemini_exe.to_string());
    mock.image_paths
        .lock()
        .unwrap()
        .insert(2010, crashpad_exe.to_string());
    mock.image_paths
        .lock()
        .unwrap()
        .insert(1000, launcher_exe.to_string());

    mock.creation_times.lock().unwrap().insert(2000, 2000);
    mock.creation_times.lock().unwrap().insert(2010, 2010);
    mock.creation_times.lock().unwrap().insert(1000, 1900);

    mock.running_pids.lock().unwrap().insert(2000);
    mock.running_pids.lock().unwrap().insert(2010);
    mock.running_pids.lock().unwrap().insert(1000);

    mock.add_helper(2000, 2010, 2010, crashpad_exe);
    mock.add_helper(2000, 1000, 1900, launcher_exe);

    // Crashpad handler ignores WM_CLOSE (it has no top-level window)
    mock.set_ignore_close(2010, true);

    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::Gemini).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Running;
        managed.process = Some(ProcessIdentity {
            pid: 2000,
            process_name: "Gemini.exe".to_string(),
            start_time_ms: Some(2000),
            start_time_ticks: Some(2000),
            executable_path: Some(gemini_exe.to_string()),
            ownership: ProcessOwnership::StartedByAIHub,
        });
        managed.last_state_change_ms = 1_000_000;
    }

    let stopped = manager
        .stop_provider(ProviderId::Gemini)
        .expect("stopping Gemini must clean up persistent companions");
    assert_eq!(
        stopped.lifecycle_state,
        ApplicationLifecycleState::Installed
    );

    let terminated = mock.terminated_pids.lock().unwrap();
    assert!(
        terminated.contains(&2010),
        "Crashpad handler PID 2010 must be cleaned up"
    );
}

#[test]
fn test_scenario_19_20_grok_and_perplexity_shutdown() {
    // Grok clean shutdown under mandatory force escalation contract
    let mock_grok = Arc::new(MockWindowsProcessLauncher::new(40000, true, 4000));
    let grok_exe = "C:\\Program Files\\Grok\\Grok.exe";
    mock_grok
        .image_paths
        .lock()
        .unwrap()
        .insert(40000, grok_exe.to_string());
    let runtime_grok = Box::new(WindowsRuntime::with_launcher(mock_grok.clone()));
    let manager_grok = AppLifecycleManager::new(runtime_grok);

    {
        let mut apps = manager_grok.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::Grok).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Running;
        managed.process = Some(ProcessIdentity {
            pid: 40000,
            process_name: "Grok.exe".to_string(),
            start_time_ms: Some(4000),
            start_time_ticks: Some(4000),
            executable_path: Some(grok_exe.to_string()),
            ownership: ProcessOwnership::StartedByAIHub,
        });
    }

    let stopped_grok = manager_grok
        .stop_provider(ProviderId::Grok)
        .expect("Grok stop succeeds");
    assert_eq!(
        stopped_grok.lifecycle_state,
        ApplicationLifecycleState::Installed
    );

    // Perplexity (Comet) clean shutdown
    let mock_perp = Arc::new(MockWindowsProcessLauncher::new(50000, true, 5000));
    let comet_exe = "C:\\Users\\HP\\AppData\\Local\\Perplexity\\Comet\\Application\\comet.exe";
    mock_perp
        .image_paths
        .lock()
        .unwrap()
        .insert(50000, comet_exe.to_string());
    let runtime_perp = Box::new(WindowsRuntime::with_launcher(mock_perp.clone()));
    let manager_perp = AppLifecycleManager::new(runtime_perp);

    {
        let mut apps = manager_perp.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::Perplexity).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Running;
        managed.process = Some(ProcessIdentity {
            pid: 50000,
            process_name: "comet.exe".to_string(),
            start_time_ms: Some(5000),
            start_time_ticks: Some(5000),
            executable_path: Some(comet_exe.to_string()),
            ownership: ProcessOwnership::StartedByAIHub,
        });
    }

    let stopped_perp = manager_perp
        .stop_provider(ProviderId::Perplexity)
        .expect("Perplexity stop succeeds");
    assert_eq!(
        stopped_perp.lifecycle_state,
        ApplicationLifecycleState::Installed
    );
}

#[test]
fn test_scenario_1_chatgpt_close_to_tray_mandatory_force_termination() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(21000, true, 2000));
    let chatgpt_exe = "C:\\Program Files\\WindowsApps\\OpenAI.ChatGPT-Desktop_1.2026.190.0_x64__2p2nqsd0c76g0\\app\\ChatGPT Classic.exe";
    mock.image_paths
        .lock()
        .unwrap()
        .insert(21000, chatgpt_exe.to_string());
    mock.add_helper(21000, 21005, 2100, chatgpt_exe);
    mock.add_helper(21000, 21010, 2200, chatgpt_exe);

    // ChatGPT Electron intercepts WM_CLOSE (hide-to-tray)
    mock.set_ignore_close(21000, true);
    mock.set_ignore_close(21005, true);
    mock.set_ignore_close(21010, true);

    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::ChatGPT).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Running;
        managed.process = Some(ProcessIdentity {
            pid: 21000,
            process_name: "ChatGPT Classic.exe".to_string(),
            start_time_ms: Some(2000),
            start_time_ticks: Some(2000),
            executable_path: Some(chatgpt_exe.to_string()),
            ownership: ProcessOwnership::StartedByAIHub,
        });
        managed.last_state_change_ms = 1_000_000;
    }

    let stopped = manager
        .stop_provider(ProviderId::ChatGPT)
        .expect("mandatory force termination must succeed for ChatGPT");
    assert_eq!(
        stopped.lifecycle_state,
        ApplicationLifecycleState::Installed
    );
    assert!(stopped.process.is_none());

    let terminated = mock.terminated_pids.lock().unwrap();
    assert!(
        terminated.contains(&21000),
        "ChatGPT main PID 21000 must be force-terminated"
    );
    assert!(
        terminated.contains(&21005),
        "ChatGPT companion PID 21005 must be force-terminated"
    );
    assert!(
        terminated.contains(&21010),
        "ChatGPT companion PID 21010 must be force-terminated"
    );

    let diag = stopped.shutdown_diagnostics.expect("diagnostics present");
    assert_eq!(diag.shutdown_stage, "completed");
    assert_eq!(diag.graceful_result, "timed_out");
    assert_eq!(diag.force_result, Some("succeeded".to_string()));
    assert_eq!(diag.remaining_process_count, 0);
}

#[test]
fn test_scenario_9_perplexity_comet_identity_validation() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(51000, true, 5000));
    let genuine_comet = "C:\\Users\\HP\\AppData\\Local\\Perplexity\\Comet\\Application\\comet.exe";
    let fake_comet = "C:\\Tools\\Apache\\comet.exe";

    mock.image_paths
        .lock()
        .unwrap()
        .insert(51000, genuine_comet.to_string());
    mock.image_paths
        .lock()
        .unwrap()
        .insert(52000, fake_comet.to_string());
    mock.creation_times.lock().unwrap().insert(51000, 5000);
    mock.creation_times.lock().unwrap().insert(52000, 5000);
    mock.running_pids.lock().unwrap().insert(51000);
    mock.running_pids.lock().unwrap().insert(52000);

    let runtime = WindowsRuntime::with_launcher(mock.clone());
    let provider = ProviderRegistry::new()
        .get(ProviderId::Perplexity)
        .unwrap()
        .clone();

    // Genuine comet inside AppData\Local\Perplexity must be validated
    let genuine_proc = ProcessIdentity {
        pid: 51000,
        process_name: "comet.exe".to_string(),
        start_time_ms: Some(5000),
        start_time_ticks: Some(5000),
        executable_path: Some(genuine_comet.to_string()),
        ownership: ProcessOwnership::StartedByAIHub,
    };
    assert!(
        runtime.validate_process(&genuine_proc, &provider).unwrap(),
        "Genuine Perplexity Comet executable must be validated"
    );

    // Unrelated Apache comet outside Perplexity directory must be rejected
    let fake_proc = ProcessIdentity {
        pid: 52000,
        process_name: "comet.exe".to_string(),
        start_time_ms: Some(5000),
        start_time_ticks: Some(5000),
        executable_path: Some(fake_comet.to_string()),
        ownership: ProcessOwnership::StartedByAIHub,
    };
    assert!(
        runtime.validate_process(&fake_proc, &provider).is_err(),
        "Generic/unrelated comet executable must be rejected"
    );
}

#[test]
fn test_scenario_10_access_denied_termination() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(60000, true, 6000));
    let app_exe = "C:\\Program Files\\Grok\\Grok.exe";
    mock.image_paths
        .lock()
        .unwrap()
        .insert(60000, app_exe.to_string());
    mock.set_ignore_close(60000, true);
    // Simulate Windows Error 5 Access Denied on terminate_process
    mock.refuse_terminate_for_pids.lock().unwrap().insert(60000);

    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::Grok).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Running;
        managed.process = Some(ProcessIdentity {
            pid: 60000,
            process_name: "Grok.exe".to_string(),
            start_time_ms: Some(6000),
            start_time_ticks: Some(6000),
            executable_path: Some(app_exe.to_string()),
            ownership: ProcessOwnership::StartedByAIHub,
        });
    }

    let stop_res = manager.stop_provider(ProviderId::Grok);
    assert!(
        stop_res.is_err(),
        "Access denied termination must report error"
    );

    let state = manager.get_provider_state(ProviderId::Grok).unwrap();
    assert_eq!(state.lifecycle_state, ApplicationLifecycleState::Error);
    let diag = state
        .shutdown_diagnostics
        .expect("shutdown diagnostics present");
    assert_eq!(diag.shutdown_stage, "incomplete");
    assert!(diag.remaining_process_count > 0);
}

#[test]
fn test_scenario_11_process_metadata_unavailable() {
    let mock = Arc::new(MockWindowsProcessLauncher::new(65000, true, 6500));
    // PID is running in OS, but get_process_image_path fails due to access denied / metadata unavailable
    mock.running_pids.lock().unwrap().insert(65000);
    mock.inaccessible_metadata_pids
        .lock()
        .unwrap()
        .insert(65000);

    let runtime = WindowsRuntime::with_launcher(mock.clone());
    let provider = ProviderRegistry::new()
        .get(ProviderId::ChatGPT)
        .unwrap()
        .clone();

    let proc = ProcessIdentity {
        pid: 65000,
        process_name: "ChatGPT Classic.exe".to_string(),
        start_time_ms: Some(6500),
        start_time_ticks: Some(6500),
        executable_path: None,
        ownership: ProcessOwnership::StartedByAIHub,
    };

    let outcome = runtime.validate_process(&proc, &provider);
    assert!(
        outcome.is_err(),
        "Unavailable process metadata must return error rather than false positive"
    );
}

#[test]
fn test_scenario_18_resource_saver_enforced_switching() {
    let temp_dir = TempTestDir::new("resource_saver_switch");
    let perp_dir = temp_dir
        .path()
        .join("Perplexity")
        .join("Comet")
        .join("Application");
    std::fs::create_dir_all(&perp_dir).expect("create temp Perplexity dir");
    let perp_exe_path = perp_dir.join("comet.exe");
    std::fs::write(&perp_exe_path, b"MZ").expect("write temp comet.exe");
    let perp_exe = perp_exe_path.to_string_lossy().to_string();

    let mock = Arc::new(MockWindowsProcessLauncher::new(70000, true, 7000));
    let grok_exe = "C:\\Program Files\\Grok\\Grok.exe";
    mock.image_paths
        .lock()
        .unwrap()
        .insert(70000, grok_exe.to_string());
    mock.image_paths
        .lock()
        .unwrap()
        .insert(71000, perp_exe.clone());
    mock.creation_times.lock().unwrap().insert(70000, 7000);
    mock.creation_times.lock().unwrap().insert(71000, 7100);
    mock.running_pids.lock().unwrap().insert(70000);

    // Mock Perplexity discovery so detect_application succeeds
    mock.discovery_results
        .lock()
        .unwrap()
        .push(ProviderDiscoveryResult {
            provider_id: ProviderId::Perplexity,
            status: DiscoveryStatus::Confirmed,
            match_confidence: crate::domain::discovery::MatchConfidence::Confirmed,
            source: Some(crate::domain::discovery::ApplicationSource::WindowsApp),
            matched_package: Some("comet.exe".to_string()),
            version: Some("1.0.0".to_string()),
            executable_path: Some(perp_exe.to_string()),
            details: None,
        });
    mock.spawn_result.lock().unwrap().clone_from(&Ok(71000));

    let runtime = Box::new(WindowsRuntime::with_launcher(mock.clone()));
    let manager = AppLifecycleManager::new(runtime);

    // Enable Resource Saver mode
    let mut settings = manager.get_runtime_settings();
    settings.resource_saver_mode = true;
    manager.update_runtime_settings(settings).unwrap();

    // Grok is initially running
    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::Grok).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Running;
        managed.process = Some(ProcessIdentity {
            pid: 70000,
            process_name: "Grok.exe".to_string(),
            start_time_ms: Some(7000),
            start_time_ticks: Some(7000),
            executable_path: Some(grok_exe.to_string()),
            ownership: ProcessOwnership::StartedByAIHub,
        });
    }

    // Stop grok will succeed on close
    mock.set_ignore_close(70000, false);

    // Launch Perplexity -> Resource Saver serializes switch: stops Grok then launches Perplexity
    let switch_res = manager.switch_provider(ProviderId::Perplexity);
    assert!(
        switch_res.is_ok(),
        "Resource Saver enforced switch must succeed"
    );

    // Verify Grok is stopped
    let grok_state = manager.get_provider_state(ProviderId::Grok).unwrap();
    assert_eq!(
        grok_state.lifecycle_state,
        ApplicationLifecycleState::Installed
    );
}

#[cfg(windows)]
#[test]
#[ignore]
fn test_live_windows_provider_lifecycle() {
    let runtime = Box::new(WindowsRuntime::new());
    let manager = AppLifecycleManager::new(runtime);

    let discovered = manager.discover_all_providers();
    println!(
        "Discovered providers on host: {:?}",
        discovered.as_ref().map(|d| &d.results)
    );

    for provider_id in &[
        ProviderId::ChatGPT,
        ProviderId::Claude,
        ProviderId::Kimi,
        ProviderId::Gemini,
        ProviderId::Perplexity,
        ProviderId::Grok,
    ] {
        let state = manager.get_provider_state(*provider_id);
        println!("\n=== PROVIDER {:?} ===", provider_id);
        println!(
            "Initial state: {:?}",
            state.as_ref().map(|s| s.lifecycle_state)
        );

        match manager.launch_provider(*provider_id) {
            Ok(launch_res) => {
                println!(
                    "Launch result: pid={:?}, status={:?}",
                    launch_res.process.as_ref().map(|p| p.pid),
                    launch_res.status
                );
                // Allow GUI and fleet processes to spawn
                std::thread::sleep(std::time::Duration::from_millis(3000));

                let running_state = manager.get_provider_state(*provider_id).unwrap();
                println!("Running state: process={:?}", running_state.process);
                if let Some(ref p) = running_state.process {
                    println!(
                        "BEFORE STOP: main_pid={}, path={:?}, ownership={:?}",
                        p.pid, p.executable_path, p.ownership
                    );
                    if p.ownership == ProcessOwnership::DiscoveredUnmanaged {
                        println!("Process is pre-existing unmanaged. Verifying rejection without authorization...");
                        let unauth_stop = manager.stop_provider(*provider_id);
                        assert!(
                            matches!(unauth_stop, Err(RuntimeError::ProcessOwnershipUnknown(_))),
                            "Must reject unmanaged stop"
                        );
                        println!("Correctly rejected unmanaged termination. Now granting user authorization...");
                        manager
                            .authorize_pre_existing(*provider_id)
                            .expect("authorization must succeed");
                    }
                }

                // Execute stop with mandatory force escalation contract
                println!("Executing stop_provider({:?})...", provider_id);
                let stop_res = manager.stop_provider(*provider_id);
                println!("Stop result: {:?}", stop_res);
                assert!(stop_res.is_ok(), "Stop for {:?} must succeed", provider_id);

                let stopped_state = manager.get_provider_state(*provider_id).unwrap();
                println!(
                    "AFTER STOP diagnostics: {:?}",
                    stopped_state.shutdown_diagnostics
                );
                assert_eq!(
                    stopped_state.lifecycle_state,
                    ApplicationLifecycleState::Installed
                );
                assert!(stopped_state.process.is_none());
                println!(
                    "SUCCESS: Provider {:?} cleanly verified and transitioned to Installed",
                    provider_id
                );
            }
            Err(e) => {
                println!("Skipping {:?}: could not launch ({:?})", provider_id, e);
            }
        }
    }
}

#[cfg(windows)]
#[test]
fn test_check_real_host_states() {
    let runtime = Box::new(WindowsRuntime::new());
    let manager = AppLifecycleManager::new(runtime);
    let states = manager.reconcile_provider_states().unwrap();
    println!("\n=== CURRENT REAL HOST STATES ===");
    for (pid, app) in states {
        println!(
            "{}: state={:?}, process={:?}, error={:?}",
            pid.as_str(),
            app.lifecycle_state,
            app.process,
            app.error_message
        );
    }
}

#[cfg(windows)]
#[test]
#[ignore = "Live integration test requiring Kimi, ChatGPT, and Claude desktop applications installed on the host"]
fn test_live_switch_kimi_chatgpt_claude() {
    let runtime = Box::new(WindowsRuntime::new());
    let manager = AppLifecycleManager::new(runtime);

    println!("\n--- Step 1: Launch Kimi ---");
    let kimi_res = manager.launch_provider(ProviderId::Kimi);
    println!("Kimi launch: {:?}", kimi_res);
    assert!(kimi_res.is_ok(), "Kimi launch failed: {:?}", kimi_res.err());
    std::thread::sleep(std::time::Duration::from_millis(3000));

    let kimi_state = manager.get_provider_state(ProviderId::Kimi).unwrap();
    println!("Kimi running state: {:?}", kimi_state);

    println!("\n--- Step 2: Switch to ChatGPT ---");
    let chatgpt_res = manager.switch_provider(ProviderId::ChatGPT);
    println!("Switch to ChatGPT: {:?}", chatgpt_res);
    assert!(
        chatgpt_res.is_ok(),
        "Switch to ChatGPT failed: {:?}",
        chatgpt_res.err()
    );
    std::thread::sleep(std::time::Duration::from_millis(3000));

    let kimi_state_after = manager.get_provider_state(ProviderId::Kimi).unwrap();
    println!("Kimi after switch: {:?}", kimi_state_after);
    assert_eq!(
        kimi_state_after.lifecycle_state,
        ApplicationLifecycleState::Installed
    );

    let chatgpt_state = manager.get_provider_state(ProviderId::ChatGPT).unwrap();
    println!("ChatGPT running state: {:?}", chatgpt_state);

    println!("\n--- Step 3: Switch to Claude ---");
    let claude_res = manager.switch_provider(ProviderId::Claude);
    println!("Switch to Claude: {:?}", claude_res);
    assert!(
        claude_res.is_ok(),
        "Switch to Claude failed: {:?}",
        claude_res.err()
    );
    std::thread::sleep(std::time::Duration::from_millis(3000));

    let chatgpt_state_after = manager.get_provider_state(ProviderId::ChatGPT).unwrap();
    println!("ChatGPT after switch: {:?}", chatgpt_state_after);
    assert_eq!(
        chatgpt_state_after.lifecycle_state,
        ApplicationLifecycleState::Installed
    );

    let claude_state = manager.get_provider_state(ProviderId::Claude).unwrap();
    println!("Claude running state: {:?}", claude_state);

    println!("\n--- Step 4: Stop Claude ---");
    let stop_claude = manager.stop_provider(ProviderId::Claude);
    println!("Stop Claude: {:?}", stop_claude);
    assert!(
        stop_claude.is_ok(),
        "Stop Claude failed: {:?}",
        stop_claude.err()
    );

    let claude_state_after = manager.get_provider_state(ProviderId::Claude).unwrap();
    println!("Claude after stop: {:?}", claude_state_after);
    assert_eq!(
        claude_state_after.lifecycle_state,
        ApplicationLifecycleState::Installed
    );
}

#[test]
fn test_cross_platform_windows_path_parsing_and_matching() {
    use std::path::Path;

    assert_eq!(
        WindowsRuntime::windows_file_name(r"C:\Program Files\ChatGPT\ChatGPT.exe"),
        Some("ChatGPT.exe")
    );
    assert_eq!(
        WindowsRuntime::windows_file_name(
            r"\\?\C:\Users\Mock\AppData\Local\Google\Gemini\GeminiAppLauncher.exe"
        ),
        Some("GeminiAppLauncher.exe")
    );
    assert_eq!(
        WindowsRuntime::windows_file_name(r"C:/AI-Hub/app.exe/"),
        Some("app.exe")
    );
    assert_eq!(
        WindowsRuntime::windows_file_name("/tmp/ai_hub_test/comet.exe"),
        Some("comet.exe")
    );
    assert_eq!(WindowsRuntime::windows_file_name(r"C:\"), None);
    assert_eq!(WindowsRuntime::windows_file_name(""), None);
    assert_eq!(
        WindowsRuntime::windows_file_name("C:relative.exe"),
        Some("relative.exe")
    );

    assert_eq!(
        WindowsRuntime::windows_parent(r"C:\Program Files\ChatGPT\ChatGPT.exe"),
        Some(r"C:\Program Files\ChatGPT")
    );
    assert_eq!(
        WindowsRuntime::windows_parent(r"\\?\C:\Program Files\ChatGPT\ChatGPT.exe"),
        Some(r"C:\Program Files\ChatGPT")
    );
    assert_eq!(
        WindowsRuntime::windows_parent(r"C:\Program Files"),
        Some(r"C:\")
    );
    assert_eq!(WindowsRuntime::windows_parent(r"C:\"), None);
    assert_eq!(WindowsRuntime::windows_parent("ChatGPT.exe"), None);
    assert_eq!(
        WindowsRuntime::windows_parent("/tmp/ai_hub_test/perplexity/comet.exe"),
        Some("/tmp/ai_hub_test/perplexity")
    );

    let root = WindowsRuntime::get_application_root_dir(Path::new(
        r"C:\Users\Mock\AppData\Local\Google\Gemini\app-1.19.0\Gemini.exe",
    ));
    assert_eq!(
        root.as_ref().map(|p| p.to_string_lossy().to_string()),
        Some(r"C:\Users\Mock\AppData\Local\Google\Gemini".to_string())
    );
    assert_eq!(
        WindowsRuntime::get_application_root_dir(Path::new(r"C:\Windows\System32\cmd.exe")),
        None
    );

    let registry = ProviderRegistry::new();
    let chatgpt = registry.get(ProviderId::ChatGPT).unwrap();
    assert!(WindowsRuntime::is_path_matching_provider(
        Path::new(r"C:\Program Files\ChatGPT\ChatGPT.exe"),
        chatgpt
    ));
    assert!(!WindowsRuntime::is_path_matching_provider(
        Path::new(r"C:\Program Files\Unrelated\ChatGPT.exe"),
        chatgpt
    ));

    // Extended UNC and standard UNC path parsing
    assert_eq!(
        WindowsRuntime::windows_file_name(r"\\?\UNC\server\share\Google\Gemini\Gemini.exe"),
        Some("Gemini.exe")
    );
    assert_eq!(
        WindowsRuntime::windows_file_name(r"\\server\share\ChatGPT\ChatGPT.exe"),
        Some("ChatGPT.exe")
    );
    assert_eq!(
        WindowsRuntime::windows_file_name(r"\\?\UNC\server\share"),
        None
    );
    assert_eq!(WindowsRuntime::windows_file_name(r"\\server\share"), None);
    assert_eq!(
        WindowsRuntime::windows_parent(r"\\?\UNC\server\share\Google\Gemini\Gemini.exe"),
        Some(r"\\?\UNC\server\share\Google\Gemini")
    );
    assert_eq!(
        WindowsRuntime::windows_parent(r"\\server\share\ChatGPT\ChatGPT.exe"),
        Some(r"\\server\share\ChatGPT")
    );
    assert_eq!(
        WindowsRuntime::windows_parent(r"\\?\UNC\server\share"),
        None
    );
    assert_eq!(WindowsRuntime::windows_parent(r"\\server\share"), None);
    assert_eq!(
        WindowsRuntime::get_application_root_dir(Path::new(
            r"\\?\UNC\server\share\Google\Gemini\app-1.19.0\Gemini.exe"
        ))
        .as_ref()
        .map(|p| p.to_string_lossy().to_string()),
        Some(r"\\?\UNC\server\share\Google\Gemini".to_string())
    );
    assert_eq!(
        WindowsRuntime::get_application_root_dir(Path::new(r"\\?\UNC\server\share\Gemini.exe")),
        None
    );
    assert_eq!(
        WindowsRuntime::get_application_root_dir(Path::new(r"\\server\share\Gemini.exe")),
        None
    );
    assert!(WindowsRuntime::is_path_in_directory(
        Path::new(r"\\?\UNC\server\share\ChatGPT\ChatGPT.exe"),
        Path::new(r"\\server\share\ChatGPT")
    ));
}

#[test]
fn test_deterministic_windows_directory_scan_discovery() {
    use crate::runtime::windows::OsWindowsLauncher;

    let registry = ProviderRegistry::new();
    let providers = registry.list();

    let temp_root = TempTestDir::new("cross_platform_dir_scan");
    let claude_dir = temp_root.path().join("Anthropic").join("Claude");
    let chatgpt_dir = temp_root.path().join("OpenAI").join("ChatGPT");
    let gemini_dir = temp_root.path().join("Google").join("Gemini");
    std::fs::create_dir_all(&claude_dir).expect("create mock Claude dir");
    std::fs::create_dir_all(&chatgpt_dir).expect("create mock ChatGPT dir");
    std::fs::create_dir_all(&gemini_dir).expect("create mock Gemini dir");
    std::fs::write(claude_dir.join("Claude.exe"), b"MZ").expect("write mock Claude.exe");
    std::fs::write(chatgpt_dir.join("ChatGPT.exe"), b"MZ").expect("write mock ChatGPT.exe");
    std::fs::write(gemini_dir.join("GeminiAppLauncher.exe"), b"MZ")
        .expect("write mock GeminiAppLauncher.exe");

    let results = OsWindowsLauncher::scan_directories(
        &providers,
        &[temp_root.path().to_path_buf(), claude_dir],
        &[],
        false,
    );

    for pid in [ProviderId::Claude, ProviderId::ChatGPT, ProviderId::Gemini] {
        let res = results
            .iter()
            .find(|r| r.provider_id == pid)
            .expect("Provider entry must exist");
        assert_eq!(res.status, DiscoveryStatus::Confirmed);
        assert!(res.executable_path.is_some());
    }
    for pid in [ProviderId::Kimi, ProviderId::Grok, ProviderId::Perplexity] {
        let res = results
            .iter()
            .find(|r| r.provider_id == pid)
            .expect("Provider entry must exist");
        assert_eq!(res.status, DiscoveryStatus::NotInstalled);
    }
}

#[test]
fn test_linux_snap_confine_and_snap_exec_bootstrap_matching_and_rejection() {
    use crate::runtime::linux::{is_process_matching_provider, ProcessInspection};

    let registry = ProviderRegistry::new();
    let chatgpt_def = registry.get(ProviderId::ChatGPT).unwrap();
    let gemini_def = registry.get(ProviderId::Gemini).unwrap();

    // 1. snap-confine stage (exe_path unreadable due to setuid non-dumpable confinement)
    let snap_confine_chatgpt = ProcessInspection {
        pid: 20094,
        exists: true,
        uid: Some(1000),
        start_time_ticks: Some(1061569),
        comm: Some("snap-confine".to_string()),
        cmdline: Some("/snap/snapd/28332/usr/lib/snapd/snap-confine --base core20 snap.chatgpt-desktop.chatgpt-desktop /usr/lib/snapd/snap-exec chatgpt-desktop.chatgpt-desktop".to_string()),
        exe_path: None,
        state: Some('S'),
        children: Vec::new(),
    };
    assert!(
        is_process_matching_provider(
            &snap_confine_chatgpt,
            chatgpt_def,
            Some("/snap/bin/chatgpt-desktop")
        ),
        "snap-confine bootstrapping chatgpt-desktop must match ChatGPT"
    );
    assert!(
        !is_process_matching_provider(&snap_confine_chatgpt, gemini_def, None),
        "snap-confine bootstrapping chatgpt-desktop must NOT match Gemini"
    );

    // 2. snap-exec stage (exe_path resolves to /usr/lib/snapd/snapctl hardlink)
    let snap_exec_gemini = ProcessInspection {
        pid: 20204,
        exists: true,
        uid: Some(1000),
        start_time_ticks: Some(1062000),
        comm: Some("snap-exec".to_string()),
        cmdline: Some("/usr/lib/snapd/snap-exec gemini-desktop.gemini-desktop".to_string()),
        exe_path: Some("/usr/lib/snapd/snapctl".to_string()),
        state: Some('S'),
        children: Vec::new(),
    };
    assert!(
        is_process_matching_provider(
            &snap_exec_gemini,
            gemini_def,
            Some("/snap/bin/gemini-desktop")
        ),
        "snap-exec bootstrapping gemini-desktop must match Gemini"
    );
    assert!(
        !is_process_matching_provider(&snap_exec_gemini, chatgpt_def, None),
        "snap-exec bootstrapping gemini-desktop must NOT match ChatGPT"
    );

    // 3. Reject prefix-overlapping unofficial snap (snap.chatgpt-wrapper.chatgpt-wrapper)
    let other_snap = ProcessInspection {
        pid: 20300,
        exists: true,
        uid: Some(1000),
        start_time_ticks: Some(1063000),
        comm: Some("snap-confine".to_string()),
        cmdline: Some("/usr/lib/snapd/snap-confine --base core22 snap.chatgpt-wrapper.chatgpt-wrapper /usr/lib/snapd/snap-exec chatgpt-wrapper.chatgpt-wrapper".to_string()),
        exe_path: None,
        state: Some('S'),
        children: Vec::new(),
    };
    assert!(
        !is_process_matching_provider(&other_snap, chatgpt_def, None),
        "Unrelated snap.chatgpt-wrapper must NOT match ChatGPT"
    );

    // 4. Reject non-snap process attempting to spoof snap tag in cmdline
    let spoofed_bash = ProcessInspection {
        pid: 20400,
        exists: true,
        uid: Some(1000),
        start_time_ticks: Some(1064000),
        comm: Some("bash".to_string()),
        cmdline: Some("/bin/bash -c echo snap.chatgpt-desktop.chatgpt-desktop".to_string()),
        exe_path: Some("/usr/bin/bash".to_string()),
        state: Some('S'),
        children: Vec::new(),
    };
    assert!(
        !is_process_matching_provider(&spoofed_bash, chatgpt_def, None),
        "Non-snap process with snap tag in cmdline must NOT match"
    );
}

#[test]
#[cfg(target_os = "linux")]
fn test_linux_reconcile_preserves_running_during_snap_bootstrap_and_catches_pid_reuse() {
    use crate::runtime::linux::ProcessInspection;

    #[derive(Debug)]
    struct SnapBootstrapLauncher {
        stage: Arc<RwLock<u8>>,
    }

    impl ProcessLauncher for SnapBootstrapLauncher {
        fn spawn(&self, _executable: &str, _args: &[String]) -> Result<u32, RuntimeError> {
            Ok(4242)
        }

        fn is_running(&self, pid: u32) -> bool {
            pid == 4242
        }

        fn inspect_process(&self, pid: u32) -> Result<ProcessInspection, RuntimeError> {
            let st = *self.stage.read().unwrap();
            let (comm, cmdline, exe_path, ticks) = match st {
                0 => (
                    Some("snap".to_string()),
                    Some("/snap/bin/chatgpt-desktop".to_string()),
                    Some("/snap/snapd/28332/usr/lib/snapd/snapd".to_string()),
                    1061569,
                ),
                1 => (
                    Some("snap-confine".to_string()),
                    Some("/snap/snapd/28332/usr/lib/snapd/snap-confine --base core20 snap.chatgpt-desktop.chatgpt-desktop /usr/lib/snapd/snap-exec chatgpt-desktop.chatgpt-desktop".to_string()),
                    None,
                    1061569,
                ),
                2 => (
                    Some("snap-exec".to_string()),
                    Some("/usr/lib/snapd/snap-exec chatgpt-desktop.chatgpt-desktop".to_string()),
                    Some("/usr/lib/snapd/snapctl".to_string()),
                    1061569,
                ),
                3 => (
                    Some("chatgpt-desktop".to_string()),
                    Some("/snap/chatgpt-desktop/8/chatgpt-desktop --no-sandbox".to_string()),
                    Some("/snap/chatgpt-desktop/8/chatgpt-desktop".to_string()),
                    1061569,
                ),
                _ => (
                    Some("snap-confine".to_string()),
                    Some("/snap/snapd/28332/usr/lib/snapd/snap-confine --base core20 snap.chatgpt-desktop.chatgpt-desktop /usr/lib/snapd/snap-exec chatgpt-desktop.chatgpt-desktop".to_string()),
                    None,
                    9999999, // Different start ticks -> PID reuse
                ),
            };
            Ok(ProcessInspection {
                pid,
                exists: true,
                uid: Some(1000),
                start_time_ticks: Some(ticks),
                comm,
                cmdline,
                exe_path,
                state: Some('S'),
                children: Vec::new(),
            })
        }

        fn send_signal(&self, _pid: u32, _signal: i32) -> Result<(), RuntimeError> {
            Ok(())
        }

        fn get_current_uid(&self) -> u32 {
            1000
        }

        fn read_meminfo(&self) -> Result<String, RuntimeError> {
            Ok("MemTotal: 4000000 kB\nMemAvailable: 2000000 kB\n".to_string())
        }
    }

    let stage = Arc::new(RwLock::new(0u8));
    let runtime = Box::new(LinuxRuntime::with_launcher(Box::new(
        SnapBootstrapLauncher {
            stage: stage.clone(),
        },
    )));
    let manager = AppLifecycleManager::new(runtime);

    // Seed ChatGPT as just-launched at stage 0 (snap)
    {
        let mut apps = manager.managed_apps.write().unwrap();
        let managed = apps.get_mut(&ProviderId::ChatGPT).unwrap();
        managed.lifecycle_state = ApplicationLifecycleState::Running;
        managed.process = Some(ProcessIdentity {
            pid: 4242,
            process_name: "chatgpt-desktop".to_string(),
            start_time_ms: Some(1000),
            start_time_ticks: Some(1061569),
            executable_path: Some("/snap/bin/chatgpt-desktop".to_string()),
            ownership: ProcessOwnership::StartedByAIHub,
        });
        managed.last_state_change_ms = 1000;
    }

    // Reconcile through snap-confine (1), snap-exec (2), final Electron binary (3)
    for next_stage in [1u8, 2, 3] {
        *stage.write().unwrap() = next_stage;
        let states = manager.reconcile_provider_states().unwrap();
        let chatgpt = states.get(&ProviderId::ChatGPT).unwrap();
        assert_eq!(
            chatgpt.lifecycle_state,
            ApplicationLifecycleState::Running,
            "Stage {next_stage} must preserve Running state"
        );
        assert_eq!(chatgpt.process.as_ref().unwrap().pid, 4242);
    }

    // Stage 4: recycled PID with mismatched ticks must still be rejected as IdentityMismatch -> Error
    *stage.write().unwrap() = 4;
    let states = manager.reconcile_provider_states().unwrap();
    let chatgpt = states.get(&ProviderId::ChatGPT).unwrap();
    assert_eq!(chatgpt.lifecycle_state, ApplicationLifecycleState::Error);
    assert!(chatgpt.process.is_none());
}

#[test]
#[cfg(target_os = "linux")]
fn test_linux_snap_empty_cmdline_wrapper_and_environ_reconciliation() {
    use crate::runtime::linux::ProcessInspection;

    #[derive(Debug)]
    struct GeminiWrapperLauncher {
        stage: Arc<RwLock<u8>>,
        running_pids: Arc<RwLock<HashSet<u32>>>,
    }

    impl ProcessLauncher for GeminiWrapperLauncher {
        fn spawn(&self, executable: &str, _args: &[String]) -> Result<u32, RuntimeError> {
            let pid = if executable.contains("chatgpt") {
                5001
            } else {
                5002
            };
            self.running_pids.write().unwrap().insert(pid);
            Ok(pid)
        }

        fn is_running(&self, pid: u32) -> bool {
            self.running_pids.read().unwrap().contains(&pid)
        }

        fn inspect_process(&self, pid: u32) -> Result<ProcessInspection, RuntimeError> {
            let st = *self.stage.read().unwrap();
            let exists = self.is_running(pid);
            if !exists {
                return Ok(ProcessInspection {
                    pid,
                    exists: false,
                    ..Default::default()
                });
            }

            if pid == 5001 {
                return Ok(ProcessInspection {
                    pid,
                    exists: true,
                    uid: Some(1000),
                    start_time_ticks: Some(20001),
                    comm: Some("chatgpt-desktop".to_string()),
                    cmdline: Some("/snap/chatgpt-desktop/8/chatgpt-desktop".to_string()),
                    exe_path: Some("/snap/chatgpt-desktop/8/chatgpt-desktop".to_string()),
                    state: Some('S'),
                    children: Vec::new(),
                });
            }

            let (comm, cmdline, exe_path, ticks) = match st {
                // Stage 0: transient empty cmdline + no readable environ during snap-exec execve
                0 => (
                    Some("snap-exec".to_string()),
                    Some(String::new()),
                    Some("/usr/lib/snapd/snapctl".to_string()),
                    20002,
                ),
                // Stage 1: gpu-2404-wrapper bash with empty cmdline, resolved via SNAP_NAME env
                1 => (
                    Some("gpu-2404-wrappe".to_string()),
                    Some(String::new()),
                    Some("/usr/bin/bash".to_string()),
                    20002,
                ),
                // Stage 2: final unpacked Electron binary
                2 => (
                    Some("gemini-desktop".to_string()),
                    Some(
                        "/snap/gemini-desktop/51/unpacked/gemini-desktop --no-sandbox".to_string(),
                    ),
                    Some("/snap/gemini-desktop/51/unpacked/gemini-desktop".to_string()),
                    20002,
                ),
                // Stage 3: genuine non-bootstrap mismatch must fail verification
                _ => (
                    Some("gnome-terminal".to_string()),
                    Some("/usr/bin/gnome-terminal-server".to_string()),
                    Some("/usr/libexec/gnome-terminal-server".to_string()),
                    20002,
                ),
            };

            Ok(ProcessInspection {
                pid,
                exists: true,
                uid: Some(1000),
                start_time_ticks: Some(ticks),
                comm,
                cmdline,
                exe_path,
                state: Some('S'),
                children: Vec::new(),
            })
        }

        fn read_snap_env_name(&self, pid: u32) -> Option<String> {
            let st = *self.stage.read().unwrap();
            if pid == 5002 && st == 1 {
                Some("gemini-desktop".to_string())
            } else {
                None
            }
        }

        fn send_signal(&self, pid: u32, _signal: i32) -> Result<(), RuntimeError> {
            self.running_pids.write().unwrap().remove(&pid);
            Ok(())
        }

        fn get_current_uid(&self) -> u32 {
            1000
        }

        fn read_meminfo(&self) -> Result<String, RuntimeError> {
            Ok("MemTotal: 4000000 kB\nMemAvailable: 2000000 kB\n".to_string())
        }
    }

    let stage = Arc::new(RwLock::new(0u8));
    let running = Arc::new(RwLock::new(HashSet::new()));
    let runtime = Box::new(LinuxRuntime::with_launcher(Box::new(
        GeminiWrapperLauncher {
            stage: stage.clone(),
            running_pids: running.clone(),
        },
    )));
    let manager = AppLifecycleManager::new(runtime);

    // Seed ChatGPT as Running (if installed on host) or exercise Gemini directly if ChatGPT isn't installed
    let has_chatgpt = std::path::Path::new("/snap/bin/chatgpt-desktop").exists();
    let has_gemini = std::path::Path::new("/snap/bin/gemini-desktop").exists();

    if has_chatgpt && has_gemini {
        let launch_cg = manager.launch_provider(ProviderId::ChatGPT).unwrap();
        assert_eq!(launch_cg.status, LaunchStatus::Running);

        let switched = manager.switch_provider(ProviderId::Gemini).unwrap();
        assert_eq!(switched.lifecycle_state, ApplicationLifecycleState::Running);
        assert_eq!(switched.process.as_ref().unwrap().pid, 5002);

        // Stage 0 (snap-exec empty cmdline -> Unresolved) and Stage 1 (gpu-2404-wrappe -> Confirmed via SNAP_NAME)
        // and Stage 2 (final gemini-desktop binary) must all keep Gemini in Running state and ChatGPT Installed.
        for s in [0u8, 1, 2] {
            *stage.write().unwrap() = s;
            let reconciled = manager.reconcile_provider_states().unwrap();
            let cg = reconciled.get(&ProviderId::ChatGPT).unwrap();
            let gm = reconciled.get(&ProviderId::Gemini).unwrap();
            assert_eq!(cg.lifecycle_state, ApplicationLifecycleState::Installed);
            assert!(cg.process.is_none());
            assert_eq!(
                gm.lifecycle_state,
                ApplicationLifecycleState::Running,
                "Stage {s} must preserve Gemini Running state"
            );
            assert_eq!(gm.process.as_ref().unwrap().pid, 5002);
        }

        // Shutdown Gemini updates state cleanly to Installed
        let stopped = manager.stop_provider(ProviderId::Gemini).unwrap();
        assert_eq!(
            stopped.lifecycle_state,
            ApplicationLifecycleState::Installed
        );
        assert!(stopped.process.is_none());
    }

    // Verify validate_process behavior directly (independent of host snaps)
    let registry = ProviderRegistry::new();
    let gemini_def = registry.get(ProviderId::Gemini).unwrap();
    let runtime_direct = LinuxRuntime::with_launcher(Box::new(GeminiWrapperLauncher {
        stage: stage.clone(),
        running_pids: running.clone(),
    }));
    running.write().unwrap().insert(5002);
    let proc = ProcessIdentity {
        pid: 5002,
        process_name: "gemini-desktop".to_string(),
        start_time_ms: Some(1000),
        start_time_ticks: Some(20002),
        executable_path: Some("/snap/bin/gemini-desktop".to_string()),
        ownership: ProcessOwnership::StartedByAIHub,
    };

    // Stage 0: empty cmdline during snap-exec yields Internal (Unresolved), NOT ProcessVerificationFailed
    *stage.write().unwrap() = 0;
    assert!(matches!(
        runtime_direct.validate_process(&proc, gemini_def),
        Err(RuntimeError::Internal(_))
    ));

    // Stage 1: gpu-2404-wrapper with empty cmdline + matching SNAP_NAME passes validation
    *stage.write().unwrap() = 1;
    assert_eq!(
        runtime_direct.validate_process(&proc, gemini_def).unwrap(),
        true
    );

    // Stage 3: non-bootstrap unrelated process still triggers hard ProcessVerificationFailed
    *stage.write().unwrap() = 3;
    assert!(matches!(
        runtime_direct.validate_process(&proc, gemini_def),
        Err(RuntimeError::ProcessVerificationFailed(_))
    ));
}

#[test]
fn test_linux_claude_desktop_and_kimi_appimage_process_matching_guards() {
    use crate::runtime::linux::{is_process_matching_provider, ProcessInspection};

    let registry = ProviderRegistry::new();
    let claude_def = registry.get(ProviderId::Claude).unwrap();
    let kimi_def = registry.get(ProviderId::Kimi).unwrap();
    let gemini_def = registry.get(ProviderId::Gemini).unwrap();

    // 1. Official Claude Desktop GUI matches cleanly
    let claude_gui = ProcessInspection {
        pid: 6001,
        exists: true,
        uid: Some(1000),
        start_time_ticks: Some(100),
        comm: Some("claude-desktop".to_string()),
        cmdline: Some("/usr/lib/claude-desktop/claude-desktop --no-sandbox".to_string()),
        exe_path: Some("/usr/lib/claude-desktop/claude-desktop".to_string()),
        state: Some('S'),
        children: Vec::new(),
    };
    assert!(is_process_matching_provider(&claude_gui, claude_def, None));

    // 2. Claude Code CLI (Node / ~/.local/bin/claude) MUST NOT false-positive as Claude Desktop GUI
    let claude_cli_nvm = ProcessInspection {
        pid: 6002,
        exists: true,
        uid: Some(1000),
        start_time_ticks: Some(101),
        comm: Some("claude".to_string()),
        cmdline: Some("node /home/user/.nvm/versions/node/v22.23.1/bin/claude".to_string()),
        exe_path: Some("/home/user/.nvm/versions/node/v22.23.1/bin/node".to_string()),
        state: Some('S'),
        children: Vec::new(),
    };
    assert!(!is_process_matching_provider(
        &claude_cli_nvm,
        claude_def,
        None
    ));

    let claude_cli_bin = ProcessInspection {
        pid: 6003,
        exists: true,
        uid: Some(1000),
        start_time_ticks: Some(102),
        comm: Some("claude".to_string()),
        cmdline: Some("/home/user/.local/bin/claude".to_string()),
        exe_path: Some("/home/user/.local/bin/claude".to_string()),
        state: Some('S'),
        children: Vec::new(),
    };
    assert!(!is_process_matching_provider(
        &claude_cli_bin,
        claude_def,
        None
    ));

    // 3. Gemini Node CLI MUST NOT match Gemini Desktop Snap
    let gemini_cli = ProcessInspection {
        pid: 6004,
        exists: true,
        uid: Some(1000),
        start_time_ticks: Some(103),
        comm: Some("gemini".to_string()),
        cmdline: Some("node /home/user/.nvm/versions/node/v22.23.1/bin/gemini".to_string()),
        exe_path: Some("/home/user/.nvm/versions/node/v22.23.1/bin/node".to_string()),
        state: Some('S'),
        children: Vec::new(),
    };
    assert!(!is_process_matching_provider(&gemini_cli, gemini_def, None));

    // 4. Kimi AppImage FUSE parent & 15-char truncated `kimi-desktop-li` child match cleanly
    let kimi_appimage = ProcessInspection {
        pid: 6005,
        exists: true,
        uid: Some(1000),
        start_time_ticks: Some(104),
        comm: Some("Kimi_0.1.4_amd6".to_string()),
        cmdline: Some(
            "/home/user/.local/share/ai-hub/apps/kimi/Kimi_0.1.4_amd64.AppImage".to_string(),
        ),
        exe_path: Some(
            "/home/user/.local/share/ai-hub/apps/kimi/Kimi_0.1.4_amd64.AppImage".to_string(),
        ),
        state: Some('S'),
        children: Vec::new(),
    };
    assert!(is_process_matching_provider(&kimi_appimage, kimi_def, None));

    let kimi_child = ProcessInspection {
        pid: 6006,
        exists: true,
        uid: Some(1000),
        start_time_ticks: Some(105),
        comm: Some("kimi-desktop-li".to_string()),
        cmdline: Some("/tmp/.mount_Kimi_0abc12/usr/bin/kimi-desktop-linux".to_string()),
        exe_path: Some("/tmp/.mount_Kimi_0abc12/usr/bin/kimi-desktop-linux".to_string()),
        state: Some('S'),
        children: Vec::new(),
    };
    assert!(is_process_matching_provider(&kimi_child, kimi_def, None));
}

#[test]
fn test_execute_gui_provider_install_skips_existing_and_updates_manager_state() {
    use crate::commands::provider_commands::execute_gui_provider_install;
    use crate::domain::discovery::{
        ApplicationSource, DiscoverySnapshot, DiscoveryStatus, MatchConfidence,
        ProviderDiscoveryResult,
    };
    use crate::installer::catalog::{InstallerCatalog, InstallerProviderSpec};
    use crate::installer::detection::{DetectionReport, DetectionState, ProviderDetector};
    use crate::installer::platform::PlatformInstallerBackend;
    use crate::installer::report::{InstallStatus, InstallationReport, ProviderInstallOutcome};
    use crate::installer::security::ProviderConsent;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct GuiMockDetector {
        states: Mutex<HashMap<ProviderId, DetectionReport>>,
    }

    impl ProviderDetector for GuiMockDetector {
        fn detect(&self, spec: &InstallerProviderSpec) -> DetectionReport {
            self.states
                .lock()
                .unwrap()
                .get(&spec.id)
                .cloned()
                .unwrap_or_else(|| DetectionReport {
                    provider_id: spec.id,
                    state: DetectionState::NotInstalled,
                    details: "Not installed".to_string(),
                    executable_path: None,
                    package_id: None,
                })
        }
    }

    struct GuiMockBackend {
        detector: Arc<GuiMockDetector>,
        installed_runtime: Arc<RwLock<HashSet<ProviderId>>>,
        install_calls: AtomicUsize,
        verify_calls: AtomicUsize,
    }

    impl PlatformInstallerBackend for GuiMockBackend {
        fn detector(&self) -> Arc<dyn ProviderDetector> {
            self.detector.clone()
        }

        fn install_provider(
            &self,
            spec: &InstallerProviderSpec,
            _consent: &ProviderConsent,
        ) -> ProviderInstallOutcome {
            self.install_calls.fetch_add(1, Ordering::SeqCst);
            self.installed_runtime.write().unwrap().insert(spec.id);
            let path = format!("/mock/apps/{}", spec.id.as_str());
            self.detector.states.lock().unwrap().insert(
                spec.id,
                DetectionReport {
                    provider_id: spec.id,
                    state: DetectionState::Installed,
                    details: format!("Installed {} at {}", spec.display_name, path),
                    executable_path: Some(path.clone()),
                    package_id: Some(format!("{}-pkg", spec.id.as_str())),
                },
            );
            ProviderInstallOutcome {
                provider_id: spec.id,
                display_name: spec.display_name.clone(),
                status: InstallStatus::Success,
                message: format!("Installed {}", spec.display_name),
                installed_location: Some(path),
            }
        }

        fn verify_and_update_report(
            &self,
            _report: &mut InstallationReport,
            _catalog: &InstallerCatalog,
        ) {
            self.verify_calls.fetch_add(1, Ordering::SeqCst);
        }

        fn launch_ai_hub(&self) -> Result<String, String> {
            Ok("Mock launched".to_string())
        }
    }

    struct GuiInstallMockRuntime {
        installed_providers: Arc<RwLock<HashSet<ProviderId>>>,
    }

    impl RuntimePlatform for GuiInstallMockRuntime {
        fn name(&self) -> &'static str {
            "linux"
        }

        fn detect_application(
            &self,
            provider: &crate::domain::provider::ProviderDefinition,
        ) -> Result<Option<InstalledApplication>, RuntimeError> {
            if self
                .installed_providers
                .read()
                .unwrap()
                .contains(&provider.id)
            {
                Ok(Some(InstalledApplication {
                    provider_id: provider.id,
                    display_name: provider.name.clone(),
                    version: Some("1.0.0".to_string()),
                    launch_type: if provider.id == ProviderId::Kimi {
                        LaunchType::AppImage
                    } else {
                        LaunchType::Snap
                    },
                    executable_path: format!("/mock/apps/{}", provider.id.as_str()),
                    launch_args: vec![],
                    icon_path: None,
                    package_id: Some(format!("{}-pkg", provider.id.as_str())),
                }))
            } else {
                Ok(None)
            }
        }

        fn discover_all_applications(
            &self,
            providers: &[crate::domain::provider::ProviderDefinition],
        ) -> Result<DiscoverySnapshot, RuntimeError> {
            let installed = self.installed_providers.read().unwrap();
            let results = providers
                .iter()
                .map(|p| {
                    if installed.contains(&p.id) {
                        ProviderDiscoveryResult {
                            provider_id: p.id,
                            status: DiscoveryStatus::Confirmed,
                            match_confidence: MatchConfidence::Confirmed,
                            source: Some(if p.id == ProviderId::Kimi {
                                ApplicationSource::AppImage
                            } else {
                                ApplicationSource::Snap
                            }),
                            matched_package: Some(format!("{}-pkg", p.id.as_str())),
                            version: Some("1.0.0".to_string()),
                            executable_path: Some(format!("/mock/apps/{}", p.id.as_str())),
                            details: None,
                        }
                    } else {
                        ProviderDiscoveryResult {
                            provider_id: p.id,
                            status: DiscoveryStatus::NotInstalled,
                            match_confidence: MatchConfidence::None,
                            source: None,
                            matched_package: None,
                            version: None,
                            executable_path: None,
                            details: None,
                        }
                    }
                })
                .collect();

            Ok(DiscoverySnapshot {
                is_snap_available: true,
                scanned_at_ms: 1000,
                total_packages_scanned: 1,
                results,
                diagnostics: None,
                platform: Some("linux".to_string()),
            })
        }

        fn launch_application(
            &self,
            _app: &InstalledApplication,
        ) -> Result<LaunchResult, RuntimeError> {
            Err(RuntimeError::LaunchFailed("unused in test".to_string()))
        }

        fn is_process_running(&self, _process: &ProcessIdentity) -> Result<bool, RuntimeError> {
            Ok(false)
        }

        fn validate_process(
            &self,
            _process: &ProcessIdentity,
            _provider: &crate::domain::provider::ProviderDefinition,
        ) -> Result<bool, RuntimeError> {
            Ok(false)
        }

        fn stop_process(
            &self,
            _process: &ProcessIdentity,
            _timeout_secs: u32,
            _force: bool,
        ) -> Result<bool, RuntimeError> {
            Ok(true)
        }

        fn get_system_resources(&self) -> Result<crate::domain::ResourceSnapshot, RuntimeError> {
            Ok(crate::domain::ResourceSnapshot::default())
        }
    }

    let installed_set = Arc::new(RwLock::new(HashSet::from([ProviderId::ChatGPT])));
    let mut initial_states = HashMap::new();
    initial_states.insert(
        ProviderId::ChatGPT,
        DetectionReport {
            provider_id: ProviderId::ChatGPT,
            state: DetectionState::Installed,
            details: "Snap: chatgpt-desktop 1.0.7".to_string(),
            executable_path: Some("/snap/bin/chatgpt-desktop".to_string()),
            package_id: Some("chatgpt-desktop".to_string()),
        },
    );

    let detector = Arc::new(GuiMockDetector {
        states: Mutex::new(initial_states),
    });
    let backend = GuiMockBackend {
        detector,
        installed_runtime: installed_set.clone(),
        install_calls: AtomicUsize::new(0),
        verify_calls: AtomicUsize::new(0),
    };
    let manager = AppLifecycleManager::new(Box::new(GuiInstallMockRuntime {
        installed_providers: installed_set,
    }));

    // 1. Pre-existing provider reports AlreadyInstalled without calling backend.install_provider
    let existing_outcome =
        execute_gui_provider_install(ProviderId::ChatGPT, false, &manager, &backend).unwrap();
    assert_eq!(existing_outcome.status, InstallStatus::AlreadyInstalled);
    assert_eq!(
        existing_outcome.installed_location.as_deref(),
        Some("/snap/bin/chatgpt-desktop")
    );
    assert_eq!(backend.install_calls.load(Ordering::SeqCst), 0);
    assert_eq!(backend.verify_calls.load(Ordering::SeqCst), 0);

    // 2. Missing provider invokes backend.install_provider, verify_and_update_report,
    //    and refreshes AppLifecycleManager state to Installed
    assert_eq!(
        manager
            .get_provider_state(ProviderId::Kimi)
            .unwrap()
            .lifecycle_state,
        ApplicationLifecycleState::NotInstalled
    );
    let kimi_outcome =
        execute_gui_provider_install(ProviderId::Kimi, true, &manager, &backend).unwrap();
    assert_eq!(kimi_outcome.status, InstallStatus::Success);
    assert_eq!(backend.install_calls.load(Ordering::SeqCst), 1);
    assert_eq!(backend.verify_calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        manager
            .get_provider_state(ProviderId::Kimi)
            .unwrap()
            .lifecycle_state,
        ApplicationLifecycleState::Installed
    );
}

#[cfg(target_os = "linux")]
#[test]
fn test_linux_os_process_launcher_spawns_detached_session_and_reaps_zombie() {
    use crate::runtime::linux::{OsProcessLauncher, ProcessLauncher};

    let launcher = OsProcessLauncher;
    let pid = launcher
        .spawn("sleep", &["5".to_string()])
        .expect("spawn sleep");

    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .expect("spawned process /proc/pid/stat must exist");
    let rparen = stat.rfind(')').expect("valid stat");
    let tokens: Vec<&str> = stat[rparen + 1..].trim_start().split_whitespace().collect();
    assert!(tokens.len() > 4, "expected full stat tokens: {stat}");
    let pid_str = pid.to_string();
    assert_eq!(tokens[2], pid_str, "PGID must match child PID");
    assert_eq!(
        tokens[3], pid_str,
        "SID must match child PID (setsid detaches controlling TTY)"
    );
    assert_eq!(
        tokens[4], "0",
        "tty_nr must be 0 so interactive child shells never hit SIGTTIN/SIGTTOU"
    );

    launcher.send_signal(pid, 15).expect("SIGTERM sleep");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while std::time::Instant::now() < deadline
        && std::path::Path::new(&format!("/proc/{pid}")).exists()
    {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(
        !std::path::Path::new(&format!("/proc/{pid}")).exists(),
        "Exited child PID {pid} must be reaped rather than remaining as a zombie"
    );
}

#[test]
fn test_linux_stop_process_resumes_job_stopped_state_and_escalates_force_kill() {
    use crate::runtime::linux::ProcessInspection;

    #[derive(Debug)]
    struct JobStoppedOrStubbornLauncher {
        signals: Arc<RwLock<Vec<i32>>>,
        is_alive: Arc<RwLock<bool>>,
        state: Arc<RwLock<char>>,
        kill_only_with_sigkill: bool,
    }

    impl ProcessLauncher for JobStoppedOrStubbornLauncher {
        fn spawn(&self, _executable: &str, _args: &[String]) -> Result<u32, RuntimeError> {
            Ok(975)
        }
        fn is_running(&self, _pid: u32) -> bool {
            *self.is_alive.read().unwrap()
        }
        fn inspect_process(&self, pid: u32) -> Result<ProcessInspection, RuntimeError> {
            Ok(ProcessInspection {
                pid,
                exists: *self.is_alive.read().unwrap(),
                uid: Some(1000),
                start_time_ticks: Some(54321),
                comm: Some("claude-desktop".to_string()),
                cmdline: Some("/usr/lib/claude-desktop/claude-desktop".to_string()),
                exe_path: Some("/usr/lib/claude-desktop/claude-desktop".to_string()),
                state: Some(*self.state.read().unwrap()),
                children: vec![],
            })
        }
        fn send_signal(&self, _pid: u32, signal: i32) -> Result<(), RuntimeError> {
            self.signals.write().unwrap().push(signal);
            if signal == 18 {
                *self.state.write().unwrap() = 'S';
            } else if signal == 9
                || (!self.kill_only_with_sigkill
                    && signal == 15
                    && *self.state.read().unwrap() != 'T')
            {
                *self.is_alive.write().unwrap() = false;
            }
            Ok(())
        }
        fn get_current_uid(&self) -> u32 {
            1000
        }
        fn read_meminfo(&self) -> Result<String, RuntimeError> {
            Ok("MemTotal: 4000000 kB\nMemAvailable: 2000000 kB\n".to_string())
        }
    }

    let proc_id = ProcessIdentity {
        pid: 975,
        process_name: "claude-desktop".to_string(),
        start_time_ms: Some(1000),
        start_time_ticks: Some(54321),
        executable_path: Some("/usr/lib/claude-desktop/claude-desktop".to_string()),
        ownership: ProcessOwnership::StartedByAIHub,
    };

    // Case 1: Job-control stopped (`State: T`) receives SIGCONT (18) before SIGTERM (15)
    let sigs1 = Arc::new(RwLock::new(Vec::new()));
    let runtime1 = LinuxRuntime::with_launcher(Box::new(JobStoppedOrStubbornLauncher {
        signals: sigs1.clone(),
        is_alive: Arc::new(RwLock::new(true)),
        state: Arc::new(RwLock::new('T')),
        kill_only_with_sigkill: false,
    }));
    let res1 = runtime1
        .stop_process(&proc_id, 3, false)
        .expect("resumed and stopped");
    assert!(res1);
    assert_eq!(*sigs1.read().unwrap(), vec![18, 15]);

    // Case 2: Force stop (`timeout=0, allow_force=true`) immediately escalates to SIGKILL (9)
    let sigs2 = Arc::new(RwLock::new(Vec::new()));
    let runtime2 = LinuxRuntime::with_launcher(Box::new(JobStoppedOrStubbornLauncher {
        signals: sigs2.clone(),
        is_alive: Arc::new(RwLock::new(true)),
        state: Arc::new(RwLock::new('S')),
        kill_only_with_sigkill: true,
    }));
    let res2 = runtime2
        .stop_process(&proc_id, 0, true)
        .expect("force kill succeeds");
    assert!(!res2, "force escalation must return Ok(false)");
    assert_eq!(*sigs2.read().unwrap(), vec![9]);

    // Case 3: Graceful timeout with `allow_force=true` escalates SIGTERM -> SIGQUIT -> SIGKILL (9)
    let sigs3 = Arc::new(RwLock::new(Vec::new()));
    let runtime3 = LinuxRuntime::with_launcher(Box::new(JobStoppedOrStubbornLauncher {
        signals: sigs3.clone(),
        is_alive: Arc::new(RwLock::new(true)),
        state: Arc::new(RwLock::new('S')),
        kill_only_with_sigkill: true,
    }));
    let res3 = runtime3
        .stop_process(&proc_id, 1, true)
        .expect("timeout escalation succeeds");
    assert!(!res3, "timeout force escalation must return Ok(false)");
    assert_eq!(*sigs3.read().unwrap(), vec![15, 3, 9]);
}
