use crate::domain::{
    discovery::{DiscoverySnapshot, InstalledApplication},
    error::RuntimeError,
    launch::LaunchResult,
    lifecycle::{ProcessIdentity, ProcessInventoryItem},
    provider::ProviderDefinition,
    resource::ResourceSnapshot,
};

pub trait RuntimePlatform: Send + Sync {
    fn name(&self) -> &'static str;

    fn detect_application(
        &self,
        provider: &ProviderDefinition,
    ) -> Result<Option<InstalledApplication>, RuntimeError>;

    fn discover_all_applications(
        &self,
        providers: &[ProviderDefinition],
    ) -> Result<DiscoverySnapshot, RuntimeError>;

    fn launch_application(&self, app: &InstalledApplication) -> Result<LaunchResult, RuntimeError>;

    fn is_process_running(&self, process: &ProcessIdentity) -> Result<bool, RuntimeError>;

    fn validate_process(
        &self,
        process: &ProcessIdentity,
        provider: &ProviderDefinition,
    ) -> Result<bool, RuntimeError>;

    fn stop_process(
        &self,
        process: &ProcessIdentity,
        graceful_timeout_secs: u32,
        allow_force: bool,
    ) -> Result<bool, RuntimeError>;

    fn get_system_resources(&self) -> Result<ResourceSnapshot, RuntimeError>;

    /// Check if a launcher or bootstrap process delegated to an active child process.
    /// Returns the verified active child ProcessIdentity if found and valid.
    fn find_associated_process(
        &self,
        _process: &ProcessIdentity,
        _provider: &ProviderDefinition,
    ) -> Result<Option<ProcessIdentity>, RuntimeError> {
        Ok(None)
    }

    /// Discover an existing running main process for a provider if one exists on the host.
    /// Returns the verified main ProcessIdentity if found and valid.
    fn find_running_process(
        &self,
        _provider: &ProviderDefinition,
    ) -> Result<Option<ProcessIdentity>, RuntimeError> {
        Ok(None)
    }

    /// Discover verified descendant processes belonging to the application process fleet.
    fn find_process_fleet(
        &self,
        _main_pid: u32,
        _main_creation_ticks: Option<u64>,
    ) -> Result<Vec<u32>, RuntimeError> {
        Ok(Vec::new())
    }

    /// Check whether a given process currently owns any visible top-level window.
    fn is_window_visible(&self, _pid: u32) -> bool {
        true
    }

    /// Cache a known executable image path for a PID to assist directory-rooted fleet discovery.
    fn cache_process_image_path(&self, _pid: u32, _path: &str) {}

    /// Capture the complete currently authorized process inventory for the provider.
    fn capture_process_inventory(
        &self,
        process: &ProcessIdentity,
        provider: &ProviderDefinition,
    ) -> Result<Vec<ProcessInventoryItem>, RuntimeError> {
        let mut items = Vec::new();
        let main_alive = self.is_process_running(process).unwrap_or(false);
        if main_alive {
            items.push(ProcessInventoryItem {
                pid: process.pid,
                creation_ticks: process.start_time_ticks,
                canonical_path: process.executable_path.clone(),
                provider_id: provider.id,
                ownership: process.ownership,
                relationship: "main".to_string(),
            });
        }
        if let Ok(fleet) = self.find_process_fleet(process.pid, process.start_time_ticks) {
            for f_pid in fleet {
                if f_pid != process.pid && !items.iter().any(|i| i.pid == f_pid) {
                    items.push(ProcessInventoryItem {
                        pid: f_pid,
                        creation_ticks: None,
                        canonical_path: None,
                        provider_id: provider.id,
                        ownership: process.ownership,
                        relationship: "companion".to_string(),
                    });
                }
            }
        }
        Ok(items)
    }
}
