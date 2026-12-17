use super::{
    catalog::{InstallSource, InstallerCatalog, InstallerProviderSpec},
    detection::{DetectionReport, DetectionState, ProviderDetector},
    orchestrator::{InstallerOrchestrator, PlanExecutionObserver},
    planner::{InstallationPlan, PlannedAction, PlannedItem},
    platform::{
        windows::{
            detector::{
                verify_perplexity_identity, RegistryQueryError, WindowsDetector, WindowsSystemQuery,
            },
            downloader::{process_redirect_step, Downloader, RedirectStep},
            executable::{
                matches_publisher_name, InstallerProcessSpawner, NativeInstallerProcessSpawner,
                ProcessExecutionOutcome, WindowsExecutableInstaller,
            },
            launcher::{
                is_valid_amd64_pe_binary, normalize_win_path_str, paths_refer_to_same_binary,
                validate_amd64_pe_bytes, validate_amd64_pe_file, BinaryDiscoveryOutcome,
                WindowsAppLauncher, WindowsProcessChecker,
            },
            store::{WindowsStoreInstaller, WingetInstallOutcome, WingetRunner},
            verifier::WindowsVerifier,
        },
        PlatformInstallerBackend,
    },
    report::{InstallStatus, InstallationReport, ProviderInstallOutcome},
    security::{
        is_approved_github_release_host, ProviderConsent, SecurityValidationError,
        SecurityValidator, SignatureVerificationResult, SignatureVerifier,
    },
    selection::{parse_user_selection, SelectionError, UserSelection},
    ui::{
        progress::{CyberProgressBar, CyberpunkObserver},
        theme::TerminalTheme,
    },
};
use crate::domain::provider::ProviderId;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

// ============================================================================
// 1. PROVIDER SELECTION TESTS
// ============================================================================

#[test]
fn test_selection_single_provider_by_number() {
    let catalog = InstallerCatalog::new();
    let result = parse_user_selection("1", &catalog).expect("Should parse number 1");
    assert_eq!(result, UserSelection::Selected(vec![ProviderId::ChatGPT]));
}

#[test]
fn test_selection_single_provider_by_name() {
    let catalog = InstallerCatalog::new();
    let result = parse_user_selection("Gemini", &catalog).expect("Should parse Gemini");
    assert_eq!(result, UserSelection::Selected(vec![ProviderId::Gemini]));
}

#[test]
fn test_selection_multiple_providers_comma_separated() {
    let catalog = InstallerCatalog::new();
    let result = parse_user_selection("1, 3, 4", &catalog).expect("Should parse 1,3,4");
    assert_eq!(
        result,
        UserSelection::Selected(vec![
            ProviderId::ChatGPT,
            ProviderId::Gemini,
            ProviderId::Grok,
        ])
    );
}

#[test]
fn test_selection_multiple_providers_deduplicated() {
    let catalog = InstallerCatalog::new();
    let result =
        parse_user_selection("1, 1, 3, 3", &catalog).expect("Should parse and deduplicate");
    assert_eq!(
        result,
        UserSelection::Selected(vec![ProviderId::ChatGPT, ProviderId::Gemini])
    );
}

#[test]
fn test_selection_all_providers_keyword() {
    let catalog = InstallerCatalog::new();
    let result = parse_user_selection("all", &catalog).expect("Should parse 'all'");
    match result {
        UserSelection::Selected(ids) => {
            assert_eq!(ids.len(), catalog.len());
            assert!(ids.contains(&ProviderId::ChatGPT));
            assert!(ids.contains(&ProviderId::Claude));
            assert!(ids.contains(&ProviderId::Gemini));
            assert!(ids.contains(&ProviderId::Grok));
            assert!(ids.contains(&ProviderId::Perplexity));
            assert!(ids.contains(&ProviderId::Kimi));
        }
        other => panic!("Expected Selected all, got {:?}", other),
    }
}

#[test]
fn test_selection_all_providers_by_last_number() {
    let catalog = InstallerCatalog::new();
    let all_num = (catalog.len() + 1).to_string();
    let result = parse_user_selection(&all_num, &catalog).expect("Should parse all index");
    match result {
        UserSelection::Selected(ids) => assert_eq!(ids.len(), catalog.len()),
        other => panic!("Expected Selected all, got {:?}", other),
    }
}

#[test]
fn test_selection_cancellation_keywords() {
    let catalog = InstallerCatalog::new();
    for kw in ["q", "quit", "cancel", "exit", "Q", "QUIT"] {
        let result = parse_user_selection(kw, &catalog).expect("Should handle cancel");
        assert_eq!(result, UserSelection::Cancel);
    }
}

#[test]
fn test_selection_empty_input_rejected() {
    let catalog = InstallerCatalog::new();
    let result = parse_user_selection("", &catalog);
    assert_eq!(result, Err(SelectionError::EmptyInput));

    let result_spaces = parse_user_selection("   ", &catalog);
    assert_eq!(result_spaces, Err(SelectionError::EmptyInput));
}

#[test]
fn test_selection_out_of_range_index_rejected() {
    let catalog = InstallerCatalog::new();
    let result = parse_user_selection("99", &catalog);
    assert_eq!(result, Err(SelectionError::IndexOutOfRange(99)));

    let result_zero = parse_user_selection("0", &catalog);
    assert_eq!(result_zero, Err(SelectionError::IndexOutOfRange(0)));
}

#[test]
fn test_selection_invalid_provider_name_rejected() {
    let catalog = InstallerCatalog::new();
    let result = parse_user_selection("nonexistent_ai_provider", &catalog);
    assert_eq!(
        result,
        Err(SelectionError::InvalidEntry(
            "nonexistent_ai_provider".to_string()
        ))
    );
}

// ============================================================================
// 2. EXISTING INSTALLATION DETECTION TESTS (4-STATE ABSTRACTION)
// ============================================================================

#[derive(Debug, Default)]
struct MockQuery {
    installed_ids: Vec<ProviderId>,
    uncertain_ids: Vec<ProviderId>,
    failed_ids: Vec<ProviderId>,
    access_denied: bool,
    general_error: bool,
    apache_comet: bool,
    comet_backup: bool,
    comet_ml: bool,
    generic_comet_on_path: bool,
    unresolvable_shortcut: bool,
    unknown_publisher_comet: bool,
    fallback_shortcut_id: Option<ProviderId>,
    appmodel_packages: Vec<(ProviderId, String)>,
    well_known_paths: Vec<(ProviderId, String)>,
}

impl WindowsSystemQuery for MockQuery {
    fn query_uninstall_registry(
        &self,
        spec: &InstallerProviderSpec,
    ) -> Result<Option<(String, Option<String>)>, RegistryQueryError> {
        if self.access_denied {
            Err(RegistryQueryError::AccessDenied(
                "Access is denied reading registry root key".to_string(),
            ))
        } else if self.general_error {
            Err(RegistryQueryError::General(
                "General native registry query failure".to_string(),
            ))
        } else if self.apache_comet && spec.id == ProviderId::Perplexity {
            Ok(Some((
                "Apache Comet".to_string(),
                Some("C:\\Apache\\comet.exe".to_string()),
            )))
        } else if self.comet_backup && spec.id == ProviderId::Perplexity {
            Ok(Some((
                "Comet Backup".to_string(),
                Some("C:\\Comet Backup\\comet.exe".to_string()),
            )))
        } else if self.comet_ml && spec.id == ProviderId::Perplexity {
            Ok(Some((
                "Comet ML".to_string(),
                Some("C:\\CometML\\comet.exe".to_string()),
            )))
        } else if self.unknown_publisher_comet && spec.id == ProviderId::Perplexity {
            Ok(Some((
                "Comet".to_string(),
                Some("C:\\Tools\\comet.exe".to_string()),
            )))
        } else if self.installed_ids.contains(&spec.id) {
            Ok(Some((
                spec.display_name.clone(),
                Some("C:\\Mock\\app.exe".to_string()),
            )))
        } else if self.uncertain_ids.contains(&spec.id) {
            Ok(Some((spec.display_name.clone(), None)))
        } else {
            Ok(None)
        }
    }

    fn query_app_paths_registry(
        &self,
        _spec: &InstallerProviderSpec,
    ) -> Result<Option<String>, RegistryQueryError> {
        if self.access_denied {
            Err(RegistryQueryError::AccessDenied(
                "Access is denied reading App Paths".to_string(),
            ))
        } else if self.general_error {
            Err(RegistryQueryError::General(
                "App Paths query failure".to_string(),
            ))
        } else {
            Ok(None)
        }
    }

    fn query_appmodel_packages(&self, spec: &InstallerProviderSpec) -> Option<String> {
        self.appmodel_packages
            .iter()
            .find(|(id, _)| *id == spec.id)
            .map(|(_, pkg)| pkg.clone())
    }

    fn query_start_menu_shortcuts(
        &self,
        spec: &InstallerProviderSpec,
    ) -> Option<(String, Option<String>)> {
        if self.unresolvable_shortcut && spec.id == ProviderId::Perplexity {
            Some((
                "C:\\Users\\Mock\\Start Menu\\Perplexity.lnk".to_string(),
                None,
            ))
        } else if self.fallback_shortcut_id == Some(spec.id) {
            Some((
                "C:\\Users\\Mock\\Start Menu\\App.lnk".to_string(),
                Some("C:\\Mock\\app.exe".to_string()),
            ))
        } else {
            None
        }
    }

    fn query_well_known_paths(&self, spec: &InstallerProviderSpec) -> Option<String> {
        if let Some((_, p)) = self.well_known_paths.iter().find(|(id, _)| *id == spec.id) {
            return Some(p.clone());
        }
        if self.generic_comet_on_path && spec.id == ProviderId::Perplexity {
            Some("C:\\Tools\\comet.exe".to_string())
        } else {
            None
        }
    }

    fn simulate_failure(&self, spec: &InstallerProviderSpec) -> Option<String> {
        if self.failed_ids.contains(&spec.id) {
            Some("Simulated host query failure".to_string())
        } else {
            None
        }
    }
}

#[test]
fn test_detection_all_providers_already_installed() {
    let catalog = InstallerCatalog::new();
    let query = MockQuery {
        installed_ids: vec![
            ProviderId::ChatGPT,
            ProviderId::Claude,
            ProviderId::Gemini,
            ProviderId::Grok,
            ProviderId::Perplexity,
            ProviderId::Kimi,
        ],
        ..Default::default()
    };
    let detector = WindowsDetector::with_query(Box::new(query));

    for spec in catalog.list() {
        let rep = detector.detect(spec);
        assert_eq!(rep.state, DetectionState::Installed);
        assert!(rep.executable_path.is_some());
    }
}

#[test]
fn test_detection_all_providers_missing() {
    let catalog = InstallerCatalog::new();
    let query = MockQuery::default();
    let detector = WindowsDetector::with_query(Box::new(query));

    for spec in catalog.list() {
        let rep = detector.detect(spec);
        assert_eq!(rep.state, DetectionState::NotInstalled);
        assert!(rep.executable_path.is_none());
    }
}

#[test]
fn test_detection_mixed_installed_and_missing() {
    let catalog = InstallerCatalog::new();
    let query = MockQuery {
        installed_ids: vec![ProviderId::ChatGPT, ProviderId::Gemini],
        ..Default::default()
    };
    let detector = WindowsDetector::with_query(Box::new(query));

    let rep_chatgpt = detector.detect(catalog.get(ProviderId::ChatGPT).unwrap());
    assert_eq!(rep_chatgpt.state, DetectionState::Installed);

    let rep_claude = detector.detect(catalog.get(ProviderId::Claude).unwrap());
    assert_eq!(rep_claude.state, DetectionState::NotInstalled);

    let rep_gemini = detector.detect(catalog.get(ProviderId::Gemini).unwrap());
    assert_eq!(rep_gemini.state, DetectionState::Installed);
}

#[test]
fn test_detection_uncertain_state_detected() {
    let catalog = InstallerCatalog::new();
    let query = MockQuery {
        uncertain_ids: vec![ProviderId::ChatGPT],
        ..Default::default()
    };
    let detector = WindowsDetector::with_query(Box::new(query));

    let rep = detector.detect(catalog.get(ProviderId::ChatGPT).unwrap());
    assert_eq!(rep.state, DetectionState::DetectionUncertain);
    assert!(rep.executable_path.is_none());
    assert!(rep.details.contains("executable could not be resolved"));
}

#[test]
fn test_detection_failure_state_detected() {
    let catalog = InstallerCatalog::new();
    let query = MockQuery {
        failed_ids: vec![ProviderId::Gemini],
        ..Default::default()
    };
    let detector = WindowsDetector::with_query(Box::new(query));

    let rep = detector.detect(catalog.get(ProviderId::Gemini).unwrap());
    assert_eq!(rep.state, DetectionState::DetectionFailed);
    assert!(rep.details.contains("Detection query error"));
}

// ============================================================================
// 3. INSTALLATION PLANNER TESTS
// ============================================================================

#[test]
fn test_planner_skips_installed_installs_missing_prompts_uncertain() {
    let catalog = InstallerCatalog::new();
    let selected = vec![
        ProviderId::ChatGPT,
        ProviderId::Claude,
        ProviderId::Perplexity,
    ];

    let detections = vec![
        DetectionReport {
            provider_id: ProviderId::ChatGPT,
            state: DetectionState::Installed,
            details: "Found on disk".to_string(),
            executable_path: Some("C:\\ChatGPT.exe".to_string()),
            package_id: None,
        },
        DetectionReport {
            provider_id: ProviderId::Claude,
            state: DetectionState::NotInstalled,
            details: "Missing".to_string(),
            executable_path: None,
            package_id: None,
        },
        DetectionReport {
            provider_id: ProviderId::Perplexity,
            state: DetectionState::DetectionUncertain,
            details: "Registry entry found without binary".to_string(),
            executable_path: None,
            package_id: None,
        },
    ];

    let plan = InstallationPlan::build(&selected, &catalog, &detections);

    assert_eq!(plan.to_skip().len(), 1);
    assert_eq!(plan.to_skip()[0].provider_id, ProviderId::ChatGPT);

    assert_eq!(plan.to_install().len(), 1);
    assert_eq!(plan.to_install()[0].provider_id, ProviderId::Claude);

    assert_eq!(plan.uncertain().len(), 1);
    assert_eq!(plan.uncertain()[0].provider_id, ProviderId::Perplexity);
}

#[test]
fn test_planner_uncertain_resolution_proceed_or_skip() {
    let catalog = InstallerCatalog::new();
    let selected = vec![ProviderId::Grok];
    let detections = vec![DetectionReport {
        provider_id: ProviderId::Grok,
        state: DetectionState::DetectionUncertain,
        details: "Ambiguous registry key".to_string(),
        executable_path: None,
        package_id: None,
    }];

    // 1. User says proceed (reinstall)
    let mut plan1 = InstallationPlan::build(&selected, &catalog, &detections);
    plan1.resolve_uncertain(ProviderId::Grok, true);
    assert_eq!(plan1.to_install().len(), 1);
    assert_eq!(plan1.uncertain().len(), 0);

    // 2. User says skip (do not reinstall)
    let mut plan2 = InstallationPlan::build(&selected, &catalog, &detections);
    plan2.resolve_uncertain(ProviderId::Grok, false);
    assert_eq!(plan2.to_skip().len(), 1);
    assert_eq!(plan2.uncertain().len(), 0);
}

// ============================================================================
// 4. SECURITY & SOURCE VALIDATION TESTS
// ============================================================================

#[test]
fn test_security_rejects_insecure_http() {
    let res = SecurityValidator::validate_download_source(
        "http://insecure.site.com/setup.exe",
        "site.com",
    );
    assert!(matches!(
        res,
        Err(SecurityValidationError::InsecureProtocol(_))
    ));
}

#[test]
fn test_security_rejects_unexpected_host() {
    let res = SecurityValidator::validate_download_source(
        "https://malicious-site.com/gemini.exe",
        "google.com",
    );
    assert!(matches!(
        res,
        Err(SecurityValidationError::UnexpectedHost { .. })
    ));
}

#[test]
fn test_security_accepts_valid_subdomain_and_exact_host() {
    // Exact match
    let res1 = SecurityValidator::validate_download_source(
        "https://github.com/AnRkey/Grok-Desktop/releases/download/v1.3.0/setup.exe",
        "github.com",
    );
    assert!(res1.is_ok());

    // Subdomain match (dl.google.com matches google.com)
    let res2 = SecurityValidator::validate_download_source(
        "https://dl.google.com/installers/gemini/GeminiSetup.exe",
        "google.com",
    );
    assert!(res2.is_ok());
}

#[test]
fn test_security_validates_minimum_file_size() {
    let temp_file =
        std::env::temp_dir().join(format!("ai_hub_test_empty_{}.tmp", std::process::id()));
    std::fs::write(&temp_file, b"tiny").unwrap();

    let res = SecurityValidator::validate_downloaded_file(&temp_file, 1024);
    assert!(matches!(
        res,
        Err(SecurityValidationError::FileTooSmall { .. })
    ));

    let _ = std::fs::remove_file(&temp_file);
}

// ============================================================================
// 5. MICROSOFT STORE INSTALLER TESTS
// ============================================================================

#[derive(Debug, Default)]
struct MockWinget {
    available: bool,
    install_success: bool,
    user_cancelled: bool,
    timed_out: bool,
    uri_launched: bool,
}

impl WingetRunner for MockWinget {
    fn is_winget_available(&self) -> bool {
        self.available
    }

    fn install_store_product(&self, product_id: &str, _timeout: Duration) -> WingetInstallOutcome {
        if self.user_cancelled {
            WingetInstallOutcome::UserCancelled("User cancelled installation".to_string())
        } else if self.timed_out {
            WingetInstallOutcome::TimedOut(Duration::from_secs(300))
        } else if self.install_success {
            WingetInstallOutcome::Success(format!("Installed store app {product_id}"))
        } else {
            WingetInstallOutcome::Failed("Winget source msstore error".to_string())
        }
    }

    fn open_store_uri(&self, _product_id: &str) -> Result<(), String> {
        if self.uri_launched {
            Ok(())
        } else {
            Err("Failed to launch protocol handler".to_string())
        }
    }
}

#[test]
fn test_store_installer_winget_success() {
    let catalog = InstallerCatalog::new();
    let runner = MockWinget {
        available: true,
        install_success: true,
        user_cancelled: false,
        timed_out: false,
        uri_launched: false,
    };
    let installer = WindowsStoreInstaller::with_runner(Box::new(runner));
    let outcome = installer.install(catalog.get(ProviderId::ChatGPT).unwrap());

    assert_eq!(outcome.status, InstallStatus::Success);
    assert!(outcome
        .message
        .contains("Installed via Windows Package Manager"));
}

#[test]
fn test_store_installer_winget_fails_falls_back_to_store_uri() {
    let catalog = InstallerCatalog::new();
    let runner = MockWinget {
        available: true,
        install_success: false,
        user_cancelled: false,
        timed_out: false,
        uri_launched: true,
    };
    let installer = WindowsStoreInstaller::with_runner(Box::new(runner));
    let outcome = installer.install(catalog.get(ProviderId::Claude).unwrap());

    // Never claim unattended success! Returns PendingUserAction
    assert_eq!(outcome.status, InstallStatus::PendingUserAction);
    assert!(outcome
        .message
        .contains("Opened Microsoft Store for manual completion"));
}

#[test]
fn test_store_installer_winget_unavailable_launches_store_uri() {
    let catalog = InstallerCatalog::new();
    let runner = MockWinget {
        available: false,
        install_success: false,
        user_cancelled: false,
        timed_out: false,
        uri_launched: true,
    };
    let installer = WindowsStoreInstaller::with_runner(Box::new(runner));
    let outcome = installer.install(catalog.get(ProviderId::Perplexity).unwrap());

    assert_eq!(outcome.status, InstallStatus::PendingUserAction);
    assert!(outcome.message.contains("winget not found"));
}

// ============================================================================
// 6. EXECUTABLE INSTALLER TESTS (GROK & GEMINI BEHAVIOR)
// ============================================================================

#[derive(Debug, Default)]
struct MockDownloader {
    fail_download: bool,
    fail_redirect: bool,
    too_many_redirects: bool,
    redirect_url: Option<String>,
}

impl Downloader for MockDownloader {
    fn download(&self, _url: &str, dest: &Path, _hosts: &[String]) -> Result<u64, String> {
        if self.fail_download {
            Err("Network connection reset by peer".to_string())
        } else {
            let mut pe = vec![0u8; 1024];
            pe[0] = b'M';
            pe[1] = b'Z';
            pe[0x3C] = 0x40;
            pe[0x40] = b'P';
            pe[0x41] = b'E';
            pe[0x42] = 0;
            pe[0x43] = 0;
            pe[0x44] = 0x64; // AMD64 machine type
            pe[0x45] = 0x86;
            std::fs::write(dest, &pe)
                .map_err(|e| format!("Mock failed to write executable to {dest:?}: {e}"))?;
            Ok(1024)
        }
    }

    fn resolve_redirect(&self, _url: &str, _hosts: &[String]) -> Result<String, String> {
        if self.fail_redirect {
            Err("HTTP 404 Not Found".to_string())
        } else if self.too_many_redirects {
            Err("Download aborted: redirect limit exceeded (10 redirects)".to_string())
        } else {
            Ok(self.redirect_url.clone().unwrap_or_else(|| {
                "https://dl.google.com/installers/gemini/GeminiSetup.exe".to_string()
            }))
        }
    }
}

#[derive(Debug, Default)]
struct MockVerifier {
    status: Option<SignatureVerificationResult>,
}

impl SignatureVerifier for MockVerifier {
    fn verify(&self, _path: &Path) -> SignatureVerificationResult {
        self.status
            .clone()
            .unwrap_or(SignatureVerificationResult::Valid {
                publisher: "Google LLC".to_string(),
                details: "Signature OK".to_string(),
            })
    }
}

#[derive(Debug, Default)]
struct MockSpawner {
    exit_code: i32,
    fail_spawn: bool,
    timeout: bool,
    cancelled: bool,
}

impl InstallerProcessSpawner for MockSpawner {
    fn run_installer(
        &self,
        _exe: &Path,
        _args: &[String],
        _timeout: Duration,
    ) -> Result<ProcessExecutionOutcome, String> {
        if self.fail_spawn {
            Err("Process creation failed".to_string())
        } else if self.timeout {
            Ok(ProcessExecutionOutcome::TimedOut(Duration::from_secs(600)))
        } else if self.cancelled {
            Ok(ProcessExecutionOutcome::Cancelled(
                "User cancelled installation".to_string(),
            ))
        } else if self.exit_code == 0 {
            Ok(ProcessExecutionOutcome::Success)
        } else {
            Ok(ProcessExecutionOutcome::ExitCode(self.exit_code))
        }
    }
}

#[test]
fn test_executable_installer_gemini_success() {
    let catalog = InstallerCatalog::new();
    let installer = WindowsExecutableInstaller::with_deps(
        Box::new(MockDownloader::default()),
        Box::new(MockVerifier::default()),
        Box::new(MockSpawner {
            exit_code: 0,
            fail_spawn: false,
            timeout: false,
            cancelled: false,
        }),
    );

    let consent = ProviderConsent::new();
    let outcome = installer.install(catalog.get(ProviderId::Gemini).unwrap(), &consent);
    assert_eq!(outcome.status, InstallStatus::Success);
    assert!(outcome.message.contains("Installer executed successfully"));
}

#[test]
fn test_executable_installer_network_failure() {
    let catalog = InstallerCatalog::new();
    let installer = WindowsExecutableInstaller::with_deps(
        Box::new(MockDownloader {
            fail_download: true,
            ..Default::default()
        }),
        Box::new(MockVerifier::default()),
        Box::new(MockSpawner::default()),
    );

    let consent = ProviderConsent::new();
    let outcome = installer.install(catalog.get(ProviderId::Gemini).unwrap(), &consent);
    assert_eq!(outcome.status, InstallStatus::Failed);
    assert!(outcome.message.contains("Download failed"));
}

#[test]
fn test_executable_installer_unverified_requires_consent() {
    let catalog = InstallerCatalog::new();
    let installer = WindowsExecutableInstaller::with_deps(
        Box::new(MockDownloader::default()),
        Box::new(MockVerifier {
            status: Some(SignatureVerificationResult::UntrustedOrSelfSigned {
                publisher: Some("AnRkey".to_string()),
                reason: "Self-signed certificate".to_string(),
            }),
        }),
        Box::new(MockSpawner::default()),
    );

    // Without user consent: must skip execution!
    let mut no_consent = ProviderConsent::new();
    let outcome = installer.install(catalog.get(ProviderId::Grok).unwrap(), &no_consent);
    assert_eq!(outcome.status, InstallStatus::SkippedByUser);
    assert!(outcome.message.contains("user consent was not granted"));

    // With explicit provider-scoped user consent: executes!
    no_consent.grant(ProviderId::Grok);
    let outcome_consented = installer.install(catalog.get(ProviderId::Grok).unwrap(), &no_consent);
    assert_eq!(outcome_consented.status, InstallStatus::Success);
}

#[test]
fn test_executable_installer_nonzero_exit_code() {
    let catalog = InstallerCatalog::new();
    let installer = WindowsExecutableInstaller::with_deps(
        Box::new(MockDownloader::default()),
        Box::new(MockVerifier::default()),
        Box::new(MockSpawner {
            exit_code: 1603,
            fail_spawn: false,
            timeout: false,
            cancelled: false,
        }),
    );

    let consent = ProviderConsent::new();
    let outcome = installer.install(catalog.get(ProviderId::Gemini).unwrap(), &consent);
    assert_eq!(outcome.status, InstallStatus::Failed);
    assert!(outcome.message.contains("1603"));
}

// ============================================================================
// 7. AI-HUB AUTOMATIC LAUNCH TESTS
// ============================================================================

#[derive(Debug, Default)]
struct MockAppChecker {
    running_paths: Vec<String>,
    fail_spawn: bool,
}

impl WindowsProcessChecker for MockAppChecker {
    fn is_ai_hub_running(&self, expected_path: Option<&Path>) -> bool {
        if let Some(target) = expected_path {
            self.running_paths
                .iter()
                .any(|p| paths_refer_to_same_binary(Path::new(p), target))
        } else {
            false
        }
    }

    fn spawn_detached(&self, _exe: &Path) -> Result<u32, String> {
        if self.fail_spawn {
            Err("Permission denied starting app.exe".to_string())
        } else {
            Ok(9999)
        }
    }
}

struct TestTempDir {
    path: PathBuf,
}

impl TestTempDir {
    fn new(prefix: &str) -> Self {
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let count = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let pid = std::process::id();
        let time = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("ai_hub_{prefix}_{pid}_{time}_{count}"));
        std::fs::create_dir_all(&dir).unwrap();
        Self { path: dir }
    }
}

impl Drop for TestTempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn create_mock_amd64_pe_bytes() -> Vec<u8> {
    let mut bytes = vec![0u8; 128];
    bytes[0] = b'M';
    bytes[1] = b'Z';
    bytes[0x3C] = 0x40;
    bytes[0x3D] = 0;
    bytes[0x3E] = 0;
    bytes[0x3F] = 0;
    bytes[0x40] = b'P';
    bytes[0x41] = b'E';
    bytes[0x42] = 0;
    bytes[0x43] = 0;
    bytes[0x44] = 0x64;
    bytes[0x45] = 0x86;
    bytes
}

#[test]
fn test_launcher_does_not_spawn_duplicate_when_already_running() {
    let temp_dir = TestTempDir::new("launcher_dup_test");
    let mock_target = temp_dir.path.join("app.exe");
    std::fs::write(&mock_target, create_mock_amd64_pe_bytes()).unwrap();

    let launcher = WindowsAppLauncher::with_checker_and_search_dirs(
        Box::new(MockAppChecker {
            running_paths: vec![mock_target.to_string_lossy().to_string()],
            fail_spawn: false,
        }),
        vec![temp_dir.path.clone()],
    );

    let res = launcher
        .launch()
        .expect("Should report already running cleanly");
    assert!(res.contains("already running"));
}

// ============================================================================
// 8. ORCHESTRATOR & END-TO-END FLOW TESTS
// ============================================================================

struct MockOrchestratorBackend {
    detector: Arc<dyn ProviderDetector>,
    _installed_ids: Vec<ProviderId>,
}

impl PlatformInstallerBackend for MockOrchestratorBackend {
    fn detector(&self) -> Arc<dyn ProviderDetector> {
        self.detector.clone()
    }

    fn install_provider(
        &self,
        spec: &InstallerProviderSpec,
        _consent: &ProviderConsent,
    ) -> ProviderInstallOutcome {
        ProviderInstallOutcome {
            provider_id: spec.id,
            display_name: spec.display_name.clone(),
            status: InstallStatus::Success,
            message: "Installed successfully in test".to_string(),
            installed_location: Some("C:\\Mock\\app.exe".to_string()),
        }
    }

    fn verify_and_update_report(
        &self,
        report: &mut InstallationReport,
        _catalog: &InstallerCatalog,
    ) {
        for o in &mut report.outcomes {
            if o.status == InstallStatus::Success {
                o.message = format!("{}, verified", o.message);
            }
        }
    }

    fn launch_ai_hub(&self) -> Result<String, String> {
        Ok("AI-Hub launched with PID 12345".to_string())
    }
}

#[test]
fn test_orchestrator_end_to_end_skips_installed_and_installs_missing() {
    let catalog = InstallerCatalog::new();
    let query = MockQuery {
        installed_ids: vec![ProviderId::ChatGPT],
        ..Default::default()
    };
    let detector = Arc::new(WindowsDetector::with_query(Box::new(query)));

    let backend = Box::new(MockOrchestratorBackend {
        detector: detector.clone(),
        _installed_ids: vec![ProviderId::ChatGPT],
    });

    let orchestrator = InstallerOrchestrator::with_options(
        catalog.clone(),
        backend,
        true,
        ProviderConsent::from_providers(vec![ProviderId::Claude]),
    );

    let selected = vec![ProviderId::ChatGPT, ProviderId::Claude];
    let detections = orchestrator.run_pre_detection(&selected);
    let plan = orchestrator.build_plan(&selected, &detections);

    assert_eq!(plan.to_skip().len(), 1);
    assert_eq!(plan.to_skip()[0].provider_id, ProviderId::ChatGPT);
    assert_eq!(plan.to_install().len(), 1);
    assert_eq!(plan.to_install()[0].provider_id, ProviderId::Claude);

    let report = orchestrator.execute_plan(&plan);

    assert_eq!(report.outcomes.len(), 2);
    let chatgpt_outcome = report
        .outcomes
        .iter()
        .find(|o| o.provider_id == ProviderId::ChatGPT)
        .unwrap();
    assert_eq!(chatgpt_outcome.status, InstallStatus::AlreadyInstalled);

    let claude_outcome = report
        .outcomes
        .iter()
        .find(|o| o.provider_id == ProviderId::Claude)
        .unwrap();
    assert_eq!(claude_outcome.status, InstallStatus::Success);
    assert!(claude_outcome.message.contains("verified"));

    assert!(report.app_launched);
    assert!(report.format_summary().contains("INSTALLATION REPORT"));
}

#[test]
fn test_orchestrator_launch_failure_preserves_installation_report() {
    struct FailingLaunchBackend {
        detector: Arc<dyn ProviderDetector>,
    }

    impl PlatformInstallerBackend for FailingLaunchBackend {
        fn detector(&self) -> Arc<dyn ProviderDetector> {
            self.detector.clone()
        }
        fn install_provider(
            &self,
            spec: &InstallerProviderSpec,
            _c: &ProviderConsent,
        ) -> ProviderInstallOutcome {
            ProviderInstallOutcome {
                provider_id: spec.id,
                display_name: spec.display_name.clone(),
                status: InstallStatus::Success,
                message: "Success".to_string(),
                installed_location: None,
            }
        }
        fn verify_and_update_report(&self, _r: &mut InstallationReport, _c: &InstallerCatalog) {}
        fn launch_ai_hub(&self) -> Result<String, String> {
            Err("Binary not found on disk".to_string())
        }
    }

    let catalog = InstallerCatalog::new();
    let detector = Arc::new(WindowsDetector::with_query(Box::new(MockQuery::default())));
    let backend = Box::new(FailingLaunchBackend { detector });

    let orchestrator =
        InstallerOrchestrator::with_options(catalog.clone(), backend, true, ProviderConsent::new());
    let selected = vec![ProviderId::Gemini];
    let detections = orchestrator.run_pre_detection(&selected);
    let plan = orchestrator.build_plan(&selected, &detections);

    let report = orchestrator.execute_plan(&plan);

    assert_eq!(report.outcomes[0].status, InstallStatus::Success);
    assert!(!report.app_launched);
    assert!(report
        .app_launch_message
        .as_ref()
        .unwrap()
        .contains("Binary not found"));
    assert!(report.format_summary().contains("Gemini"));
}

#[test]
fn test_security_rejects_subdomain_spoofing_lookalikes() {
    let res1 = SecurityValidator::validate_download_source(
        "https://evilgoogle.com/gemini.exe",
        "google.com",
    );
    assert!(matches!(
        res1,
        Err(SecurityValidationError::UnexpectedHost { .. })
    ));

    let res2 = SecurityValidator::validate_download_source(
        "https://evilgoogle.com/gemini.exe",
        "*.google.com",
    );
    assert!(matches!(
        res2,
        Err(SecurityValidationError::UnexpectedHost { .. })
    ));

    let res3 = SecurityValidator::validate_download_source(
        "https://dl.google.com/gemini.exe",
        "*.google.com",
    );
    assert!(res3.is_ok());

    let res4 = SecurityValidator::validate_download_source(
        "https://google.com/gemini.exe",
        "*.google.com",
    );
    assert!(res4.is_ok());
}

#[test]
fn test_windows_verifier_preserves_already_installed_and_failed_statuses() {
    let catalog = InstallerCatalog::new();
    let query = MockQuery {
        installed_ids: vec![ProviderId::ChatGPT, ProviderId::Claude],
        ..Default::default()
    };
    let detector = Arc::new(WindowsDetector::with_query(Box::new(query)));
    let verifier = WindowsVerifier::new(detector);

    let mut report = InstallationReport::new("Windows".to_string(), "x86_64".to_string());
    report.add_outcome(ProviderInstallOutcome {
        provider_id: ProviderId::ChatGPT,
        display_name: "ChatGPT".to_string(),
        status: InstallStatus::AlreadyInstalled,
        message: "Already installed on disk".to_string(),
        installed_location: Some("C:\\Mock\\app.exe".to_string()),
    });
    report.add_outcome(ProviderInstallOutcome {
        provider_id: ProviderId::Claude,
        display_name: "Claude".to_string(),
        status: InstallStatus::Failed,
        message: "Failed exit code 1".to_string(),
        installed_location: None,
    });
    report.add_outcome(ProviderInstallOutcome {
        provider_id: ProviderId::Gemini,
        display_name: "Gemini".to_string(),
        status: InstallStatus::SkippedByUser,
        message: "User declined consent".to_string(),
        installed_location: None,
    });

    verifier.verify_report(&mut report, &catalog);

    assert_eq!(report.outcomes[0].status, InstallStatus::AlreadyInstalled);
    assert_eq!(report.outcomes[1].status, InstallStatus::Failed);
    assert_eq!(report.outcomes[2].status, InstallStatus::SkippedByUser);
}

#[test]
fn test_windows_verifier_promotes_pending_user_action_when_installed() {
    let catalog = InstallerCatalog::new();
    let query = MockQuery {
        installed_ids: vec![ProviderId::Perplexity],
        ..Default::default()
    };
    let detector = Arc::new(WindowsDetector::with_query(Box::new(query)));
    let verifier = WindowsVerifier::new(detector);

    let mut report = InstallationReport::new("Windows".to_string(), "x86_64".to_string());
    report.add_outcome(ProviderInstallOutcome {
        provider_id: ProviderId::Perplexity,
        display_name: "Perplexity".to_string(),
        status: InstallStatus::PendingUserAction,
        message: "Opened Microsoft Store for interactive installation".to_string(),
        installed_location: None,
    });

    verifier.verify_report(&mut report, &catalog);

    assert_eq!(report.outcomes[0].status, InstallStatus::Success);
    assert!(report.outcomes[0].message.contains("verified on host"));
    assert_eq!(
        report.outcomes[0].installed_location,
        Some("C:\\Mock\\app.exe".to_string())
    );
}

#[test]
fn test_store_installer_rejects_malicious_product_id() {
    let runner = MockWinget {
        available: true,
        install_success: true,
        user_cancelled: false,
        timed_out: false,
        uri_launched: true,
    };
    let installer = WindowsStoreInstaller::with_runner(Box::new(runner));

    let malicious_spec = InstallerProviderSpec {
        id: ProviderId::ChatGPT,
        display_name: "ChatGPT".to_string(),
        vendor: "OpenAI".to_string(),
        description: "Test".to_string(),
        windows_source: Some(super::catalog::InstallSource::MicrosoftStore {
            product_id: "9NT1R1C2HH7J & calc.exe".to_string(),
            store_url: "https://example.com".to_string(),
        }),
        linux_source: None,
        candidate_executables: vec![],
        candidate_registry_keys: vec![],
        candidate_store_package_names: vec![],
    };

    let outcome = installer.install(&malicious_spec);
    assert_eq!(outcome.status, InstallStatus::Failed);
    assert!(outcome
        .message
        .contains("Invalid Microsoft Store product ID"));
}

#[test]
#[cfg(target_os = "windows")]
fn test_detector_odd_byte_aligned_shortcut_extraction() {
    let target = "C:\\Windows\\notepad.exe";
    let utf16_bytes: Vec<u8> = target
        .encode_utf16()
        .flat_map(|u| u.to_le_bytes())
        .collect();

    let mut payload = vec![0xEE];
    payload.extend_from_slice(&utf16_bytes);
    payload.extend_from_slice(&[0x00, 0x00]);

    let candidates = vec!["notepad.exe".to_string()];
    let res =
        super::platform::windows::detector::extract_executable_from_lnk(&payload, &candidates);
    assert_eq!(res, Some(target.to_string()));
}

// ============================================================================
// PRIORITY 1 REGRESSION TESTS — GEMINI HOST VALIDATION
// ============================================================================

#[test]
fn test_priority_1_gemini_google_accepted() {
    let allowed = ["gemini.google", "dl.google.com", "google.com"];
    let res = SecurityValidator::validate_url_against_hosts(
        "https://gemini.google/download/windows/",
        &allowed,
    );
    assert!(res.is_ok());
    assert_eq!(res.unwrap().host_str(), Some("gemini.google"));
}

#[test]
fn test_priority_1_google_com_accepted_only_where_configured() {
    let only_gemini_google = ["gemini.google"];
    let res1 = SecurityValidator::validate_url_against_hosts(
        "https://google.com/download/gemini",
        &only_gemini_google,
    );
    assert!(matches!(
        res1,
        Err(SecurityValidationError::UnexpectedHost { .. })
    ));

    let with_google_com = ["gemini.google", "google.com"];
    let res2 = SecurityValidator::validate_url_against_hosts(
        "https://google.com/download/gemini",
        &with_google_com,
    );
    assert!(res2.is_ok());
}

#[test]
fn test_priority_1_evilgoogle_rejected() {
    let allowed = ["gemini.google", "google.com"];
    let res =
        SecurityValidator::validate_url_against_hosts("https://evilgoogle.com/download", &allowed);
    assert!(matches!(
        res,
        Err(SecurityValidationError::UnexpectedHost { .. })
    ));
}

#[test]
fn test_priority_1_gemini_google_attacker_rejected() {
    let allowed = ["gemini.google"];
    let res = SecurityValidator::validate_url_against_hosts(
        "https://gemini.google.attacker.com/download",
        &allowed,
    );
    assert!(matches!(
        res,
        Err(SecurityValidationError::UnexpectedHost { .. })
    ));
}

#[test]
fn test_priority_1_unrelated_domains_rejected() {
    let allowed = ["gemini.google", "dl.google.com", "google.com"];
    for bad_url in [
        "https://attacker.com/gemini.exe",
        "https://bing.com/gemini.exe",
        "https://google.com.evil.org/gemini.exe",
    ] {
        let res = SecurityValidator::validate_url_against_hosts(bad_url, &allowed);
        assert!(
            matches!(res, Err(SecurityValidationError::UnexpectedHost { .. })),
            "Expected bad_url {bad_url} to be rejected"
        );
    }
}

// ============================================================================
// PRIORITY 2 REGRESSION TESTS — PROVIDER-SCOPED UNVERIFIED CONSENT
// ============================================================================

#[test]
fn test_priority_2_1_grok_consent_followed_by_gemini_publisher_mismatch() {
    let catalog = InstallerCatalog::new();
    let installer = WindowsExecutableInstaller::with_deps(
        Box::new(MockDownloader::default()),
        Box::new(MockVerifier {
            status: Some(SignatureVerificationResult::Valid {
                publisher: "Untrusted Corporation".to_string(), // Mismatched publisher for Gemini!
                details: "Signed by untrusted".to_string(),
            }),
        }),
        Box::new(MockSpawner::default()),
    );

    // Consent granted only for Grok
    let mut consent = ProviderConsent::new();
    consent.grant(ProviderId::Grok);

    // Gemini MUST fail mandatory publisher verification despite Grok consent!
    let outcome = installer.install(catalog.get(ProviderId::Gemini).unwrap(), &consent);
    assert_eq!(outcome.status, InstallStatus::Failed);
    assert!(outcome
        .message
        .contains("does not match mandatory expected publisher"));
}

#[test]
fn test_priority_2_2_grok_consent_followed_by_future_provider() {
    let _catalog = InstallerCatalog::new();
    let installer = WindowsExecutableInstaller::with_deps(
        Box::new(MockDownloader::default()),
        Box::new(MockVerifier {
            status: Some(SignatureVerificationResult::UntrustedOrSelfSigned {
                publisher: Some("FutureVendor".to_string()),
                reason: "Self-signed".to_string(),
            }),
        }),
        Box::new(MockSpawner::default()),
    );

    // Consent granted only for Grok
    let mut consent = ProviderConsent::new();
    consent.grant(ProviderId::Grok);

    // A future third-party direct download provider (or Grok with unconsented ID)
    let fake_future_spec = InstallerProviderSpec {
        id: ProviderId::Claude, // Simulate unconsented provider
        display_name: "Future AI".to_string(),
        vendor: "FutureVendor".to_string(),
        description: "Test".to_string(),
        windows_source: Some(super::catalog::InstallSource::DirectDownload {
            url: "https://example.com/future.exe".to_string(),
            allowed_hosts: vec!["example.com".to_string()],
            expected_filename: "future.exe".to_string(),
            publisher_name: None,
            is_third_party: true,
        }),
        linux_source: None,
        candidate_executables: vec![],
        candidate_registry_keys: vec![],
        candidate_store_package_names: vec![],
    };

    let outcome = installer.install(&fake_future_spec, &consent);
    assert_eq!(outcome.status, InstallStatus::SkippedByUser);
    assert!(outcome
        .message
        .contains("Provider-scoped user consent was not granted"));
}

#[test]
fn test_priority_2_3_gemini_valid_google_signature() {
    let catalog = InstallerCatalog::new();
    let installer = WindowsExecutableInstaller::with_deps(
        Box::new(MockDownloader::default()),
        Box::new(MockVerifier {
            status: Some(SignatureVerificationResult::Valid {
                publisher: "Google LLC".to_string(),
                details: "Valid signature".to_string(),
            }),
        }),
        Box::new(MockSpawner::default()),
    );

    let consent = ProviderConsent::new();
    let outcome = installer.install(catalog.get(ProviderId::Gemini).unwrap(), &consent);
    assert_eq!(outcome.status, InstallStatus::Success);
}

#[test]
fn test_priority_2_4_gemini_valid_signature_from_unrelated_publisher() {
    let catalog = InstallerCatalog::new();
    let installer = WindowsExecutableInstaller::with_deps(
        Box::new(MockDownloader::default()),
        Box::new(MockVerifier {
            status: Some(SignatureVerificationResult::Valid {
                publisher: "Another Company Ltd".to_string(),
                details: "Valid signature but unrelated publisher".to_string(),
            }),
        }),
        Box::new(MockSpawner::default()),
    );

    let mut consent = ProviderConsent::new();
    consent.grant(ProviderId::Gemini); // Even if consent was given, publisher mismatch must fail!

    let outcome = installer.install(catalog.get(ProviderId::Gemini).unwrap(), &consent);
    assert_eq!(outcome.status, InstallStatus::Failed);
    assert!(outcome
        .message
        .contains("does not match mandatory expected publisher"));
}

#[test]
fn test_priority_2_5_grok_without_explicit_consent() {
    let catalog = InstallerCatalog::new();
    let installer = WindowsExecutableInstaller::with_deps(
        Box::new(MockDownloader::default()),
        Box::new(MockVerifier {
            status: Some(SignatureVerificationResult::UntrustedOrSelfSigned {
                publisher: Some("AnRkey".to_string()),
                reason: "Community release".to_string(),
            }),
        }),
        Box::new(MockSpawner::default()),
    );

    let empty_consent = ProviderConsent::new();
    let outcome = installer.install(catalog.get(ProviderId::Grok).unwrap(), &empty_consent);
    assert_eq!(outcome.status, InstallStatus::SkippedByUser);
    assert!(outcome
        .message
        .contains("Provider-scoped user consent was not granted"));
}

#[test]
fn test_priority_2_6_grok_with_explicit_provider_scoped_consent() {
    let catalog = InstallerCatalog::new();
    let installer = WindowsExecutableInstaller::with_deps(
        Box::new(MockDownloader::default()),
        Box::new(MockVerifier {
            status: Some(SignatureVerificationResult::UntrustedOrSelfSigned {
                publisher: Some("AnRkey".to_string()),
                reason: "Community release".to_string(),
            }),
        }),
        Box::new(MockSpawner::default()),
    );

    let mut consent = ProviderConsent::new();
    consent.grant(ProviderId::Grok);

    let outcome = installer.install(catalog.get(ProviderId::Grok).unwrap(), &consent);
    assert_eq!(outcome.status, InstallStatus::Success);
}

// ============================================================================
// PRIORITY 3 REGRESSION TESTS — PERPLEXITY DETECTION FALSE POSITIVES
// ============================================================================

#[test]
fn test_priority_3_actual_perplexity_installation() {
    let state = verify_perplexity_identity(
        "C:\\Users\\User\\AppData\\Local\\Programs\\Perplexity\\Perplexity.exe",
        Some("Perplexity"),
    );
    assert_eq!(state, Some(DetectionState::Installed));

    let state_beta = verify_perplexity_identity(
        "C:\\Users\\User\\AppData\\Local\\Programs\\Perplexity\\comet.exe",
        Some("Perplexity Comet"),
    );
    assert_eq!(state_beta, Some(DetectionState::Installed));
}

#[test]
fn test_priority_3_unrelated_apache_comet() {
    let catalog = InstallerCatalog::new();
    let query = MockQuery {
        apache_comet: true,
        ..Default::default()
    };
    let detector = WindowsDetector::with_query(Box::new(query));

    let report = detector.detect(catalog.get(ProviderId::Perplexity).unwrap());
    assert_eq!(report.state, DetectionState::NotInstalled);
    assert!(!report.details.contains("Apache"));
}

#[test]
fn test_priority_3_comet_backup() {
    let catalog = InstallerCatalog::new();
    let query = MockQuery {
        comet_backup: true,
        ..Default::default()
    };
    let detector = WindowsDetector::with_query(Box::new(query));

    let report = detector.detect(catalog.get(ProviderId::Perplexity).unwrap());
    assert_eq!(report.state, DetectionState::NotInstalled);
    assert!(!report.details.contains("Backup"));
}

#[test]
fn test_priority_3_generic_comet_on_path() {
    let catalog = InstallerCatalog::new();
    let query = MockQuery {
        generic_comet_on_path: true,
        ..Default::default()
    };
    let detector = WindowsDetector::with_query(Box::new(query));

    let report = detector.detect(catalog.get(ProviderId::Perplexity).unwrap());
    // Generic comet.exe on PATH without Perplexity branding must NEVER be classified as Installed!
    assert_ne!(report.state, DetectionState::Installed);
}

#[test]
fn test_priority_3_unknown_publisher() {
    let catalog = InstallerCatalog::new();
    let query = MockQuery {
        unknown_publisher_comet: true,
        ..Default::default()
    };
    let detector = WindowsDetector::with_query(Box::new(query));

    let report = detector.detect(catalog.get(ProviderId::Perplexity).unwrap());
    assert_eq!(report.state, DetectionState::DetectionUncertain);
}

#[test]
fn test_priority_3_unresolvable_shortcut() {
    let catalog = InstallerCatalog::new();
    let query = MockQuery {
        unresolvable_shortcut: true,
        ..Default::default()
    };
    let detector = WindowsDetector::with_query(Box::new(query));

    let report = detector.detect(catalog.get(ProviderId::Perplexity).unwrap());
    assert_eq!(report.state, DetectionState::DetectionUncertain);
    assert!(report
        .details
        .contains("target executable could not be verified"));
}

// ============================================================================
// PRIORITY 4 REGRESSION TESTS — AI-HUB DUPLICATE PROCESS DETECTION
// ============================================================================

#[test]
fn test_priority_4_actual_ai_hub_process() {
    let target = Path::new("C:\\AI-Hub\\app.exe");
    let checker = MockAppChecker {
        running_paths: vec!["C:\\AI-Hub\\app.exe".to_string()],
        fail_spawn: false,
    };
    assert!(checker.is_ai_hub_running(Some(target)));
}

#[test]
fn test_priority_4_unrelated_app_exe() {
    let target = Path::new("C:\\AI-Hub\\app.exe");
    let checker = MockAppChecker {
        running_paths: vec!["C:\\ElectronApp\\app.exe".to_string()],
        fail_spawn: false,
    };
    assert!(!checker.is_ai_hub_running(Some(target)));
}

#[test]
fn test_priority_4_multiple_unrelated_app_exe() {
    let target = Path::new("C:\\AI-Hub\\app.exe");
    let checker = MockAppChecker {
        running_paths: vec![
            "C:\\PythonTool\\app.exe".to_string(),
            "C:\\GameClient\\app.exe".to_string(),
            "D:\\Other\\app.exe".to_string(),
        ],
        fail_spawn: false,
    };
    assert!(!checker.is_ai_hub_running(Some(target)));
}

#[test]
fn test_priority_4_already_running_ai_hub() {
    let temp_dir = TestTempDir::new("priority4_running_test");
    let mock_binary = temp_dir.path.join("app.exe");
    std::fs::write(&mock_binary, create_mock_amd64_pe_bytes()).unwrap();

    let launcher = WindowsAppLauncher::with_checker_and_search_dirs(
        Box::new(MockAppChecker {
            running_paths: vec![mock_binary.to_string_lossy().to_string()],
            fail_spawn: false,
        }),
        vec![temp_dir.path.clone()],
    );

    let res = launcher.launch().unwrap();
    assert!(res.contains("already running (duplicate instance suppressed)"));
}

#[test]
fn test_priority_4_missing_executable_path() {
    let checker = MockAppChecker {
        running_paths: vec!["C:\\SomeDir\\app.exe".to_string()],
        fail_spawn: false,
    };
    assert!(!checker.is_ai_hub_running(None));
}

// ============================================================================
// PRIORITY 5 REGRESSION TESTS — SECURE REDIRECTS AND URL PARSING
// ============================================================================

#[test]
fn test_priority_5_normal_approved_url() {
    let allowed = ["gemini.google", "dl.google.com"];
    let res = SecurityValidator::validate_url_against_hosts(
        "https://gemini.google/download/windows/",
        &allowed,
    );
    assert!(res.is_ok());
}

#[test]
fn test_priority_5_userinfo_bypass() {
    let allowed = ["gemini.google"];
    let res1 = SecurityValidator::validate_url_against_hosts(
        "https://attacker:secret@gemini.google/download",
        &allowed,
    );
    assert!(matches!(res1, Err(SecurityValidationError::InvalidUrl(_))));

    let res2 = SecurityValidator::validate_url_against_hosts(
        "https://gemini.google:pwd@attacker.com/download",
        &allowed,
    );
    assert!(matches!(res2, Err(SecurityValidationError::InvalidUrl(_))));
}

#[test]
fn test_priority_5_lookalike_host() {
    let allowed = ["gemini.google"];
    let res = SecurityValidator::validate_url_against_hosts(
        "https://evilgemini.google/download",
        &allowed,
    );
    assert!(matches!(
        res,
        Err(SecurityValidationError::UnexpectedHost { .. })
    ));
}

#[test]
fn test_priority_5_redirect_to_attacker_domain() {
    let allowed = ["gemini.google", "dl.google.com"];
    let res = SecurityValidator::validate_url_against_hosts(
        "https://attacker-controlled-site.com/payload.exe",
        &allowed,
    );
    assert!(matches!(
        res,
        Err(SecurityValidationError::UnexpectedHost { .. })
    ));
}

#[test]
fn test_priority_5_multiple_approved_redirects() {
    let allowed = ["gemini.google", "dl.google.com", "google.com"];
    let hop1 = "https://gemini.google/download/windows/";
    let hop2 = "https://dl.google.com/tag/s/appguid/GeminiSetup.exe";

    assert!(SecurityValidator::validate_url_against_hosts(hop1, &allowed).is_ok());
    assert!(SecurityValidator::validate_url_against_hosts(hop2, &allowed).is_ok());
}

#[test]
fn test_priority_5_http_downgrade() {
    let allowed = ["gemini.google"];
    let res =
        SecurityValidator::validate_url_against_hosts("http://gemini.google/download", &allowed);
    assert!(matches!(
        res,
        Err(SecurityValidationError::InsecureProtocol(_))
    ));
}

#[test]
fn test_priority_5_excessive_redirects() {
    let max = 10;
    assert!(SecurityValidator::validate_redirect_hops(0, max).is_ok());
    assert!(SecurityValidator::validate_redirect_hops(9, max).is_ok());
    let res = SecurityValidator::validate_redirect_hops(10, max);
    assert_eq!(res, Err(SecurityValidationError::TooManyRedirects(10)));
    let res2 = SecurityValidator::validate_redirect_hops(15, max);
    assert_eq!(res2, Err(SecurityValidationError::TooManyRedirects(15)));

    // Verify through executable installer with MockDownloader
    let catalog = InstallerCatalog::new();
    let installer = WindowsExecutableInstaller::with_deps(
        Box::new(MockDownloader {
            too_many_redirects: true,
            ..Default::default()
        }),
        Box::new(MockVerifier::default()),
        Box::new(MockSpawner::default()),
    );
    let outcome = installer.install(
        catalog.get(ProviderId::Gemini).unwrap(),
        &ProviderConsent::new(),
    );
    assert_eq!(outcome.status, InstallStatus::Failed);
    assert!(outcome.message.contains("redirect limit exceeded"));
}

#[test]
fn test_priority_5_html_response_disguised_as_exe() {
    let temp_file =
        std::env::temp_dir().join(format!("ai_hub_test_fake_html_{}.exe", std::process::id()));
    std::fs::write(
        &temp_file,
        b"<!DOCTYPE html><html><head><title>404 Not Found</title></head><body>Error</body></html>",
    )
    .unwrap();

    let res = SecurityValidator::validate_downloaded_executable(&temp_file, 32);
    assert!(matches!(
        res,
        Err(SecurityValidationError::InvalidExecutableHeader(_))
    ));

    let _ = std::fs::remove_file(&temp_file);
}

#[test]
fn test_priority_5_invalid_pe_header() {
    let temp_file =
        std::env::temp_dir().join(format!("ai_hub_test_corrupted_{}.exe", std::process::id()));
    let mut garbage = vec![0x99; 256];
    garbage[0] = b'M';
    garbage[1] = b'Z'; // MZ present but no valid PE header offset
    std::fs::write(&temp_file, &garbage).unwrap();

    let res = SecurityValidator::validate_downloaded_executable(&temp_file, 64);
    assert!(matches!(
        res,
        Err(SecurityValidationError::InvalidExecutableHeader(_))
    ));

    let _ = std::fs::remove_file(&temp_file);
}

#[test]
fn test_priority_5_valid_pe_header() {
    let temp_file =
        std::env::temp_dir().join(format!("ai_hub_test_valid_{}.exe", std::process::id()));
    let mut valid_pe = vec![0u8; 512];
    valid_pe[0] = b'M';
    valid_pe[1] = b'Z';
    valid_pe[0x3C] = 0x80; // PE signature offset at 128
    valid_pe[0x80] = b'P';
    valid_pe[0x81] = b'E';
    valid_pe[0x82] = 0;
    valid_pe[0x83] = 0;
    valid_pe[0x84] = 0x64;
    valid_pe[0x85] = 0x86; // IMAGE_FILE_MACHINE_AMD64 (0x8664)
    std::fs::write(&temp_file, &valid_pe).unwrap();

    let res = SecurityValidator::validate_downloaded_executable(&temp_file, 64);
    assert!(res.is_ok());

    let _ = std::fs::remove_file(&temp_file);
}

// ============================================================================
// PRIORITY 6 REGRESSION TESTS — PROCESS TIMEOUTS & CANCELLATION
// ============================================================================

#[test]
fn test_priority_6_executable_installer_timeout() {
    let catalog = InstallerCatalog::new();
    let installer = WindowsExecutableInstaller::with_deps(
        Box::new(MockDownloader::default()),
        Box::new(MockVerifier::default()),
        Box::new(MockSpawner {
            timeout: true,
            ..Default::default()
        }),
    );

    let outcome = installer.install(
        catalog.get(ProviderId::Gemini).unwrap(),
        &ProviderConsent::new(),
    );
    assert_eq!(outcome.status, InstallStatus::Failed);
    assert!(outcome.message.contains("timed out"));
}

#[test]
fn test_priority_6_winget_cancellation_does_not_open_store_gui() {
    let catalog = InstallerCatalog::new();
    let runner = MockWinget {
        available: true,
        install_success: false,
        user_cancelled: true,
        timed_out: false,
        uri_launched: false,
    };
    let installer = WindowsStoreInstaller::with_runner(Box::new(runner));
    let outcome = installer.install(catalog.get(ProviderId::ChatGPT).unwrap());

    // When cancelled by user, it must NOT fall back to Store GUI!
    assert_eq!(outcome.status, InstallStatus::SkippedByUser);
    assert!(outcome.message.contains("cancelled by user"));
}

#[test]
fn test_priority_6_winget_timeout_does_not_open_store_gui() {
    let catalog = InstallerCatalog::new();
    let runner = MockWinget {
        available: true,
        install_success: false,
        user_cancelled: false,
        timed_out: true,
        uri_launched: false,
    };
    let installer = WindowsStoreInstaller::with_runner(Box::new(runner));
    let outcome = installer.install(catalog.get(ProviderId::ChatGPT).unwrap());

    // On timeout, must fail rather than popping up interactive Store GUI
    assert_eq!(outcome.status, InstallStatus::Failed);
    assert!(outcome.message.contains("timed out"));
}

// ============================================================================
// PRIORITY 7 REGRESSION TESTS — REGISTRY ERROR HANDLING
// ============================================================================

#[test]
fn test_priority_7_access_denied_returns_detection_failed() {
    let catalog = InstallerCatalog::new();
    let query = MockQuery {
        access_denied: true,
        ..Default::default()
    };
    let detector = WindowsDetector::with_query(Box::new(query));

    let report = detector.detect(catalog.get(ProviderId::ChatGPT).unwrap());
    // Permission failure must NOT silently report NotInstalled!
    assert_eq!(report.state, DetectionState::DetectionFailed);
    assert!(report.details.contains("access denied"));
}

#[test]
fn test_priority_7_missing_key_returns_not_installed() {
    let catalog = InstallerCatalog::new();
    let query = MockQuery::default(); // default returns Ok(None) -> missing key
    let detector = WindowsDetector::with_query(Box::new(query));

    let report = detector.detect(catalog.get(ProviderId::ChatGPT).unwrap());
    assert_eq!(report.state, DetectionState::NotInstalled);
}

#[test]
fn test_priority_7_general_query_failure_returns_detection_failed() {
    let catalog = InstallerCatalog::new();
    let query = MockQuery {
        general_error: true,
        ..Default::default()
    };
    let detector = WindowsDetector::with_query(Box::new(query));

    let report = detector.detect(catalog.get(ProviderId::ChatGPT).unwrap());
    assert_eq!(report.state, DetectionState::DetectionFailed);
    assert!(report.details.contains("failed during inspection"));
}

#[test]
fn test_priority_7_optional_source_succeeds_when_registry_fails() {
    let catalog = InstallerCatalog::new();
    let query = MockQuery {
        access_denied: true,
        fallback_shortcut_id: Some(ProviderId::ChatGPT),
        ..Default::default()
    };
    let detector = WindowsDetector::with_query(Box::new(query));

    let report = detector.detect(catalog.get(ProviderId::ChatGPT).unwrap());
    // Successful shortcut detection overrides preceding registry permission failure
    assert_eq!(report.state, DetectionState::Installed);
    assert!(report.executable_path.is_some());
}

// ============================================================================
// PRIORITY 8 REGRESSION TESTS — POST-INSTALLATION VERIFICATION
// ============================================================================

#[test]
fn test_priority_8_command_exit_zero_but_not_detected_fails_verification() {
    let catalog = InstallerCatalog::new();
    // Detector returns NotInstalled
    let query = MockQuery::default();
    let detector = Arc::new(WindowsDetector::with_query(Box::new(query)));
    let verifier = WindowsVerifier::new(detector);

    let mut report = InstallationReport::new("Windows".to_string(), "x86_64".to_string());
    report.add_outcome(ProviderInstallOutcome {
        provider_id: ProviderId::Gemini,
        display_name: "Gemini".to_string(),
        status: InstallStatus::Success, // Command returned code 0
        message: "Installer executed successfully".to_string(),
        installed_location: None,
    });

    verifier.verify_report(&mut report, &catalog);

    // Status MUST be converted to Failed because post-detection failed!
    assert_eq!(report.outcomes[0].status, InstallStatus::Failed);
    assert!(report.outcomes[0]
        .message
        .contains("post-installation verification failed"));
    assert!(report.outcomes[0].message.contains("reported exit code 0"));
}

#[test]
fn test_priority_8_command_exit_zero_and_detected_verifies_success() {
    let catalog = InstallerCatalog::new();
    // Detector returns Installed
    let query = MockQuery {
        installed_ids: vec![ProviderId::Gemini],
        ..Default::default()
    };
    let detector = Arc::new(WindowsDetector::with_query(Box::new(query)));
    let verifier = WindowsVerifier::new(detector);

    let mut report = InstallationReport::new("Windows".to_string(), "x86_64".to_string());
    report.add_outcome(ProviderInstallOutcome {
        provider_id: ProviderId::Gemini,
        display_name: "Gemini".to_string(),
        status: InstallStatus::Success,
        message: "Installer executed successfully".to_string(),
        installed_location: None,
    });

    verifier.verify_report(&mut report, &catalog);

    assert_eq!(report.outcomes[0].status, InstallStatus::Success);
    assert!(report.outcomes[0].message.contains("verified on host"));
    assert!(report.outcomes[0].installed_location.is_some());
}

#[test]
fn test_priority_8_pending_user_action_not_installed_remains_pending() {
    let catalog = InstallerCatalog::new();
    let query = MockQuery::default(); // NotInstalled
    let detector = Arc::new(WindowsDetector::with_query(Box::new(query)));
    let verifier = WindowsVerifier::new(detector);

    let mut report = InstallationReport::new("Windows".to_string(), "x86_64".to_string());
    report.add_outcome(ProviderInstallOutcome {
        provider_id: ProviderId::Perplexity,
        display_name: "Perplexity".to_string(),
        status: InstallStatus::PendingUserAction,
        message: "Opened Microsoft Store for manual completion".to_string(),
        installed_location: None,
    });

    verifier.verify_report(&mut report, &catalog);

    assert_eq!(report.outcomes[0].status, InstallStatus::PendingUserAction);
}

// ============================================================================
// 10. CRITICAL REGRESSION TESTS (WINDOWS INSTALLER REMEDIATION)
// ============================================================================

#[derive(Debug)]
struct StatePollingDetector {
    call_count: std::sync::atomic::AtomicUsize,
    transition_at: usize,
    target_state: DetectionState,
}

impl ProviderDetector for StatePollingDetector {
    fn detect(&self, spec: &InstallerProviderSpec) -> DetectionReport {
        let count = self
            .call_count
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let state = if count >= self.transition_at {
            self.target_state
        } else {
            DetectionState::NotInstalled
        };
        DetectionReport {
            provider_id: spec.id,
            state,
            details: format!("Polling attempt {count}"),
            executable_path: if state == DetectionState::Installed {
                Some("C:\\Mock\\chatgpt-classic.exe".to_string())
            } else {
                None
            },
            package_id: if state == DetectionState::Installed {
                Some("OpenAI.ChatGPT-Desktop_1.2026.190.0_x64__2p2nqsd0c76g0".to_string())
            } else {
                None
            },
        }
    }
}

#[test]
fn test_regression_chatgpt_classic_executable_identification() {
    let catalog = InstallerCatalog::new();
    let spec = catalog.get(ProviderId::ChatGPT).expect("ChatGPT spec");
    assert!(spec
        .candidate_executables
        .contains(&"ChatGPT Classic.exe".to_string()));
    assert!(spec
        .candidate_executables
        .contains(&"chatgpt-classic.exe".to_string()));
    assert!(spec
        .candidate_registry_keys
        .contains(&"ChatGPT Classic".to_string()));

    let reg = crate::registry::provider_registry::ProviderRegistry::new();
    let def = reg.get(ProviderId::ChatGPT).expect("ChatGPT definition");
    assert!(def
        .candidate_windows_executables
        .contains(&"ChatGPT Classic.exe".to_string()));
    assert!(def
        .candidate_windows_executables
        .contains(&"chatgpt-classic.exe".to_string()));
    assert!(def
        .candidate_windows_registry_keys
        .contains(&"ChatGPT Classic".to_string()));
}

#[test]
fn test_regression_exact_appx_package_identity_matching() {
    let spec = InstallerCatalog::new()
        .get(ProviderId::ChatGPT)
        .cloned()
        .unwrap();
    let is_match = |pkg_name: &str| {
        let lower_pkg = pkg_name.to_lowercase();
        spec.candidate_store_package_names.iter().any(|pkg| {
            let lower_cand = pkg.to_lowercase();
            lower_pkg == lower_cand || lower_pkg.starts_with(&format!("{lower_cand}_"))
        })
    };

    assert!(is_match(
        "OpenAI.ChatGPT-Desktop_1.2026.190.0_x64__2p2nqsd0c76g0"
    ));
    assert!(is_match(
        "openai.chatgpt-desktop_1.2026.190.0_x64__2p2nqsd0c76g0"
    ));
    assert!(is_match("OpenAI.ChatGPT-Desktop"));

    // Substrings in other positions or prefixes must NOT match
    assert!(!is_match("Unrelated.ChatGPT-Clone_1.0.0_x64__fake"));
    assert!(!is_match("SomeChatGPTApp_1.0_x64__fake"));
    assert!(!is_match("Fake-OpenAI.ChatGPT-Desktop_1.0_x64__fake"));
}

#[test]
fn test_regression_winget_exit_code_zero_without_package_registration() {
    let runner = MockWinget {
        available: true,
        install_success: true,
        user_cancelled: false,
        timed_out: false,
        uri_launched: false,
    };
    let detector = Arc::new(WindowsDetector::with_query(Box::new(MockQuery::default())));
    let installer = WindowsStoreInstaller::with_components(
        Box::new(runner),
        Duration::from_secs(300),
        Some(detector),
        Duration::from_millis(10),
        Duration::from_millis(50),
    );
    let spec = InstallerCatalog::new()
        .get(ProviderId::ChatGPT)
        .cloned()
        .unwrap();
    let outcome = installer.install(&spec);

    assert_eq!(outcome.status, InstallStatus::PendingUserAction);
    assert!(
        outcome.message.contains("not confirmed on host")
            || outcome.message.contains("pending in Microsoft Store")
    );
}

#[test]
fn test_regression_delayed_appx_package_registration() {
    let runner = MockWinget {
        available: true,
        install_success: true,
        user_cancelled: false,
        timed_out: false,
        uri_launched: false,
    };
    let detector = Arc::new(StatePollingDetector {
        call_count: std::sync::atomic::AtomicUsize::new(0),
        transition_at: 1,
        target_state: DetectionState::Installed,
    });
    let installer = WindowsStoreInstaller::with_components(
        Box::new(runner),
        Duration::from_secs(300),
        Some(detector),
        Duration::from_millis(10),
        Duration::from_millis(200),
    );
    let spec = InstallerCatalog::new()
        .get(ProviderId::ChatGPT)
        .cloned()
        .unwrap();
    let outcome = installer.install(&spec);

    assert_eq!(outcome.status, InstallStatus::Success);
    assert!(outcome.message.contains("verified on host"));
    assert!(outcome.installed_location.is_some());
}

#[test]
fn test_regression_inconclusive_package_verification() {
    let runner = MockWinget {
        available: true,
        install_success: true,
        user_cancelled: false,
        timed_out: false,
        uri_launched: false,
    };
    let detector = Arc::new(StatePollingDetector {
        call_count: std::sync::atomic::AtomicUsize::new(0),
        transition_at: 0,
        target_state: DetectionState::DetectionUncertain,
    });
    let installer = WindowsStoreInstaller::with_components(
        Box::new(runner),
        Duration::from_secs(300),
        Some(detector),
        Duration::from_millis(10),
        Duration::from_millis(50),
    );
    let spec = InstallerCatalog::new()
        .get(ProviderId::ChatGPT)
        .cloned()
        .unwrap();
    let outcome = installer.install(&spec);

    assert_eq!(outcome.status, InstallStatus::PendingUserAction);
    assert!(outcome.message.contains("uncertain"));
}

#[test]
fn test_regression_observer_messaging_before_and_after_verification() {
    let theme = TerminalTheme::plain();
    let mut observer = CyberpunkObserver::new(theme, 2);
    let item = PlannedItem {
        provider_id: ProviderId::ChatGPT,
        display_name: "ChatGPT".to_string(),
        action: PlannedAction::Install,
        detection: DetectionReport {
            provider_id: ProviderId::ChatGPT,
            state: DetectionState::NotInstalled,
            details: "Not installed".to_string(),
            executable_path: None,
            package_id: None,
        },
    };

    observer.on_item_start(&item, 0, 2);
    let outcome = ProviderInstallOutcome {
        provider_id: ProviderId::ChatGPT,
        display_name: "ChatGPT".to_string(),
        status: InstallStatus::Success,
        message: "Installed via winget".to_string(),
        installed_location: None,
    };
    observer.on_item_completed(&item, &outcome);

    assert_eq!(observer.completed_count(), 1);
    assert!(!observer.is_complete());

    observer.on_verification_start();
    observer.on_verification_completed();
    assert!(observer
        .captured_events
        .iter()
        .any(|e| e == "verification_completed"));
}

#[test]
fn test_regression_mixed_provider_outcomes_with_correct_progress() {
    let theme = TerminalTheme::plain();
    let mut observer = CyberpunkObserver::new(theme, 3);

    let items = [
        (
            ProviderId::ChatGPT,
            "ChatGPT",
            PlannedAction::Install,
            InstallStatus::Success,
        ),
        (
            ProviderId::Perplexity,
            "Perplexity",
            PlannedAction::SkipAlreadyInstalled,
            InstallStatus::AlreadyInstalled,
        ),
        (
            ProviderId::Grok,
            "Grok",
            PlannedAction::Install,
            InstallStatus::Failed,
        ),
    ];

    for (idx, (id, name, action, status)) in items.iter().enumerate() {
        let item = PlannedItem {
            provider_id: *id,
            display_name: name.to_string(),
            action: *action,
            detection: DetectionReport {
                provider_id: *id,
                state: DetectionState::NotInstalled,
                details: "test".to_string(),
                executable_path: None,
                package_id: None,
            },
        };
        observer.on_item_start(&item, idx, 3);
        let outcome = ProviderInstallOutcome {
            provider_id: *id,
            display_name: name.to_string(),
            status: *status,
            message: "status test".to_string(),
            installed_location: None,
        };
        observer.on_item_completed(&item, &outcome);
    }

    assert_eq!(observer.completed_count(), 3);
    assert!(observer.is_complete());
}

#[test]
fn test_regression_already_installed_provider_accounting() {
    let theme = TerminalTheme::plain();
    let mut observer = CyberpunkObserver::new(theme, 1);
    let item = PlannedItem {
        provider_id: ProviderId::Perplexity,
        display_name: "Perplexity".to_string(),
        action: PlannedAction::SkipAlreadyInstalled,
        detection: DetectionReport {
            provider_id: ProviderId::Perplexity,
            state: DetectionState::Installed,
            details: "Already present".to_string(),
            executable_path: Some("C:\\Mock\\comet.exe".to_string()),
            package_id: None,
        },
    };

    observer.on_item_start(&item, 0, 1);
    let outcome = ProviderInstallOutcome {
        provider_id: ProviderId::Perplexity,
        display_name: "Perplexity".to_string(),
        status: InstallStatus::AlreadyInstalled,
        message: "Already installed on host".to_string(),
        installed_location: Some("C:\\Mock\\comet.exe".to_string()),
    };
    observer.on_item_completed(&item, &outcome);

    assert_eq!(observer.completed_count(), 1);
    assert!(observer.is_complete());
}

#[test]
fn test_regression_failed_and_skipped_provider_accounting() {
    let theme = TerminalTheme::plain();
    let mut observer = CyberpunkObserver::new(theme, 2);

    let item1 = PlannedItem {
        provider_id: ProviderId::Grok,
        display_name: "Grok".to_string(),
        action: PlannedAction::Install,
        detection: DetectionReport {
            provider_id: ProviderId::Grok,
            state: DetectionState::NotInstalled,
            details: "Not installed".to_string(),
            executable_path: None,
            package_id: None,
        },
    };
    let outcome_failed = ProviderInstallOutcome {
        provider_id: ProviderId::Grok,
        display_name: "Grok".to_string(),
        status: InstallStatus::Failed,
        message: "Download signature mismatch".to_string(),
        installed_location: None,
    };
    observer.on_item_completed(&item1, &outcome_failed);
    assert_eq!(observer.completed_count(), 1);

    let item2 = PlannedItem {
        provider_id: ProviderId::Claude,
        display_name: "Claude".to_string(),
        action: PlannedAction::Install,
        detection: DetectionReport {
            provider_id: ProviderId::Claude,
            state: DetectionState::NotInstalled,
            details: "Not installed".to_string(),
            executable_path: None,
            package_id: None,
        },
    };
    let outcome_skipped = ProviderInstallOutcome {
        provider_id: ProviderId::Claude,
        display_name: "Claude".to_string(),
        status: InstallStatus::SkippedByUser,
        message: "User skipped".to_string(),
        installed_location: None,
    };
    observer.on_item_completed(&item2, &outcome_skipped);
    assert_eq!(observer.completed_count(), 2);
    assert!(observer.is_complete());
}

#[test]
fn test_regression_duplicate_completion_callback_protection() {
    let theme = TerminalTheme::plain();
    let mut observer = CyberpunkObserver::new(theme, 2);
    let item = PlannedItem {
        provider_id: ProviderId::ChatGPT,
        display_name: "ChatGPT".to_string(),
        action: PlannedAction::Install,
        detection: DetectionReport {
            provider_id: ProviderId::ChatGPT,
            state: DetectionState::NotInstalled,
            details: "test".to_string(),
            executable_path: None,
            package_id: None,
        },
    };
    let outcome = ProviderInstallOutcome {
        provider_id: ProviderId::ChatGPT,
        display_name: "ChatGPT".to_string(),
        status: InstallStatus::Success,
        message: "Installed".to_string(),
        installed_location: None,
    };

    observer.on_item_completed(&item, &outcome);
    assert_eq!(observer.completed_count(), 1);

    // Accidental duplicate callback for the same provider
    observer.on_item_completed(&item, &outcome);
    assert_eq!(observer.completed_count(), 1);
}

#[test]
fn test_regression_invalid_pe_rejection() {
    assert!(validate_amd64_pe_bytes(b"dummy").is_err());
    assert!(validate_amd64_pe_bytes(&[0u8; 30]).is_err());

    let mut bad_magic = create_mock_amd64_pe_bytes();
    bad_magic[0] = b'X';
    bad_magic[1] = b'Y';
    assert!(validate_amd64_pe_bytes(&bad_magic).is_err());
}

#[test]
fn test_regression_valid_amd64_pe_acceptance() {
    let valid_pe = create_mock_amd64_pe_bytes();
    assert!(validate_amd64_pe_bytes(&valid_pe).is_ok());

    let temp_dir = TestTempDir::new("valid_pe_test");
    let file_path = temp_dir.path.join("valid.exe");
    std::fs::write(&file_path, &valid_pe).unwrap();
    assert!(is_valid_amd64_pe_binary(&file_path));
}

#[test]
fn test_regression_non_amd64_pe_rejection() {
    let mut pe_i386 = create_mock_amd64_pe_bytes();
    // 0x014c (i386 32-bit)
    pe_i386[0x44] = 0x4c;
    pe_i386[0x45] = 0x01;
    let err = validate_amd64_pe_bytes(&pe_i386).unwrap_err();
    assert!(err.contains("Non-AMD64 architecture"));

    let mut pe_arm64 = create_mock_amd64_pe_bytes();
    // 0xaa64 (ARM64)
    pe_arm64[0x44] = 0x64;
    pe_arm64[0x45] = 0xaa;
    let err2 = validate_amd64_pe_bytes(&pe_arm64).unwrap_err();
    assert!(err2.contains("Non-AMD64 architecture"));
}

#[test]
fn test_regression_malformed_pe_offsets_and_truncated_headers() {
    // 1. e_lfanew < 64
    let mut bad_offset = create_mock_amd64_pe_bytes();
    bad_offset[0x3C] = 0x20;
    assert!(validate_amd64_pe_bytes(&bad_offset).is_err());

    // 2. e_lfanew points past file boundary
    let mut out_of_bounds = create_mock_amd64_pe_bytes();
    out_of_bounds[0x3C] = 0xF0;
    assert!(validate_amd64_pe_bytes(&out_of_bounds).is_err());

    // 3. Truncated header
    let truncated = &create_mock_amd64_pe_bytes()[..66];
    assert!(validate_amd64_pe_bytes(truncated).is_err());
}

#[test]
fn test_regression_temporary_test_artifact_cleanup() {
    let path_to_check;
    {
        let temp_dir = TestTempDir::new("cleanup_test");
        path_to_check = temp_dir.path.clone();
        std::fs::write(temp_dir.path.join("test.txt"), b"test").unwrap();
        assert!(path_to_check.exists());
    }
    assert!(!path_to_check.exists());
}

#[test]
fn test_regression_launcher_ignores_contaminated_dummy_executable() {
    let temp_dir = TestTempDir::new("dummy_corrupt_test");
    let dummy_exe = temp_dir.path.join("app.exe");
    std::fs::write(&dummy_exe, b"dummy").unwrap();

    let launcher = WindowsAppLauncher::with_checker_and_search_dirs(
        Box::new(MockAppChecker {
            running_paths: vec![],
            fail_spawn: false,
        }),
        vec![temp_dir.path.clone()],
    );

    assert_eq!(launcher.find_ai_hub_binary(), None);
}

// =========================================================================
// REGRESSION TESTS: WINDOWS INSTALLER EXECUTION, TUI PROGRESS, REDIRECT, LAUNCHER
// =========================================================================

struct MockProviderDetector {
    reports: std::collections::HashMap<ProviderId, DetectionReport>,
}

impl ProviderDetector for MockProviderDetector {
    fn detect(&self, spec: &InstallerProviderSpec) -> DetectionReport {
        self.reports
            .get(&spec.id)
            .cloned()
            .unwrap_or_else(|| DetectionReport {
                provider_id: spec.id,
                state: DetectionState::NotInstalled,
                details: "Mock detector default".to_string(),
                executable_path: None,
                package_id: None,
            })
    }
}

struct ExecutionCounterBackend {
    detector: Arc<dyn ProviderDetector>,
    pub installed_attempts: Arc<std::sync::Mutex<Vec<ProviderId>>>,
}

impl PlatformInstallerBackend for ExecutionCounterBackend {
    fn detector(&self) -> Arc<dyn ProviderDetector> {
        self.detector.clone()
    }

    fn install_provider(
        &self,
        spec: &InstallerProviderSpec,
        _consent: &ProviderConsent,
    ) -> ProviderInstallOutcome {
        self.installed_attempts.lock().unwrap().push(spec.id);
        ProviderInstallOutcome {
            provider_id: spec.id,
            display_name: spec.display_name.clone(),
            status: InstallStatus::Success,
            message: "Installed successfully in test".to_string(),
            installed_location: Some(format!("C:\\Mock\\{}.exe", spec.id.as_str())),
        }
    }

    fn verify_and_update_report(
        &self,
        report: &mut InstallationReport,
        _catalog: &InstallerCatalog,
    ) {
        for o in &mut report.outcomes {
            if o.status == InstallStatus::Success {
                o.message = format!("{}, verified", o.message);
            }
        }
    }

    fn launch_ai_hub(&self) -> Result<String, String> {
        Ok("Mock AI-Hub launch OK".to_string())
    }
}

// 1. REGRESSION TESTS: Execution Boundary (AlreadyInstalled never enters install)
#[test]
fn test_regression_already_installed_providers_never_invoke_install_backend() {
    let mut detector_map = std::collections::HashMap::new();
    // ChatGPT, Gemini, Perplexity already installed
    detector_map.insert(
        ProviderId::ChatGPT,
        DetectionReport {
            provider_id: ProviderId::ChatGPT,
            state: DetectionState::Installed,
            details: "C:\\Program Files\\ChatGPT\\ChatGPT.exe".to_string(),
            executable_path: Some("C:\\Program Files\\ChatGPT\\ChatGPT.exe".to_string()),
            package_id: None,
        },
    );
    detector_map.insert(
        ProviderId::Gemini,
        DetectionReport {
            provider_id: ProviderId::Gemini,
            state: DetectionState::Installed,
            details: "C:\\Program Files\\Gemini\\gemini.exe".to_string(),
            executable_path: Some("C:\\Program Files\\Gemini\\gemini.exe".to_string()),
            package_id: None,
        },
    );
    detector_map.insert(
        ProviderId::Perplexity,
        DetectionReport {
            provider_id: ProviderId::Perplexity,
            state: DetectionState::Installed,
            details: "C:\\Program Files\\Perplexity\\Perplexity.exe".to_string(),
            executable_path: Some("C:\\Program Files\\Perplexity\\Perplexity.exe".to_string()),
            package_id: None,
        },
    );
    // Grok NOT installed
    detector_map.insert(
        ProviderId::Grok,
        DetectionReport {
            provider_id: ProviderId::Grok,
            state: DetectionState::NotInstalled,
            details: "Grok is not installed on host".to_string(),
            executable_path: None,
            package_id: None,
        },
    );

    let installed_tracker = Arc::new(std::sync::Mutex::new(Vec::new()));
    let backend = Box::new(ExecutionCounterBackend {
        detector: Arc::new(MockProviderDetector {
            reports: detector_map.clone(),
        }),
        installed_attempts: installed_tracker.clone(),
    });

    let orchestrator = InstallerOrchestrator::new(backend);
    let selected = vec![
        ProviderId::ChatGPT,
        ProviderId::Gemini,
        ProviderId::Grok,
        ProviderId::Perplexity,
    ];

    let detections: Vec<DetectionReport> = selected
        .iter()
        .map(|id| detector_map.get(id).unwrap().clone())
        .collect();

    let plan = orchestrator.build_plan(&selected, &detections);
    assert_eq!(plan.items.len(), 4);
    assert_eq!(plan.to_install().len(), 1);
    assert_eq!(plan.to_install()[0].provider_id, ProviderId::Grok);

    let mut observer = CyberpunkObserver::new(TerminalTheme::plain(), 4);
    let report = orchestrator.execute_plan_with_observer(&plan, &mut observer);

    // Verify: ONLY Grok was sent to install_provider!
    let installed_ids = installed_tracker.lock().unwrap().clone();
    assert_eq!(installed_ids, vec![ProviderId::Grok]);

    // Verify report contains all 4 outcomes with accurate statuses
    assert_eq!(report.outcomes.len(), 4);
    let chatgpt_outcome = report
        .outcomes
        .iter()
        .find(|o| o.provider_id == ProviderId::ChatGPT)
        .unwrap();
    assert_eq!(chatgpt_outcome.status, InstallStatus::AlreadyInstalled);

    let gemini_outcome = report
        .outcomes
        .iter()
        .find(|o| o.provider_id == ProviderId::Gemini)
        .unwrap();
    assert_eq!(gemini_outcome.status, InstallStatus::AlreadyInstalled);

    let perplexity_outcome = report
        .outcomes
        .iter()
        .find(|o| o.provider_id == ProviderId::Perplexity)
        .unwrap();
    assert_eq!(perplexity_outcome.status, InstallStatus::AlreadyInstalled);

    let grok_outcome = report
        .outcomes
        .iter()
        .find(|o| o.provider_id == ProviderId::Grok)
        .unwrap();
    assert_eq!(grok_outcome.status, InstallStatus::Success);

    // Verify observer captured pre-resolved events for the 3 and completed for Grok
    assert_eq!(observer.completed_count(), 4);
    assert!(observer.is_complete());
}

#[test]
fn test_regression_all_already_installed_executes_zero_installers() {
    let mut detector_map = std::collections::HashMap::new();
    detector_map.insert(
        ProviderId::ChatGPT,
        DetectionReport {
            provider_id: ProviderId::ChatGPT,
            state: DetectionState::Installed,
            details: "ChatGPT installed".to_string(),
            executable_path: Some("C:\\ChatGPT.exe".to_string()),
            package_id: None,
        },
    );

    let installed_tracker = Arc::new(std::sync::Mutex::new(Vec::new()));
    let backend = Box::new(ExecutionCounterBackend {
        detector: Arc::new(MockProviderDetector {
            reports: detector_map.clone(),
        }),
        installed_attempts: installed_tracker.clone(),
    });

    let orchestrator = InstallerOrchestrator::new(backend);
    let selected = vec![ProviderId::ChatGPT];
    let detections = vec![detector_map.get(&ProviderId::ChatGPT).unwrap().clone()];
    let plan = orchestrator.build_plan(&selected, &detections);

    let report = orchestrator.execute_plan(&plan);
    assert_eq!(installed_tracker.lock().unwrap().len(), 0);
    assert_eq!(report.outcomes.len(), 1);
    assert_eq!(report.outcomes[0].status, InstallStatus::AlreadyInstalled);
}

// 2. REGRESSION TESTS: In-Place TUI Progress and Non-TTY Fallback
#[test]
fn test_regression_progress_non_tty_plain_mode_contains_no_ansi_escapes() {
    let theme = TerminalTheme::plain();
    let bar = CyberProgressBar::with_width(theme.clone(), 20);
    let rendered = bar.format(2, 4, "Testing Plain");
    assert!(
        !rendered.contains("\x1b["),
        "Plain format must not contain ANSI escape codes"
    );
    assert!(rendered.contains("50%"));
    assert!(rendered.contains("2 / 4 providers"));
}

#[test]
fn test_regression_progress_history_is_monotonic_and_reaches_100() {
    let theme = TerminalTheme::plain();
    let mut observer = CyberpunkObserver::new(theme, 4);

    let item1 = PlannedItem {
        provider_id: ProviderId::ChatGPT,
        display_name: "ChatGPT".to_string(),
        action: PlannedAction::SkipAlreadyInstalled,
        detection: DetectionReport {
            provider_id: ProviderId::ChatGPT,
            state: DetectionState::Installed,
            details: "Installed".to_string(),
            executable_path: None,
            package_id: None,
        },
    };
    let outcome1 = ProviderInstallOutcome {
        provider_id: ProviderId::ChatGPT,
        display_name: "ChatGPT".to_string(),
        status: InstallStatus::AlreadyInstalled,
        message: "already installed".to_string(),
        installed_location: None,
    };
    observer.on_item_pre_resolved(&item1, &outcome1);

    let item2 = PlannedItem {
        provider_id: ProviderId::Gemini,
        display_name: "Gemini".to_string(),
        action: PlannedAction::SkipAlreadyInstalled,
        detection: DetectionReport {
            provider_id: ProviderId::Gemini,
            state: DetectionState::Installed,
            details: "Installed".to_string(),
            executable_path: None,
            package_id: None,
        },
    };
    let outcome2 = ProviderInstallOutcome {
        provider_id: ProviderId::Gemini,
        display_name: "Gemini".to_string(),
        status: InstallStatus::AlreadyInstalled,
        message: "already installed".to_string(),
        installed_location: None,
    };
    observer.on_item_pre_resolved(&item2, &outcome2);

    let item3 = PlannedItem {
        provider_id: ProviderId::Grok,
        display_name: "Grok".to_string(),
        action: PlannedAction::Install,
        detection: DetectionReport {
            provider_id: ProviderId::Grok,
            state: DetectionState::NotInstalled,
            details: "Not installed".to_string(),
            executable_path: None,
            package_id: None,
        },
    };
    let outcome3 = ProviderInstallOutcome {
        provider_id: ProviderId::Grok,
        display_name: "Grok".to_string(),
        status: InstallStatus::Success,
        message: "Installed OK".to_string(),
        installed_location: None,
    };
    observer.on_item_start(&item3, 0, 2);
    observer.on_item_completed(&item3, &outcome3);

    let item4 = PlannedItem {
        provider_id: ProviderId::Perplexity,
        display_name: "Perplexity".to_string(),
        action: PlannedAction::Install,
        detection: DetectionReport {
            provider_id: ProviderId::Perplexity,
            state: DetectionState::NotInstalled,
            details: "Not installed".to_string(),
            executable_path: None,
            package_id: None,
        },
    };
    let outcome4 = ProviderInstallOutcome {
        provider_id: ProviderId::Perplexity,
        display_name: "Perplexity".to_string(),
        status: InstallStatus::Success,
        message: "Installed OK".to_string(),
        installed_location: None,
    };
    observer.on_item_start(&item4, 1, 2);
    observer.on_item_completed(&item4, &outcome4);

    observer.on_verification_start();
    observer.on_verification_completed();

    assert_eq!(observer.completed_count(), 4);
    assert!(observer.is_complete());

    // Check monotonicity of progress_history: each step >= previous step
    assert!(!observer.progress_history.is_empty());
    for w in observer.progress_history.windows(2) {
        assert!(
            w[0] <= w[1],
            "Progress percentages must be monotonic: {} <= {}",
            w[0],
            w[1]
        );
    }
    assert_eq!(*observer.progress_history.last().unwrap(), 100);
}

// 3. REGRESSION TESTS: GitHub Release Asset Host and Redirect Validation
#[test]
fn test_regression_github_release_assets_redirect_hosts_validation() {
    let allowed_hosts = vec![
        "github.com".to_string(),
        "objects.githubusercontent.com".to_string(),
        "github-releases.githubusercontent.com".to_string(),
        "release-assets.githubusercontent.com".to_string(),
    ];

    // Approved: release-assets.githubusercontent.com
    let u1 = "https://release-assets.githubusercontent.com/12345/Grok.exe";
    assert!(SecurityValidator::validate_url_against_hosts(u1, &allowed_hosts).is_ok());

    // Approved: github.com
    let u2 = "https://github.com/AnRkey/Grok-Desktop/releases/download/v1.3.0/Grok.exe";
    assert!(SecurityValidator::validate_url_against_hosts(u2, &allowed_hosts).is_ok());

    // Approved: objects.githubusercontent.com
    let u3 =
        "https://objects.githubusercontent.com/github-production-release-asset-2e65be/Grok.exe";
    assert!(SecurityValidator::validate_url_against_hosts(u3, &allowed_hosts).is_ok());

    // Approved: helper function
    assert!(is_approved_github_release_host(
        "release-assets.githubusercontent.com"
    ));
    assert!(is_approved_github_release_host("github.com"));
    assert!(is_approved_github_release_host(
        "objects.githubusercontent.com"
    ));
    assert!(is_approved_github_release_host(
        "github-releases.githubusercontent.com"
    ));

    // Rejected: unapproved domains
    assert!(!is_approved_github_release_host(
        "raw.githubusercontent.com"
    ));
    assert!(!is_approved_github_release_host("evil-github.com"));
    assert!(!is_approved_github_release_host("attacker.com"));

    // Rejected: non-standard port
    let u_bad_port = "https://release-assets.githubusercontent.com:8443/Grok.exe";
    assert!(SecurityValidator::validate_url_against_hosts(u_bad_port, &allowed_hosts).is_err());

    // Rejected: insecure HTTP
    let u_http = "http://release-assets.githubusercontent.com/Grok.exe";
    assert!(SecurityValidator::validate_url_against_hosts(u_http, &allowed_hosts).is_err());

    // Rejected: userinfo
    let u_userinfo = "https://user:pass@release-assets.githubusercontent.com/Grok.exe";
    assert!(SecurityValidator::validate_url_against_hosts(u_userinfo, &allowed_hosts).is_err());

    // Enforce hop limits
    assert!(SecurityValidator::validate_redirect_hops(0, 10).is_ok());
    assert!(SecurityValidator::validate_redirect_hops(9, 10).is_ok());
    assert!(SecurityValidator::validate_redirect_hops(10, 10).is_err());
    assert!(SecurityValidator::validate_redirect_hops(11, 10).is_err());
}

// 4. REGRESSION TESTS: Launcher Binary Discovery and PE Validation
#[test]
fn test_regression_launcher_distinguishes_missing_from_invalid_executable() {
    let temp_empty = TestTempDir::new("launcher_empty_test");
    let launcher_empty = WindowsAppLauncher::with_checker_and_search_dirs(
        Box::new(MockAppChecker {
            running_paths: vec![],
            fail_spawn: false,
        }),
        vec![temp_empty.path.clone()],
    );

    let outcome_empty = launcher_empty.discover_ai_hub_binary();
    match outcome_empty {
        BinaryDiscoveryOutcome::NotFound { checked_locations } => {
            assert!(!checked_locations.is_empty());
        }
        other => panic!("Expected NotFound, got {:?}", other),
    }

    let launch_err = launcher_empty.launch().unwrap_err();
    assert!(launch_err.contains("AI-Hub application executable was not found"));
    assert!(launch_err.contains("cargo build --release --bin app"));

    // Now test invalid PE (corrupted file)
    let temp_invalid = TestTempDir::new("launcher_invalid_pe_test");
    let corrupt_exe = temp_invalid.path.join("app.exe");
    std::fs::write(&corrupt_exe, b"not a pe binary header").unwrap();

    let launcher_invalid = WindowsAppLauncher::with_checker_and_search_dirs(
        Box::new(MockAppChecker {
            running_paths: vec![],
            fail_spawn: false,
        }),
        vec![temp_invalid.path.clone()],
    );

    let outcome_invalid = launcher_invalid.discover_ai_hub_binary();
    match outcome_invalid {
        BinaryDiscoveryOutcome::InvalidExecutable { path, reason } => {
            assert_eq!(path, corrupt_exe);
            assert!(reason.contains("Missing DOS MZ") || reason.contains("size too small"));
        }
        other => panic!("Expected InvalidExecutable, got {:?}", other),
    }

    let launch_invalid_err = launcher_invalid.launch().unwrap_err();
    assert!(launch_invalid_err.contains("failed AMD64 PE validation"));
}

#[test]
fn test_regression_launcher_launches_valid_amd64_pe_binary() {
    let temp_valid = TestTempDir::new("launcher_valid_test");
    let valid_exe = temp_valid.path.join("app.exe");
    std::fs::write(&valid_exe, &create_mock_amd64_pe_bytes()).unwrap();
    assert!(validate_amd64_pe_file(&valid_exe).is_ok());

    let launcher = WindowsAppLauncher::with_checker_and_search_dirs(
        Box::new(MockAppChecker {
            running_paths: vec![],
            fail_spawn: false,
        }),
        vec![temp_valid.path.clone()],
    );

    let outcome = launcher.discover_ai_hub_binary();
    assert_eq!(outcome, BinaryDiscoveryOutcome::Found(valid_exe.clone()));

    let res = launcher.launch();
    assert!(res.is_ok());
    assert!(res.unwrap().contains("Launched AI-Hub process PID 9999"));
}

// ============================================================================
// PHASE 1 REGRESSION TESTS: CLAUDE DETECTION & KIMI INTEGRATION
// ============================================================================

#[test]
fn test_regression_claude_detection_store_appx_variant() {
    let catalog = InstallerCatalog::new();
    let spec = catalog.get(ProviderId::Claude).expect("Claude spec");

    let query = MockQuery {
        appmodel_packages: vec![(
            ProviderId::Claude,
            "AnthropicPBC.Claude_5.11492.5.0_x64__fnn82j28hfe8t".to_string(),
        )],
        well_known_paths: vec![(
            ProviderId::Claude,
            "C:\\Users\\Mock\\AppData\\Local\\Microsoft\\WindowsApps\\claude-desktop-msstore.exe"
                .to_string(),
        )],
        ..Default::default()
    };
    let detector = WindowsDetector::with_query(Box::new(query));
    let rep = detector.detect(spec);

    assert_eq!(rep.state, DetectionState::Installed);
    assert_eq!(
        rep.package_id.as_deref(),
        Some("AnthropicPBC.Claude_5.11492.5.0_x64__fnn82j28hfe8t")
    );
    assert_eq!(
        rep.executable_path.as_deref(),
        Some("C:\\Users\\Mock\\AppData\\Local\\Microsoft\\WindowsApps\\claude-desktop-msstore.exe")
    );
    assert!(rep.details.contains("AnthropicPBC.Claude"));
}

#[test]
fn test_regression_claude_detection_standalone_win32_variant() {
    let catalog = InstallerCatalog::new();
    let spec = catalog.get(ProviderId::Claude).expect("Claude spec");

    let query = MockQuery {
        installed_ids: vec![ProviderId::Claude],
        well_known_paths: vec![(
            ProviderId::Claude,
            "C:\\Program Files\\Claude\\Claude.exe".to_string(),
        )],
        ..Default::default()
    };
    let detector = WindowsDetector::with_query(Box::new(query));
    let rep = detector.detect(spec);

    assert_eq!(rep.state, DetectionState::Installed);
    assert!(rep.executable_path.is_some());
}

#[test]
fn test_regression_claude_detection_missing() {
    let catalog = InstallerCatalog::new();
    let spec = catalog.get(ProviderId::Claude).expect("Claude spec");

    let query = MockQuery::default();
    let detector = WindowsDetector::with_query(Box::new(query));
    let rep = detector.detect(spec);

    assert_eq!(rep.state, DetectionState::NotInstalled);
    assert!(rep.executable_path.is_none());
    assert!(rep.package_id.is_none());
}

#[test]
fn test_regression_claude_store_product_id_preserved() {
    let catalog = InstallerCatalog::new();
    let spec = catalog.get(ProviderId::Claude).expect("Claude spec");

    match &spec.windows_source {
        Some(InstallSource::MicrosoftStore {
            product_id,
            store_url,
        }) => {
            assert_eq!(product_id, "9P6K58THS811");
            assert!(store_url.contains("9P6K58THS811"));
        }
        other => panic!("Expected MicrosoftStore for Claude, got {:?}", other),
    }

    assert!(spec
        .candidate_executables
        .contains(&"claude-desktop-msstore.exe".to_string()));
    assert!(spec
        .candidate_store_package_names
        .contains(&"AnthropicPBC.Claude".to_string()));
}

#[test]
fn test_regression_kimi_catalog_metadata_and_store_id() {
    let catalog = InstallerCatalog::new();
    let spec = catalog.get(ProviderId::Kimi).expect("Kimi spec must exist");

    assert_eq!(spec.display_name, "Kimi");
    assert_eq!(spec.vendor, "Moonshot AI");

    match &spec.windows_source {
        Some(InstallSource::MicrosoftStore {
            product_id,
            store_url,
        }) => {
            assert_eq!(product_id, "XPDDSNJVV005GV");
            assert!(store_url.contains("XPDDSNJVV005GV"));
        }
        other => panic!("Expected MicrosoftStore for Kimi, got {:?}", other),
    }

    match &spec.linux_source {
        Some(InstallSource::DirectDownload {
            url,
            allowed_hosts,
            expected_filename,
            is_third_party,
            ..
        }) => {
            assert_eq!(
                url,
                "https://github.com/bigjoe420/kimi-desktop-linux/releases/download/v0.1.4/Kimi_0.1.4_amd64.AppImage"
            );
            assert!(allowed_hosts.contains(&"github.com".to_string()));
            assert_eq!(expected_filename, "Kimi_0.1.4_amd64.AppImage");
            assert!(*is_third_party);
        }
        other => panic!(
            "Expected DirectDownload AppImage for Kimi linux_source, got {:?}",
            other
        ),
    }

    assert!(spec.candidate_executables.contains(&"kimi.exe".to_string()));
    assert!(spec.candidate_executables.contains(&"Kimi.exe".to_string()));
    assert!(spec
        .candidate_executables
        .contains(&"kimi-desktop.exe".to_string()));

    assert!(spec.candidate_registry_keys.contains(&"Kimi".to_string()));
    assert!(spec
        .candidate_registry_keys
        .contains(&"Moonshot AI".to_string()));

    assert!(spec
        .candidate_store_package_names
        .contains(&"XPDDSNJVV005GV".to_string()));
    assert!(spec
        .candidate_store_package_names
        .contains(&"MoonshotAI.Kimi".to_string()));
}

#[test]
fn test_regression_kimi_detection_store_appx_variant() {
    let catalog = InstallerCatalog::new();
    let spec = catalog.get(ProviderId::Kimi).expect("Kimi spec");

    let query = MockQuery {
        appmodel_packages: vec![(
            ProviderId::Kimi,
            "XPDDSNJVV005GV_3.2.20.0_x64__moonshot".to_string(),
        )],
        well_known_paths: vec![(
            ProviderId::Kimi,
            "C:\\Users\\Mock\\AppData\\Local\\Programs\\Kimi\\kimi.exe".to_string(),
        )],
        ..Default::default()
    };
    let detector = WindowsDetector::with_query(Box::new(query));
    let rep = detector.detect(spec);

    assert_eq!(rep.state, DetectionState::Installed);
    assert_eq!(
        rep.package_id.as_deref(),
        Some("XPDDSNJVV005GV_3.2.20.0_x64__moonshot")
    );
    assert_eq!(
        rep.executable_path.as_deref(),
        Some("C:\\Users\\Mock\\AppData\\Local\\Programs\\Kimi\\kimi.exe")
    );
}

#[test]
fn test_regression_kimi_detection_missing() {
    let catalog = InstallerCatalog::new();
    let spec = catalog.get(ProviderId::Kimi).expect("Kimi spec");

    let query = MockQuery::default();
    let detector = WindowsDetector::with_query(Box::new(query));
    let rep = detector.detect(spec);

    assert_eq!(rep.state, DetectionState::NotInstalled);
    assert!(rep.executable_path.is_none());
}

#[test]
fn test_regression_kimi_planning_skips_installed_and_installs_missing() {
    let catalog = InstallerCatalog::new();

    // 1. Installed Kimi is skipped
    let detections_installed = vec![DetectionReport {
        provider_id: ProviderId::Kimi,
        state: DetectionState::Installed,
        details: "Discovered package".to_string(),
        executable_path: Some("C:\\Mock\\kimi.exe".to_string()),
        package_id: Some("XPDDSNJVV005GV".to_string()),
    }];
    let plan_installed =
        InstallationPlan::build(&[ProviderId::Kimi], &catalog, &detections_installed);
    assert_eq!(plan_installed.items.len(), 1);
    assert_eq!(
        plan_installed.items[0].action,
        PlannedAction::SkipAlreadyInstalled
    );
    assert!(plan_installed.to_install().is_empty());
    assert_eq!(plan_installed.to_skip().len(), 1);

    // 2. Missing Kimi enters installation plan
    let detections_missing = vec![DetectionReport {
        provider_id: ProviderId::Kimi,
        state: DetectionState::NotInstalled,
        details: "Not installed".to_string(),
        executable_path: None,
        package_id: None,
    }];
    let plan_missing = InstallationPlan::build(&[ProviderId::Kimi], &catalog, &detections_missing);
    assert_eq!(plan_missing.items.len(), 1);
    assert_eq!(plan_missing.items[0].action, PlannedAction::Install);
    assert_eq!(plan_missing.to_install().len(), 1);
    assert!(plan_missing.to_skip().is_empty());
}

#[test]
fn test_regression_all_six_providers_parity_and_grok_consent() {
    let catalog = InstallerCatalog::new();
    assert_eq!(catalog.len(), 6);

    let all_ids = [
        ProviderId::ChatGPT,
        ProviderId::Claude,
        ProviderId::Gemini,
        ProviderId::Grok,
        ProviderId::Perplexity,
        ProviderId::Kimi,
    ];

    for &id in &all_ids {
        assert!(catalog.get(id).is_some(), "Catalog must contain {:?}", id);
    }

    // Verify all installed -> 0 to install, 6 to skip
    let all_installed_detections: Vec<DetectionReport> = all_ids
        .iter()
        .map(|&id| DetectionReport {
            provider_id: id,
            state: DetectionState::Installed,
            details: format!("{:?} installed", id),
            executable_path: Some(format!("C:\\Mock\\{:?}.exe", id)),
            package_id: None,
        })
        .collect();

    let plan = InstallationPlan::build(&all_ids, &catalog, &all_installed_detections);
    assert_eq!(plan.items.len(), 6);
    assert_eq!(plan.to_install().len(), 0);
    assert_eq!(plan.to_skip().len(), 6);

    // Verify Grok consent requirement remains intact
    let grok_spec = catalog.get(ProviderId::Grok).unwrap();
    match &grok_spec.windows_source {
        Some(InstallSource::DirectDownload { is_third_party, .. }) => {
            assert!(
                *is_third_party,
                "Grok must remain marked as third-party requiring consent"
            );
        }
        other => panic!("Expected DirectDownload for Grok, got {:?}", other),
    }

    // Verify Claude and Kimi are official Microsoft Store sources
    for &id in &[ProviderId::Claude, ProviderId::Kimi] {
        let spec = catalog.get(id).unwrap();
        assert!(
            matches!(
                &spec.windows_source,
                Some(InstallSource::MicrosoftStore { .. })
            ),
            "{:?} must be a MicrosoftStore source",
            id
        );
    }
}

#[test]
fn test_bug_a_store_installer_skips_when_already_installed() {
    let spec = InstallerCatalog::new()
        .get(ProviderId::Claude)
        .cloned()
        .unwrap();

    let runner = MockWinget {
        available: true,
        install_success: false, // If winget were called, it would fail
        user_cancelled: false,
        timed_out: false,
        uri_launched: false,
    };

    let detector = Arc::new(StatePollingDetector {
        call_count: std::sync::atomic::AtomicUsize::new(0),
        transition_at: 0,
        target_state: DetectionState::Installed,
    });

    let installer = WindowsStoreInstaller::with_components(
        Box::new(runner),
        Duration::from_secs(300),
        Some(detector),
        Duration::from_millis(10),
        Duration::from_millis(50),
    );

    let outcome = installer.install(&spec);
    assert_eq!(outcome.status, InstallStatus::AlreadyInstalled);
    assert!(outcome.message.contains("Already installed"));
}

#[test]
fn test_bug_a_store_installer_delayed_registration_succeeds() {
    let spec = InstallerCatalog::new()
        .get(ProviderId::Claude)
        .cloned()
        .unwrap();

    let runner = MockWinget {
        available: true,
        install_success: true,
        user_cancelled: false,
        timed_out: false,
        uri_launched: false,
    };

    // Transition to Installed on 2nd poll
    let detector = Arc::new(StatePollingDetector {
        call_count: std::sync::atomic::AtomicUsize::new(0),
        transition_at: 2,
        target_state: DetectionState::Installed,
    });

    let installer = WindowsStoreInstaller::with_components(
        Box::new(runner),
        Duration::from_secs(300),
        Some(detector),
        Duration::from_millis(10),
        Duration::from_millis(200),
    );

    let outcome = installer.install(&spec);
    assert_eq!(outcome.status, InstallStatus::Success);
    assert!(outcome.message.contains("verified on host"));
    assert!(outcome.installed_location.is_some());
}

#[test]
fn test_bug_a_store_installer_timeout_returns_pending_user_action() {
    let spec = InstallerCatalog::new()
        .get(ProviderId::Claude)
        .cloned()
        .unwrap();

    let runner = MockWinget {
        available: true,
        install_success: true,
        user_cancelled: false,
        timed_out: false,
        uri_launched: false,
    };

    // Never registers before timeout
    let detector = Arc::new(StatePollingDetector {
        call_count: std::sync::atomic::AtomicUsize::new(0),
        transition_at: 999,
        target_state: DetectionState::Installed,
    });

    let installer = WindowsStoreInstaller::with_components(
        Box::new(runner),
        Duration::from_secs(300),
        Some(detector),
        Duration::from_millis(10),
        Duration::from_millis(40),
    );

    let outcome = installer.install(&spec);
    // Must NOT report Success solely based on winget process exit
    assert_eq!(outcome.status, InstallStatus::PendingUserAction);
    assert!(outcome.message.contains("not confirmed on host"));
}

#[test]
fn test_bug_a_planner_deduplicates_duplicate_provider_selections() {
    let catalog = InstallerCatalog::new();
    let selected = vec![
        ProviderId::Claude,
        ProviderId::Claude,
        ProviderId::ChatGPT,
        ProviderId::Claude,
    ];
    let detections = vec![
        DetectionReport {
            provider_id: ProviderId::Claude,
            state: DetectionState::NotInstalled,
            details: "Missing".to_string(),
            executable_path: None,
            package_id: None,
        },
        DetectionReport {
            provider_id: ProviderId::ChatGPT,
            state: DetectionState::NotInstalled,
            details: "Missing".to_string(),
            executable_path: None,
            package_id: None,
        },
    ];

    let plan = InstallationPlan::build(&selected, &catalog, &detections);
    assert_eq!(
        plan.items.len(),
        2,
        "Duplicate provider selections must be deduplicated"
    );
    assert_eq!(plan.items[0].provider_id, ProviderId::Claude);
    assert_eq!(plan.items[1].provider_id, ProviderId::ChatGPT);
}

#[test]
fn test_bug_a_progress_history_strictly_monotonic() {
    let theme = TerminalTheme::plain();
    let mut observer = CyberpunkObserver::new(theme, 4);

    let item1 = PlannedItem {
        provider_id: ProviderId::ChatGPT,
        display_name: "ChatGPT".to_string(),
        action: PlannedAction::Install,
        detection: DetectionReport {
            provider_id: ProviderId::ChatGPT,
            state: DetectionState::NotInstalled,
            details: "None".to_string(),
            executable_path: None,
            package_id: None,
        },
    };
    let outcome1 = ProviderInstallOutcome {
        provider_id: ProviderId::ChatGPT,
        display_name: "ChatGPT".to_string(),
        status: InstallStatus::Success,
        message: "Installed".to_string(),
        installed_location: None,
    };

    observer.on_item_completed(&item1, &outcome1);
    // Duplicate event should be ignored and not double-increment
    observer.on_item_completed(&item1, &outcome1);

    assert_eq!(observer.completed_count(), 1);
    for window in observer.progress_history.windows(2) {
        assert!(
            window[1] >= window[0],
            "Progress percentage must be monotonically non-decreasing"
        );
    }
}

#[test]
fn test_bug_a_store_installer_default_timeout_120s() {
    let installer = WindowsStoreInstaller::new();
    let debug_str = format!("{:?}", installer);
    assert!(
        debug_str.contains("120s"),
        "Default max poll duration must be 120s, got: {debug_str}"
    );
}

// ============================================================================
// SECURITY REMEDIATION REGRESSION TEST SUITE (PHASES 1-4)
// ============================================================================

// --- CRITICAL 1: Gemini installation URL validation ---
#[test]
fn test_remediation_gemini_url_lookalike_and_subdomain_rejected() {
    let allowed = ["gemini.google", "dl.google.com", "google.com"];

    // Legitimate official Gemini URL
    assert!(SecurityValidator::validate_url_against_hosts(
        "https://gemini.google/download/windows/",
        &allowed
    )
    .is_ok());

    // Lookalike domain
    let res_lookalike = SecurityValidator::validate_url_against_hosts(
        "https://evilgemini.google/download",
        &allowed,
    );
    assert!(matches!(
        res_lookalike,
        Err(SecurityValidationError::UnexpectedHost { .. })
    ));

    // Subdomain of an attacker domain mimicking Gemini
    let res_attacker = SecurityValidator::validate_url_against_hosts(
        "https://gemini.google.attacker.com/payload.exe",
        &allowed,
    );
    assert!(matches!(
        res_attacker,
        Err(SecurityValidationError::UnexpectedHost { .. })
    ));

    // Domain containing expected domain as text
    let res_misleading = SecurityValidator::validate_url_against_hosts(
        "https://not-gemini.google.com.evil.org/download",
        &allowed,
    );
    assert!(matches!(
        res_misleading,
        Err(SecurityValidationError::UnexpectedHost { .. })
    ));

    // Unexpected ports
    for bad_port_url in [
        "https://gemini.google:8443/download",
        "https://gemini.google:8080/download",
        "https://gemini.google:4433/download",
    ] {
        let res_port = SecurityValidator::validate_url_against_hosts(bad_port_url, &allowed);
        assert!(
            matches!(res_port, Err(SecurityValidationError::InvalidUrl(_))),
            "Expected bad port {bad_port_url} to be rejected"
        );
    }

    // Malformed URLs
    for malformed in [
        "not_a_valid_url",
        "https://:443/test",
        "ftp://gemini.google/download",
    ] {
        assert!(SecurityValidator::validate_url_against_hosts(malformed, &allowed).is_err());
    }
}

// --- CRITICAL 2: Global `--confirm-unverified` consent bypass ---
#[test]
fn test_remediation_provider_consent_isolation() {
    let mut consent = ProviderConsent::new();
    consent.grant(ProviderId::Grok);

    // Grok has consent, but other providers do NOT
    assert!(consent.has_consent(ProviderId::Grok));
    assert!(!consent.has_consent(ProviderId::Gemini));
    assert!(!consent.has_consent(ProviderId::ChatGPT));
    assert!(!consent.has_consent(ProviderId::Claude));
    assert!(!consent.has_consent(ProviderId::Perplexity));
    assert!(!consent.has_consent(ProviderId::Kimi));

    // Publisher matching strictly validates without substring bypass
    assert!(matches_publisher_name("Google LLC", "Google LLC"));
    assert!(matches_publisher_name(
        "CN=Google LLC, O=Google LLC, C=US",
        "Google LLC"
    ));
    assert!(!matches_publisher_name(
        "Evil Google LLC Attacker",
        "Google LLC"
    ));
    assert!(!matches_publisher_name(
        "CN=Evil Google LLC Attacker, O=Evil",
        "Google LLC"
    ));
    assert!(!matches_publisher_name("Another Corporation", "Google LLC"));
}

// --- HIGH 1: Perplexity false-positive detection ---
#[test]
fn test_remediation_perplexity_unrelated_comet_ml_excluded() {
    let catalog = InstallerCatalog::new();
    let query = MockQuery {
        comet_ml: true,
        ..Default::default()
    };
    let detector = WindowsDetector::with_query(Box::new(query));
    let report = detector.detect(catalog.get(ProviderId::Perplexity).unwrap());

    // Comet ML must NOT trigger Perplexity detection!
    assert_eq!(report.state, DetectionState::NotInstalled);
    assert!(!report.details.contains("Comet ML"));

    // Verify verify_perplexity_identity returns None for Comet ML
    assert_eq!(
        verify_perplexity_identity("C:\\CometML\\comet.exe", Some("Comet ML")),
        None
    );
    assert_eq!(
        verify_perplexity_identity("C:\\cometml\\run.exe", None),
        None
    );
}

// --- HIGH 2: AI-Hub duplicate-launch detection ---
#[test]
fn test_remediation_ai_hub_path_normalization_and_collision() {
    // Normalization handles forward slashes, casing, and \\?\ prefix
    let p1 = Path::new("C:/AI-Hub/app.exe");
    let p2 = Path::new("c:\\ai-hub\\app.exe");
    let p3 = Path::new("\\\\?\\C:\\AI-Hub\\app.exe");
    let different_dir = Path::new("C:\\OtherApp\\app.exe");

    assert!(paths_refer_to_same_binary(p1, p2));
    assert!(paths_refer_to_same_binary(p2, p3));
    assert!(paths_refer_to_same_binary(p1, p3));
    assert!(!paths_refer_to_same_binary(p1, different_dir));

    assert_eq!(
        normalize_win_path_str("C:/Folder/App.exe"),
        "c:\\folder\\app.exe"
    );
    assert_eq!(
        normalize_win_path_str("\\\\?\\C:\\Folder\\App.exe"),
        "c:\\folder\\app.exe"
    );
    assert_eq!(
        normalize_win_path_str("\\\\?\\UNC\\server\\share\\app.exe"),
        "\\\\server\\share\\app.exe"
    );
}

// --- HIGH 3: Unsafe download redirect handling & SSRF ---
#[test]
fn test_remediation_ssrf_and_private_network_destinations_blocked() {
    let allowed = ["localhost", "127.0.0.1", "gemini.google"];

    // Loopback IPv4
    let res_loopback =
        SecurityValidator::validate_url_against_hosts("https://127.0.0.1/payload.exe", &allowed);
    assert!(matches!(
        res_loopback,
        Err(SecurityValidationError::InvalidUrl(_))
    ));

    // Private IPv4 (10.0.0.0/8, 192.168.0.0/16)
    let res_private1 =
        SecurityValidator::validate_url_against_hosts("https://10.0.0.1/payload.exe", &allowed);
    assert!(matches!(
        res_private1,
        Err(SecurityValidationError::InvalidUrl(_))
    ));

    let res_private2 =
        SecurityValidator::validate_url_against_hosts("https://192.168.1.1/payload.exe", &allowed);
    assert!(matches!(
        res_private2,
        Err(SecurityValidationError::InvalidUrl(_))
    ));

    // Link-local IPv4
    let res_link_local = SecurityValidator::validate_url_against_hosts(
        "https://169.254.169.254/latest/meta-data",
        &allowed,
    );
    assert!(matches!(
        res_link_local,
        Err(SecurityValidationError::InvalidUrl(_))
    ));

    // Localhost domain
    let res_localhost =
        SecurityValidator::validate_url_against_hosts("https://localhost/download", &allowed);
    assert!(matches!(
        res_localhost,
        Err(SecurityValidationError::InvalidUrl(_))
    ));

    let res_sub_localhost =
        SecurityValidator::validate_url_against_hosts("https://api.localhost/download", &allowed);
    assert!(matches!(
        res_sub_localhost,
        Err(SecurityValidationError::InvalidUrl(_))
    ));
}

// --- HIGH 4: URL userinfo parsing bypass ---
#[test]
fn test_remediation_userinfo_and_punycode_lookalikes() {
    let allowed = ["google.com", "gemini.google"];

    // Standard credential bypass attempt
    let res1 = SecurityValidator::validate_url_against_hosts(
        "https://google.com:password@attacker.com/payload.exe",
        &allowed,
    );
    assert!(matches!(res1, Err(SecurityValidationError::InvalidUrl(_))));

    // Empty password userinfo
    let res2 = SecurityValidator::validate_url_against_hosts(
        "https://admin@gemini.google/download",
        &allowed,
    );
    assert!(matches!(res2, Err(SecurityValidationError::InvalidUrl(_))));

    // IDN / Punycode lookalike domain (e.g. Cyrillic 'о' in google.com -> xn--ggle-p50aa.com)
    let res_idn = SecurityValidator::validate_url_against_hosts(
        "https://xn--ggle-p50aa.com/payload.exe",
        &allowed,
    );
    assert!(matches!(
        res_idn,
        Err(SecurityValidationError::UnexpectedHost { .. })
    ));
}

// --- MEDIUM 1: Installer process timeouts ---
#[test]
fn test_remediation_native_installer_spawner_timeout_bounded() {
    #[cfg(windows)]
    {
        let spawner = NativeInstallerProcessSpawner::with_timeout(Duration::from_millis(300));
        let exe = Path::new("powershell.exe");
        let args = vec![
            "-NoProfile".to_string(),
            "-Command".to_string(),
            "Start-Sleep -Seconds 5".to_string(),
        ];

        let start = std::time::Instant::now();
        let outcome = spawner
            .run_installer(exe, &args, Duration::from_millis(300))
            .unwrap();
        let elapsed = start.elapsed();

        assert!(matches!(outcome, ProcessExecutionOutcome::TimedOut(_)));
        assert!(
            elapsed < Duration::from_secs(3),
            "Spawner must terminate process promptly on timeout"
        );
    }
}

// --- MEDIUM 2: Registry permission errors ---
#[test]
fn test_remediation_registry_error_distinction() {
    let err_denied = RegistryQueryError::AccessDenied("Access denied to HKLM".to_string());
    let err_general = RegistryQueryError::General("Native winreg error 14".to_string());

    assert_eq!(
        format!("{:?}", err_denied),
        "AccessDenied(\"Access denied to HKLM\")"
    );
    assert_ne!(err_denied, err_general);
}

// --- MEDIUM 3: Downloaded executable PE validation ---
#[test]
fn test_remediation_downloaded_executable_pe_validation_edge_cases() {
    let temp_dir = TestTempDir::new("pe_validation_edge_cases");

    // 1. Zero-byte empty file
    let empty_file = temp_dir.path.join("empty.exe");
    std::fs::write(&empty_file, b"").unwrap();
    let res_empty = SecurityValidator::validate_downloaded_executable(&empty_file, 10);
    assert!(res_empty.is_err());

    // 2. Truncated header (< 64 bytes)
    let trunc_file = temp_dir.path.join("truncated.exe");
    std::fs::write(&trunc_file, b"MZ\x00\x00\x00\x00\x00\x00short").unwrap();
    let res_trunc = SecurityValidator::validate_downloaded_executable(&trunc_file, 10);
    assert!(matches!(
        res_trunc,
        Err(SecurityValidationError::InvalidExecutableHeader(_))
    ));

    // 3. Invalid PE offset (< 64)
    let mut bad_offset_bytes = vec![0u8; 128];
    bad_offset_bytes[0] = b'M';
    bad_offset_bytes[1] = b'Z';
    bad_offset_bytes[0x3C] = 0x20; // 32 < 64
    let bad_offset_file = temp_dir.path.join("bad_offset.exe");
    std::fs::write(&bad_offset_file, &bad_offset_bytes).unwrap();
    let res_bad_offset = SecurityValidator::validate_downloaded_executable(&bad_offset_file, 10);
    assert!(matches!(
        res_bad_offset,
        Err(SecurityValidationError::InvalidExecutableHeader(_))
    ));

    // 4. Invalid PE signature (e.g. 'NE\0\0')
    let mut bad_sig_bytes = vec![0u8; 256];
    bad_sig_bytes[0] = b'M';
    bad_sig_bytes[1] = b'Z';
    bad_sig_bytes[0x3C] = 0x80;
    bad_sig_bytes[0x80] = b'N';
    bad_sig_bytes[0x81] = b'E';
    bad_sig_bytes[0x82] = 0;
    bad_sig_bytes[0x83] = 0;
    let bad_sig_file = temp_dir.path.join("bad_sig.exe");
    std::fs::write(&bad_sig_file, &bad_sig_bytes).unwrap();
    let res_bad_sig = SecurityValidator::validate_downloaded_executable(&bad_sig_file, 10);
    assert!(matches!(
        res_bad_sig,
        Err(SecurityValidationError::InvalidExecutableHeader(_))
    ));

    // 5. Valid PE AMD64
    let mut valid_amd64 = vec![0u8; 256];
    valid_amd64[0] = b'M';
    valid_amd64[1] = b'Z';
    valid_amd64[0x3C] = 0x80;
    valid_amd64[0x80] = b'P';
    valid_amd64[0x81] = b'E';
    valid_amd64[0x82] = 0;
    valid_amd64[0x83] = 0;
    valid_amd64[0x84] = 0x64;
    valid_amd64[0x85] = 0x86; // AMD64
    let valid_file = temp_dir.path.join("valid_amd64.exe");
    std::fs::write(&valid_file, &valid_amd64).unwrap();
    let res_valid = SecurityValidator::validate_downloaded_executable(&valid_file, 10);
    assert!(res_valid.is_ok());

    // 6. Non-executable HTML/XML/JSON error pages with leading whitespace
    let html_file = temp_dir.path.join("error.exe");
    std::fs::write(
        &html_file,
        b"\r\n\r\n<!DOCTYPE html><html><body>404 Not Found</body></html>",
    )
    .unwrap();
    let res_html = SecurityValidator::validate_downloaded_executable(&html_file, 10);
    assert!(
        matches!(res_html, Err(SecurityValidationError::InvalidExecutableHeader(msg)) if msg.contains("HTML error page"))
    );

    let xml_file = temp_dir.path.join("error_xml.exe");
    std::fs::write(
        &xml_file,
        b"<?xml version=\"1.0\"?><Error><Code>NoSuchKey</Code></Error>",
    )
    .unwrap();
    let res_xml = SecurityValidator::validate_downloaded_executable(&xml_file, 10);
    assert!(
        matches!(res_xml, Err(SecurityValidationError::InvalidExecutableHeader(msg)) if msg.contains("HTML error page"))
    );
}

#[test]
fn test_remediation_publisher_dn_quoted_and_escaped_commas() {
    // 1. Quoted commas in subject DN (e.g. Anthropic, PBC or Google, LLC)
    assert!(matches_publisher_name(
        "CN=\"Anthropic, PBC\", O=\"Anthropic, PBC\", L=San Francisco, C=US",
        "Anthropic, PBC"
    ));
    assert!(matches_publisher_name(
        "CN=\"Google, LLC\", O=\"Google, LLC\", C=US",
        "Google, LLC"
    ));
    assert!(matches_publisher_name(
        "CN=Google LLC, O=Google LLC, C=US",
        "Google LLC"
    ));

    // 2. Backslash-escaped commas in subject DN
    assert!(matches_publisher_name(
        "CN=Anthropic\\, PBC, O=Anthropic\\, PBC, C=US",
        "Anthropic, PBC"
    ));

    // 3. Substring lookalikes must NOT match
    assert!(!matches_publisher_name(
        "CN=\"Google, LLC Evil Corp\", O=\"Google, LLC Evil Corp\", C=US",
        "Google, LLC"
    ));
    assert!(!matches_publisher_name(
        "CN=Evil, OU=Google LLC, C=US",
        "Google LLC"
    ));
}

#[test]
fn test_remediation_redirect_308_and_query_string() {
    let allowed = vec![
        "github.com".to_string(),
        "release-assets.githubusercontent.com".to_string(),
    ];

    // 1. 308 Permanent Redirect with relative path and query string
    let step = process_redirect_step(
        "https://github.com/org/repo/releases/download/v1.0.0",
        308,
        "/org/repo/assets/installer.exe?token=secret123&sig=abc",
        &allowed,
    )
    .expect("Should resolve valid relative redirect with query string");

    assert_eq!(
        step,
        RedirectStep::NextHop(
            "https://github.com/org/repo/assets/installer.exe?token=secret123&sig=abc".to_string()
        )
    );

    // 2. 307 Temporary Redirect to approved CDN
    let step_cdn = process_redirect_step(
        "https://github.com/org/repo/assets/installer.exe",
        307,
        "https://release-assets.githubusercontent.com/payload.exe",
        &allowed,
    )
    .expect("Should allow redirect to approved CDN");

    assert_eq!(
        step_cdn,
        RedirectStep::NextHop(
            "https://release-assets.githubusercontent.com/payload.exe".to_string()
        )
    );

    // 3. 302 Redirect to attacker domain (blocked)
    let step_attacker = process_redirect_step(
        "https://github.com/org/repo",
        302,
        "https://attacker.com/malicious.exe",
        &allowed,
    );
    assert!(step_attacker.is_err());

    // 4. Downgrade to HTTP (blocked)
    let step_downgrade = process_redirect_step(
        "https://github.com/org/repo",
        301,
        "http://github.com/insecure.exe",
        &allowed,
    );
    assert!(step_downgrade.is_err());
}

#[test]
fn test_remediation_ipv4_mapped_ipv6_ssrf_blocked() {
    let allowed = vec!["127.0.0.1".to_string(), "169.254.169.254".to_string()];

    // IPv4-mapped loopback ::ffff:127.0.0.1
    let res_loopback = SecurityValidator::validate_url_against_hosts(
        "https://[::ffff:127.0.0.1]/payload.exe",
        &allowed,
    );
    assert!(matches!(
        res_loopback,
        Err(SecurityValidationError::InvalidUrl(_))
    ));

    // IPv4-mapped cloud metadata ::ffff:169.254.169.254
    let res_metadata = SecurityValidator::validate_url_against_hosts(
        "https://[::ffff:169.254.169.254]/latest/meta-data/",
        &allowed,
    );
    assert!(matches!(
        res_metadata,
        Err(SecurityValidationError::InvalidUrl(_))
    ));

    // Empty authority userinfo: https://:@host/
    let res_userinfo_empty = SecurityValidator::validate_url_against_hosts(
        "https://:@github.com/download.exe",
        &["github.com"],
    );
    assert!(matches!(
        res_userinfo_empty,
        Err(SecurityValidationError::InvalidUrl(_))
    ));
}

#[test]
fn test_remediation_direct_download_publisher_mismatch_blocked() {
    let catalog = InstallerCatalog::new();
    let installer = WindowsExecutableInstaller::with_deps(
        Box::new(MockDownloader::default()),
        Box::new(MockVerifier {
            status: Some(SignatureVerificationResult::Valid {
                publisher: "CN=Attacker LLC, O=Attacker LLC, C=US".to_string(),
                details: "Valid certificate from unrelated company".to_string(),
            }),
        }),
        Box::new(MockSpawner::default()),
    );

    let mut spec = catalog.get(ProviderId::Grok).unwrap().clone();
    spec.windows_source = Some(InstallSource::DirectDownload {
        url: "https://github.com/AnRkey/Grok-Desktop/releases/download/v1.3.0/Grok.exe".to_string(),
        allowed_hosts: vec!["github.com".to_string()],
        expected_filename: "Grok.exe".to_string(),
        publisher_name: Some("AnRkey".to_string()),
        is_third_party: true,
    });

    let mut consent = ProviderConsent::new();
    consent.grant(ProviderId::Grok);

    let outcome = installer.install(&spec, &consent);
    // Even with consent granted, publisher mismatch with configured publisher_name must be rejected!
    assert_eq!(outcome.status, InstallStatus::Failed);
    assert!(outcome
        .message
        .contains("does not match mandatory expected publisher"));
}

#[test]
fn test_remediation_registry_unavailable_and_key_not_found() {
    let err_unavail =
        RegistryQueryError::RegistryUnavailable("RPC service unavailable".to_string());
    let err_key_not_found = RegistryQueryError::KeyNotFound("Subkey does not exist".to_string());
    let err_val_not_found = RegistryQueryError::ValueNotFound("DisplayName absent".to_string());

    assert_ne!(err_unavail, err_key_not_found);
    assert_ne!(err_unavail, err_val_not_found);

    // Verify WindowsDetector treats RegistryUnavailable as DetectionFailed
    #[derive(Debug)]
    struct UnavailableQuery;
    impl WindowsSystemQuery for UnavailableQuery {
        fn query_uninstall_registry(
            &self,
            _spec: &InstallerProviderSpec,
        ) -> Result<Option<(String, Option<String>)>, RegistryQueryError> {
            Err(RegistryQueryError::RegistryUnavailable(
                "RPC service dead".to_string(),
            ))
        }
        fn query_app_paths_registry(
            &self,
            _spec: &InstallerProviderSpec,
        ) -> Result<Option<String>, RegistryQueryError> {
            Ok(None)
        }
        fn query_appmodel_packages(&self, _spec: &InstallerProviderSpec) -> Option<String> {
            None
        }
        fn query_start_menu_shortcuts(
            &self,
            _spec: &InstallerProviderSpec,
        ) -> Option<(String, Option<String>)> {
            None
        }
        fn query_well_known_paths(&self, _spec: &InstallerProviderSpec) -> Option<String> {
            None
        }
        fn simulate_failure(&self, _spec: &InstallerProviderSpec) -> Option<String> {
            None
        }
    }

    let detector = WindowsDetector::with_query(Box::new(UnavailableQuery));
    let catalog = InstallerCatalog::new();
    let report = detector.detect(catalog.get(ProviderId::ChatGPT).unwrap());
    assert_eq!(report.state, DetectionState::DetectionFailed);
    assert!(report.details.contains("Registry unavailable"));
}

#[test]
fn test_remediation_paths_refer_to_same_binary_relative_and_absolute() {
    let curr = std::env::current_dir().unwrap();
    let abs_path = curr.join("Cargo.toml");
    let rel_path = PathBuf::from("Cargo.toml");

    assert!(paths_refer_to_same_binary(&abs_path, &rel_path));
    assert!(paths_refer_to_same_binary(&rel_path, &abs_path));
}

#[test]
fn test_remediation_untrusted_signature_publisher_mismatch_blocked() {
    let catalog = InstallerCatalog::new();
    let installer = WindowsExecutableInstaller::with_deps(
        Box::new(MockDownloader::default()),
        Box::new(MockVerifier {
            status: Some(SignatureVerificationResult::UntrustedOrSelfSigned {
                publisher: Some("CN=Attacker LLC, O=Attacker LLC, C=US".to_string()),
                reason: "Self-signed certificate from untrusted authority".to_string(),
            }),
        }),
        Box::new(MockSpawner::default()),
    );

    let mut spec = catalog.get(ProviderId::Grok).unwrap().clone();
    spec.windows_source = Some(InstallSource::DirectDownload {
        url: "https://github.com/AnRkey/Grok-Desktop/releases/download/v1.3.0/Grok.exe".to_string(),
        allowed_hosts: vec!["github.com".to_string()],
        expected_filename: "Grok.exe".to_string(),
        publisher_name: Some("AnRkey".to_string()),
        is_third_party: true,
    });

    let mut consent = ProviderConsent::new();
    consent.grant(ProviderId::Grok);

    let outcome = installer.install(&spec, &consent);
    // Even when user granted consent for Grok, untrusted cert with mismatched publisher "Attacker LLC" must be blocked!
    assert_eq!(outcome.status, InstallStatus::Failed);
    assert!(outcome
        .message
        .contains("does not match mandatory expected publisher"));
}

#[test]
fn test_remediation_tampered_hash_mismatch_blocked() {
    let catalog = InstallerCatalog::new();
    let installer = WindowsExecutableInstaller::with_deps(
        Box::new(MockDownloader::default()),
        Box::new(MockVerifier {
            status: Some(SignatureVerificationResult::UntrustedOrSelfSigned {
                publisher: Some("AnRkey".to_string()),
                reason:
                    "File hash mismatch (binary tampered or corrupted): digest mismatch 0x80096010"
                        .to_string(),
            }),
        }),
        Box::new(MockSpawner::default()),
    );

    let mut spec = catalog.get(ProviderId::Grok).unwrap().clone();
    spec.windows_source = Some(InstallSource::DirectDownload {
        url: "https://github.com/AnRkey/Grok-Desktop/releases/download/v1.3.0/Grok.exe".to_string(),
        allowed_hosts: vec!["github.com".to_string()],
        expected_filename: "Grok.exe".to_string(),
        publisher_name: Some("AnRkey".to_string()),
        is_third_party: true,
    });

    let mut consent = ProviderConsent::new();
    consent.grant(ProviderId::Grok);

    let outcome = installer.install(&spec, &consent);
    // Tampered/hash-mismatched binary must NEVER be executed, even with explicit consent!
    assert_eq!(outcome.status, InstallStatus::Failed);
    assert!(outcome.message.contains("Binary integrity check failed"));
}

#[test]
fn test_remediation_rfc4514_hex_escapes_and_special_chars() {
    use crate::installer::platform::windows::executable::matches_publisher_name;

    // RFC 4514 hex escape \20 = space
    assert!(matches_publisher_name(
        r#"CN=Google\20LLC, O=Google LLC"#,
        "Google LLC"
    ));
    // RFC 4514 hex escape \2C = comma
    assert!(matches_publisher_name(
        r#"CN=Anthropic\2C PBC, C=US"#,
        "Anthropic, PBC"
    ));
    // Quoted expected publisher name
    assert!(matches_publisher_name(
        r#"CN="Anthropic, PBC", C=US"#,
        r#""Anthropic, PBC""#
    ));
    // Escaped spaces at beginning/end
    assert!(matches_publisher_name(r#"CN=\ Google LLC\ "#, "Google LLC"));
    // Escaped < and >
    assert!(matches_publisher_name(
        r#"CN=Vendor\<Corp\>"#,
        "Vendor<Corp>"
    ));
    // Quoted and escaped quote inside
    assert!(matches_publisher_name(
        r#"CN="Google \"Alphabet\" LLC""#,
        r#"Google "Alphabet" LLC"#
    ));
    // Case insensitivity
    assert!(matches_publisher_name(r#"CN=google llc"#, "GOOGLE LLC"));
    // Substring mismatch rejection
    assert!(!matches_publisher_name(
        r#"CN=Google LLC Evil, C=US"#,
        "Google LLC"
    ));
}

#[test]
fn test_remediation_multicast_and_reserved_ips_blocked() {
    // IPv4 Multicast (224.0.0.0/4)
    assert!(SecurityValidator::validate_url_against_hosts("https://224.0.0.1/", &["*"]).is_err());
    // IPv4 Reserved (240.0.0.0/4)
    assert!(SecurityValidator::validate_url_against_hosts("https://240.0.0.1/", &["*"]).is_err());
    // IPv6 Multicast (ff00::/8)
    assert!(SecurityValidator::validate_url_against_hosts("https://[ff02::1]/", &["*"]).is_err());
    // IPv6 Documentation (2001:db8::/32)
    assert!(
        SecurityValidator::validate_url_against_hosts("https://[2001:db8::1]/", &["*"]).is_err()
    );
}

#[test]
fn test_remediation_pe_validation_combined_in_executable_installer() {
    #[derive(Debug, Default)]
    struct CorruptDownloader;

    impl Downloader for CorruptDownloader {
        fn download(&self, _url: &str, dest: &Path, _hosts: &[String]) -> Result<u64, String> {
            std::fs::write(dest, b"THIS IS NOT A VALID PE EXECUTABLE HEADER AT ALL")
                .map_err(|e| e.to_string())?;
            Ok(47)
        }
        fn resolve_redirect(&self, _url: &str, _hosts: &[String]) -> Result<String, String> {
            Ok("https://gemini.google/download/setup.exe".to_string())
        }
    }

    let catalog = InstallerCatalog::new();
    let installer = WindowsExecutableInstaller::with_deps(
        Box::new(CorruptDownloader),
        Box::new(MockVerifier::default()),
        Box::new(MockSpawner::default()),
    );

    let spec = catalog.get(ProviderId::Gemini).unwrap();
    let outcome = installer.install(spec, &ProviderConsent::new());
    assert_eq!(outcome.status, InstallStatus::Failed);
    assert!(outcome.message.contains("Invalid PE executable"));
}
