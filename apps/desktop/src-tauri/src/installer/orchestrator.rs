use super::{
    catalog::{InstallerCatalog, InstallerProviderSpec},
    detection::DetectionReport,
    planner::{InstallationPlan, PlannedAction},
    platform::PlatformInstallerBackend,
    report::{InstallStatus, InstallationReport, ProviderInstallOutcome},
    security::ProviderConsent,
};
use crate::domain::provider::ProviderId;

pub struct InstallerOrchestrator {
    catalog: InstallerCatalog,
    backend: Box<dyn PlatformInstallerBackend>,
    auto_launch: bool,
    consent: ProviderConsent,
}

impl InstallerOrchestrator {
    pub fn new(backend: Box<dyn PlatformInstallerBackend>) -> Self {
        Self {
            catalog: InstallerCatalog::new(),
            backend,
            auto_launch: true,
            consent: ProviderConsent::new(),
        }
    }

    pub fn with_options(
        catalog: InstallerCatalog,
        backend: Box<dyn PlatformInstallerBackend>,
        auto_launch: bool,
        consent: ProviderConsent,
    ) -> Self {
        Self {
            catalog,
            backend,
            auto_launch,
            consent,
        }
    }

    pub fn catalog(&self) -> &InstallerCatalog {
        &self.catalog
    }

    pub fn set_consent(&mut self, consent: ProviderConsent) {
        self.consent = consent;
    }

    pub fn consent(&self) -> &ProviderConsent {
        &self.consent
    }

    pub fn grant_consent(&mut self, provider_id: ProviderId) {
        self.consent.grant(provider_id);
    }

    pub fn set_auto_launch(&mut self, auto_launch: bool) {
        self.auto_launch = auto_launch;
    }

    pub fn detect_os_and_arch() -> (&'static str, &'static str) {
        let os = match std::env::consts::OS {
            "windows" => "Windows",
            "linux" => "Linux",
            "macos" => "macOS",
            other => other,
        };
        (os, std::env::consts::ARCH)
    }

    /// Run pre-installation detection for a list of providers
    pub fn run_pre_detection(&self, provider_ids: &[ProviderId]) -> Vec<DetectionReport> {
        let detector = self.backend.detector();
        let mut reports = Vec::new();
        for &id in provider_ids {
            if let Some(spec) = self.catalog.get(id) {
                reports.push(detector.detect(spec));
            }
        }
        reports
    }

    /// Build an installation plan for the given selections and detections
    pub fn build_plan(
        &self,
        selected_ids: &[ProviderId],
        detections: &[DetectionReport],
    ) -> InstallationPlan {
        InstallationPlan::build(selected_ids, &self.catalog, detections)
    }

    /// Execute the installation plan
    pub fn execute_plan(&self, plan: &InstallationPlan) -> InstallationReport {
        let mut observer = NoopObserver;
        self.execute_plan_with_observer(plan, &mut observer)
    }

    /// Execute the installation plan with an observer
    pub fn execute_plan_with_observer<O: PlanExecutionObserver>(
        &self,
        plan: &InstallationPlan,
        observer: &mut O,
    ) -> InstallationReport {
        let (os_name, os_arch) = Self::detect_os_and_arch();
        let mut report = InstallationReport::new(os_name.to_string(), os_arch.to_string());

        // 1. Process all pre-resolved items (AlreadyInstalled, DetectionFailed, SkippedUncertain).
        // These items MUST NOT enter the installation execution pipeline or trigger installers.
        for item in &plan.items {
            if item.action == PlannedAction::Install {
                continue;
            }

            let outcome = match item.action {
                PlannedAction::SkipAlreadyInstalled => ProviderInstallOutcome {
                    provider_id: item.provider_id,
                    display_name: item.display_name.clone(),
                    status: InstallStatus::AlreadyInstalled,
                    message: item.detection.details.clone(),
                    installed_location: item
                        .detection
                        .executable_path
                        .clone()
                        .or_else(|| item.detection.package_id.clone()),
                },
                PlannedAction::ReportDetectionFailed => ProviderInstallOutcome {
                    provider_id: item.provider_id,
                    display_name: item.display_name.clone(),
                    status: InstallStatus::Failed,
                    message: format!("Skipped execution: {}", item.detection.details),
                    installed_location: None,
                },
                PlannedAction::PromptUncertain => ProviderInstallOutcome {
                    provider_id: item.provider_id,
                    display_name: item.display_name.clone(),
                    status: InstallStatus::SkippedByUser,
                    message: format!(
                        "Skipped: Detection uncertain ({}) and explicit installation was not confirmed",
                        item.detection.details
                    ),
                    installed_location: None,
                },
                PlannedAction::Install => unreachable!(),
            };

            observer.on_item_pre_resolved(item, &outcome);
            report.add_outcome(outcome);
        }

        // 2. Process ONLY items requiring actual installation
        let items_to_install = plan.to_install();
        let total_to_install = items_to_install.len();

        for (idx, item) in items_to_install.iter().enumerate() {
            observer.on_item_start(item, idx, total_to_install);

            let spec: Option<&InstallerProviderSpec> = self.catalog.get(item.provider_id);
            let outcome = if let Some(spec) = spec {
                self.backend.install_provider(spec, &self.consent)
            } else {
                ProviderInstallOutcome {
                    provider_id: item.provider_id,
                    display_name: item.display_name.clone(),
                    status: InstallStatus::Failed,
                    message: "Unknown provider specification in catalog".to_string(),
                    installed_location: None,
                }
            };

            observer.on_item_completed(item, &outcome);
            report.add_outcome(outcome);
        }

        // Post-installation verification
        observer.on_verification_start();
        self.backend
            .verify_and_update_report(&mut report, &self.catalog);
        observer.on_verification_completed();

        // Automatic launch of AI-Hub
        if self.auto_launch {
            observer.on_launch_start();
            match self.backend.launch_ai_hub() {
                Ok(msg) => {
                    report.app_launched = true;
                    report.app_launch_message = Some(msg.clone());
                    observer.on_launch_completed(true, &msg);
                }
                Err(err) => {
                    report.app_launched = false;
                    let msg = format!("Failed to launch AI-Hub: {err}");
                    report.app_launch_message = Some(msg.clone());
                    observer.on_launch_completed(false, &msg);
                }
            }
        } else {
            report.app_launched = false;
            report.app_launch_message = Some("Auto-launch disabled".to_string());
        }

        report
    }
}

pub trait PlanExecutionObserver {
    fn on_item_pre_resolved(
        &mut self,
        _item: &super::planner::PlannedItem,
        _outcome: &ProviderInstallOutcome,
    ) {
    }
    fn on_item_start(&mut self, _item: &super::planner::PlannedItem, _index: usize, _total: usize) {
    }
    fn on_item_completed(
        &mut self,
        _item: &super::planner::PlannedItem,
        _outcome: &ProviderInstallOutcome,
    ) {
    }
    fn on_verification_start(&mut self) {}
    fn on_verification_completed(&mut self) {}
    fn on_launch_start(&mut self) {}
    fn on_launch_completed(&mut self, _success: bool, _message: &str) {}
}

pub struct NoopObserver;
impl PlanExecutionObserver for NoopObserver {}
