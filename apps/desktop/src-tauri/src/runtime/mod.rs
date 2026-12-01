pub mod linux;
pub mod memory;
pub mod snap;
pub mod traits;
pub mod windows;

pub use linux::{LinuxRuntime, OsProcessLauncher, ProcessLauncher};
pub use traits::RuntimePlatform;
pub use windows::{OsWindowsLauncher, WindowsProcessLauncher, WindowsRuntime};

use crate::domain::{
    discovery::{DiscoverySnapshot, InstalledApplication},
    error::RuntimeError,
    launch::LaunchResult,
    lifecycle::ProcessIdentity,
    provider::ProviderDefinition,
    resource::ResourceSnapshot,
};

/// Fallback runtime for platforms not currently supported by AI-Hub.
/// Returns clear, structured PlatformNotSupported errors for all runtime operations.
#[derive(Debug, Clone, Default)]
pub struct UnsupportedRuntime {
    platform_name: String,
}

impl UnsupportedRuntime {
    pub fn new(platform_name: impl Into<String>) -> Self {
        Self {
            platform_name: platform_name.into(),
        }
    }
}

impl RuntimePlatform for UnsupportedRuntime {
    fn name(&self) -> &'static str {
        "unsupported"
    }

    fn detect_application(
        &self,
        _provider: &ProviderDefinition,
    ) -> Result<Option<InstalledApplication>, RuntimeError> {
        Err(RuntimeError::PlatformNotSupported(format!(
            "Target platform '{}' is not supported by AI-Hub",
            self.platform_name
        )))
    }

    fn discover_all_applications(
        &self,
        _providers: &[ProviderDefinition],
    ) -> Result<DiscoverySnapshot, RuntimeError> {
        Err(RuntimeError::PlatformNotSupported(format!(
            "Target platform '{}' is not supported by AI-Hub",
            self.platform_name
        )))
    }

    fn launch_application(
        &self,
        _app: &InstalledApplication,
    ) -> Result<LaunchResult, RuntimeError> {
        Err(RuntimeError::PlatformNotSupported(format!(
            "Target platform '{}' is not supported by AI-Hub",
            self.platform_name
        )))
    }

    fn is_process_running(&self, _process: &ProcessIdentity) -> Result<bool, RuntimeError> {
        Err(RuntimeError::PlatformNotSupported(format!(
            "Target platform '{}' is not supported by AI-Hub",
            self.platform_name
        )))
    }

    fn validate_process(
        &self,
        _process: &ProcessIdentity,
        _provider: &ProviderDefinition,
    ) -> Result<bool, RuntimeError> {
        Err(RuntimeError::PlatformNotSupported(format!(
            "Target platform '{}' is not supported by AI-Hub",
            self.platform_name
        )))
    }

    fn stop_process(
        &self,
        _process: &ProcessIdentity,
        _graceful_timeout_secs: u32,
        _allow_force: bool,
    ) -> Result<bool, RuntimeError> {
        Err(RuntimeError::PlatformNotSupported(format!(
            "Target platform '{}' is not supported by AI-Hub",
            self.platform_name
        )))
    }

    fn get_system_resources(&self) -> Result<ResourceSnapshot, RuntimeError> {
        Err(RuntimeError::PlatformNotSupported(format!(
            "Target platform '{}' is not supported by AI-Hub",
            self.platform_name
        )))
    }
}

pub fn create_default_runtime() -> Box<dyn RuntimePlatform> {
    #[cfg(target_os = "windows")]
    {
        Box::new(WindowsRuntime::new())
    }
    #[cfg(target_os = "linux")]
    {
        Box::new(LinuxRuntime::new())
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        Box::new(UnsupportedRuntime::new(std::env::consts::OS))
    }
}
