use crate::{
    domain::{
        discovery::{DiscoverySnapshot, InstalledApplication},
        error::RuntimeError,
        launch::LaunchResult,
        lifecycle::ManagedApplication,
        provider::{ProviderDefinition, ProviderId},
        runtime::RuntimeSettings,
        ResourceSnapshot,
    },
    installer::{
        catalog::InstallerCatalog,
        detection::DetectionState,
        orchestrator::InstallerOrchestrator,
        platform::{create_platform_backend, PlatformInstallerBackend},
        report::{InstallStatus, InstallationReport, ProviderInstallOutcome},
        security::ProviderConsent,
    },
    manager::AppLifecycleManager,
};
use std::sync::Arc;
use tauri::State;

#[tauri::command]
pub fn list_providers(
    manager: State<Arc<AppLifecycleManager>>,
) -> Result<Vec<ProviderDefinition>, String> {
    Ok(manager.list_providers())
}

#[tauri::command]
pub fn get_provider_state(
    provider_id: String,
    manager: State<Arc<AppLifecycleManager>>,
) -> Result<ManagedApplication, String> {
    let id: ProviderId = provider_id
        .parse()
        .map_err(|e: RuntimeError| e.to_string())?;
    manager.get_provider_state(id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_active_provider(
    manager: State<Arc<AppLifecycleManager>>,
) -> Result<Option<String>, String> {
    Ok(manager
        .get_active_provider()
        .map(|id| id.as_str().to_string()))
}

#[tauri::command]
pub fn set_active_provider(
    provider_id: String,
    manager: State<Arc<AppLifecycleManager>>,
) -> Result<(), String> {
    let id: ProviderId = provider_id
        .parse()
        .map_err(|e: RuntimeError| e.to_string())?;
    manager.set_active_provider(id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_runtime_settings(
    manager: State<Arc<AppLifecycleManager>>,
) -> Result<RuntimeSettings, String> {
    Ok(manager.get_runtime_settings())
}

#[tauri::command]
pub fn update_runtime_settings(
    settings: RuntimeSettings,
    manager: State<Arc<AppLifecycleManager>>,
) -> Result<RuntimeSettings, String> {
    manager
        .update_runtime_settings(settings)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn discover_provider(
    provider_id: String,
    manager: State<Arc<AppLifecycleManager>>,
) -> Result<Option<InstalledApplication>, String> {
    let id: ProviderId = provider_id
        .parse()
        .map_err(|e: RuntimeError| e.to_string())?;
    manager.discover_provider(id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn discover_all_providers(
    manager: State<Arc<AppLifecycleManager>>,
) -> Result<DiscoverySnapshot, String> {
    manager.discover_all_providers().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn launch_provider(
    provider_id: String,
    manager: State<Arc<AppLifecycleManager>>,
) -> Result<LaunchResult, String> {
    let id: ProviderId = provider_id
        .parse()
        .map_err(|e: RuntimeError| e.to_string())?;
    manager.launch_provider(id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn stop_provider(
    provider_id: String,
    manager: State<Arc<AppLifecycleManager>>,
) -> Result<ManagedApplication, String> {
    let id: ProviderId = provider_id
        .parse()
        .map_err(|e: RuntimeError| e.to_string())?;
    manager.stop_provider(id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn force_stop_provider(
    provider_id: String,
    manager: State<Arc<AppLifecycleManager>>,
) -> Result<ManagedApplication, String> {
    let id: ProviderId = provider_id
        .parse()
        .map_err(|e: RuntimeError| e.to_string())?;
    manager.force_stop_provider(id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn authorize_managed_provider(
    provider_id: String,
    manager: State<Arc<AppLifecycleManager>>,
) -> Result<ManagedApplication, String> {
    let id: ProviderId = provider_id
        .parse()
        .map_err(|e: RuntimeError| e.to_string())?;
    manager
        .authorize_pre_existing(id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn revoke_managed_provider(
    provider_id: String,
    manager: State<Arc<AppLifecycleManager>>,
) -> Result<ManagedApplication, String> {
    let id: ProviderId = provider_id
        .parse()
        .map_err(|e: RuntimeError| e.to_string())?;
    manager
        .revoke_pre_existing_authorization(id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn switch_provider(
    provider_id: String,
    manager: State<Arc<AppLifecycleManager>>,
) -> Result<ManagedApplication, String> {
    let id: ProviderId = provider_id
        .parse()
        .map_err(|e: RuntimeError| e.to_string())?;
    manager.switch_provider(id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_system_resources(
    manager: State<Arc<AppLifecycleManager>>,
) -> Result<ResourceSnapshot, String> {
    manager.get_system_resources().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn reconcile_provider_states(
    manager: State<Arc<AppLifecycleManager>>,
) -> Result<std::collections::HashMap<String, ManagedApplication>, String> {
    let states = manager
        .reconcile_provider_states()
        .map_err(|e| e.to_string())?;
    Ok(states
        .into_iter()
        .map(|(k, v)| (k.as_str().to_string(), v))
        .collect())
}

/// Checks existing installation first to avoid duplicate reinstalls, then installs missing providers
/// via the active platform backend, runs post-install verification, and refreshes discovery state.
pub fn execute_gui_provider_install(
    id: ProviderId,
    confirm_third_party: bool,
    manager: &AppLifecycleManager,
    backend: &dyn PlatformInstallerBackend,
) -> Result<ProviderInstallOutcome, String> {
    let catalog = InstallerCatalog::new();
    let spec = catalog
        .get(id)
        .ok_or_else(|| format!("Unknown provider '{}' in catalog", id.as_str()))?;

    let detection = backend.detector().detect(spec);
    if detection.state == DetectionState::Installed {
        let _ = manager.discover_all_providers();
        return Ok(ProviderInstallOutcome {
            provider_id: id,
            display_name: spec.display_name.clone(),
            status: InstallStatus::AlreadyInstalled,
            message: detection.details,
            installed_location: detection.executable_path.or(detection.package_id),
        });
    }

    let mut consent = ProviderConsent::new();
    if confirm_third_party {
        consent.grant(id);
    }

    let outcome = backend.install_provider(spec, &consent);
    let (os_name, os_arch) = InstallerOrchestrator::detect_os_and_arch();
    let mut report = InstallationReport::new(os_name.to_string(), os_arch.to_string());
    report.add_outcome(outcome);
    backend.verify_and_update_report(&mut report, &catalog);

    let final_outcome = report
        .outcomes
        .into_iter()
        .next()
        .ok_or_else(|| "Installer verification produced no outcome".to_string())?;

    let _ = manager.discover_all_providers();
    Ok(final_outcome)
}

#[tauri::command]
pub async fn install_provider(
    provider_id: String,
    confirm_third_party: Option<bool>,
    manager: State<'_, Arc<AppLifecycleManager>>,
) -> Result<ProviderInstallOutcome, String> {
    let id: ProviderId = provider_id
        .parse()
        .map_err(|e: RuntimeError| e.to_string())?;
    let manager_arc = manager.inner().clone();
    let confirm = confirm_third_party.unwrap_or(false);

    tauri::async_runtime::spawn_blocking(move || {
        let backend = create_platform_backend();
        execute_gui_provider_install(id, confirm, &manager_arc, backend.as_ref())
    })
    .await
    .map_err(|e| format!("Installation task failed: {e}"))?
}
