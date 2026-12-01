use crate::{
    domain::{
        discovery::{DiscoverySnapshot, DiscoveryStatus, InstalledApplication},
        error::RuntimeError,
        launch::{LaunchResult, LaunchStatus},
        lifecycle::{
            ApplicationLifecycleState, ManagedApplication, ProcessIdentity, ProcessOwnership,
            ShutdownDiagnostics,
        },
        provider::{ProviderDefinition, ProviderId},
        runtime::RuntimeSettings,
        ResourceSnapshot,
    },
    registry::ProviderRegistry,
    runtime::RuntimePlatform,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, RwLock,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ManagedAuthorizationRecord {
    pub provider_id: ProviderId,
    pub pid: u32,
    pub start_time_ticks: Option<u64>,
    pub executable_path: Option<String>,
    pub authorized_at_ms: u64,
}

fn get_authorizations_file_path() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var("LOCALAPPDATA").ok().map(|p| {
            PathBuf::from(p)
                .join("ai-hub")
                .join("managed_authorizations.json")
        })
    }
    #[cfg(not(windows))]
    {
        std::env::var("HOME").ok().map(|p| {
            PathBuf::from(p)
                .join(".config")
                .join("ai-hub")
                .join("managed_authorizations.json")
        })
    }
}

fn load_persisted_authorizations() -> HashMap<ProviderId, ManagedAuthorizationRecord> {
    if let Some(path) = get_authorizations_file_path() {
        if path.is_file() {
            if let Ok(content) = std::fs::read_to_string(&path) {
                if let Ok(records) = serde_json::from_str::<
                    HashMap<ProviderId, ManagedAuthorizationRecord>,
                >(&content)
                {
                    return records;
                }
            }
        }
    }
    HashMap::new()
}

fn save_persisted_authorizations(records: &HashMap<ProviderId, ManagedAuthorizationRecord>) {
    if let Some(path) = get_authorizations_file_path() {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(records) {
            let _ = std::fs::write(&path, json);
        }
    }
}

pub struct AppLifecycleManager {
    registry: ProviderRegistry,
    runtime: Box<dyn RuntimePlatform>,
    settings: Arc<RwLock<RuntimeSettings>>,
    pub(crate) managed_apps: Arc<RwLock<HashMap<ProviderId, ManagedApplication>>>,
    active_provider: Arc<RwLock<Option<ProviderId>>>,
    is_switching: Arc<AtomicBool>,
    pub(crate) unobserved_tracker: Arc<RwLock<HashMap<ProviderId, (u64, u32)>>>,
    pub(crate) authorized_pre_existing:
        Arc<RwLock<HashMap<ProviderId, ManagedAuthorizationRecord>>>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ProcessVerificationOutcome {
    ConfirmedRunning,
    ConfirmedTerminated,
    TemporarilyUnavailable,
    IdentityMismatch(String),
    Unresolved(String),
}

impl AppLifecycleManager {
    pub fn new(runtime: Box<dyn RuntimePlatform>) -> Self {
        let registry = ProviderRegistry::new();
        let mut initial_apps = HashMap::new();

        // Initialize managed states for all known providers
        for p in registry.list() {
            // Check detection status safely
            let initial_state = match runtime.detect_application(&p) {
                Ok(Some(_)) => ApplicationLifecycleState::Installed,
                Ok(None) => ApplicationLifecycleState::NotInstalled,
                Err(_) => ApplicationLifecycleState::Unknown,
            };

            let now_ms = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);

            initial_apps.insert(
                p.id,
                ManagedApplication {
                    provider_id: p.id,
                    lifecycle_state: initial_state,
                    process: None,
                    is_active: false,
                    last_state_change_ms: now_ms,
                    error_message: None,
                    shutdown_diagnostics: None,
                },
            );
        }

        Self {
            registry,
            runtime,
            settings: Arc::new(RwLock::new(RuntimeSettings::default())),
            managed_apps: Arc::new(RwLock::new(initial_apps)),
            active_provider: Arc::new(RwLock::new(None)),
            is_switching: Arc::new(AtomicBool::new(false)),
            unobserved_tracker: Arc::new(RwLock::new(HashMap::new())),
            authorized_pre_existing: Arc::new(RwLock::new(load_persisted_authorizations())),
        }
    }

    pub fn is_pre_existing_authorized(&self, id: ProviderId, pid: u32, ticks: Option<u64>) -> bool {
        if let Ok(records) = self.authorized_pre_existing.read() {
            if let Some(rec) = records.get(&id) {
                if rec.pid == pid {
                    if let (Some(rec_ticks), Some(cur_ticks)) = (rec.start_time_ticks, ticks) {
                        return rec_ticks == cur_ticks;
                    }
                    return true;
                }
            }
        }
        false
    }

    pub fn authorize_pre_existing(
        &self,
        id: ProviderId,
    ) -> Result<ManagedApplication, RuntimeError> {
        let def = self.registry.get(id)?;
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);

        let mut apps = self.managed_apps.write().map_err(|e| {
            RuntimeError::Internal(format!("Failed to acquire write lock on managed apps: {e}"))
        })?;

        let managed = apps.get_mut(&id).ok_or_else(|| {
            RuntimeError::ProviderNotFound(format!("Provider {} not found", id.as_str()))
        })?;

        // Resolve running process
        let mut proc = match &managed.process {
            Some(p) => p.clone(),
            None => {
                if let Ok(Some(running_proc)) = self.runtime.find_running_process(def) {
                    running_proc
                } else {
                    return Err(RuntimeError::ApplicationNotRunning(format!(
                        "Cannot authorize provider {}: no running application found on host",
                        id.as_str()
                    )));
                }
            }
        };

        // Validate process identity before granting management authorization
        self.runtime.validate_process(&proc, def)?;

        // Record authorization
        let record = ManagedAuthorizationRecord {
            provider_id: id,
            pid: proc.pid,
            start_time_ticks: proc.start_time_ticks,
            executable_path: proc.executable_path.clone(),
            authorized_at_ms: now_ms,
        };

        if let Ok(mut auth_map) = self.authorized_pre_existing.write() {
            auth_map.insert(id, record);
            save_persisted_authorizations(&auth_map);
        }

        proc.ownership = ProcessOwnership::PreExistingUserManaged;
        managed.process = Some(proc);
        managed.lifecycle_state = ApplicationLifecycleState::Running;
        managed.last_state_change_ms = now_ms;
        managed.error_message = None;

        Ok(managed.clone())
    }

    pub fn revoke_pre_existing_authorization(
        &self,
        id: ProviderId,
    ) -> Result<ManagedApplication, RuntimeError> {
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);

        if let Ok(mut auth_map) = self.authorized_pre_existing.write() {
            auth_map.remove(&id);
            save_persisted_authorizations(&auth_map);
        }

        let mut apps = self.managed_apps.write().map_err(|e| {
            RuntimeError::Internal(format!("Failed to acquire write lock on managed apps: {e}"))
        })?;

        let managed = apps.get_mut(&id).ok_or_else(|| {
            RuntimeError::ProviderNotFound(format!("Provider {} not found", id.as_str()))
        })?;

        if let Some(proc) = managed.process.as_mut() {
            if proc.ownership == ProcessOwnership::PreExistingUserManaged {
                proc.ownership = ProcessOwnership::DiscoveredUnmanaged;
            }
        }
        managed.last_state_change_ms = now_ms;

        Ok(managed.clone())
    }

    pub fn list_providers(&self) -> Vec<ProviderDefinition> {
        self.registry.list()
    }

    pub fn get_provider_definition(
        &self,
        id: ProviderId,
    ) -> Result<ProviderDefinition, RuntimeError> {
        self.registry.get(id).cloned()
    }

    /// Evaluates the running status and identity of a managed application's process.
    /// Distinguishes confirmed running, confirmed terminated, temporarily unavailable (transient),
    /// process identity mismatch (hard safety failure), and unresolved observation.
    /// Handles adoption of active child processes for AI-Hub owned processes.
    pub(crate) fn verify_and_sync_process_outcome(
        &self,
        managed: &mut ManagedApplication,
        def: &ProviderDefinition,
        now_ms: u64,
    ) -> ProcessVerificationOutcome {
        if managed.process.is_none() {
            // Check if provider's genuine main application is running on host
            if let Ok(Some(mut main_proc)) = self.runtime.find_running_process(def) {
                if let Ok(true) = self.runtime.validate_process(&main_proc, def) {
                    if managed.lifecycle_state == ApplicationLifecycleState::Starting {
                        main_proc.ownership = ProcessOwnership::StartedByAIHub;
                    } else if self.is_pre_existing_authorized(
                        def.id,
                        main_proc.pid,
                        main_proc.start_time_ticks,
                    ) {
                        main_proc.ownership = ProcessOwnership::PreExistingUserManaged;
                    } else {
                        main_proc.ownership = ProcessOwnership::DiscoveredUnmanaged;
                    }
                    managed.process = Some(main_proc);
                    if let Ok(mut tracker) = self.unobserved_tracker.write() {
                        tracker.remove(&def.id);
                    }
                    return ProcessVerificationOutcome::ConfirmedRunning;
                }
            }

            // If application is in Starting state within startup grace period (< 5000ms),
            // preserve Starting state as temporarily unavailable while launching
            let is_recent_change = now_ms.saturating_sub(managed.last_state_change_ms) < 5000;
            if managed.lifecycle_state == ApplicationLifecycleState::Starting && is_recent_change {
                return ProcessVerificationOutcome::TemporarilyUnavailable;
            }

            return ProcessVerificationOutcome::ConfirmedTerminated;
        }

        let mut proc = managed.process.as_ref().unwrap().clone();
        if proc.ownership == ProcessOwnership::DiscoveredUnmanaged {
            if self.is_pre_existing_authorized(def.id, proc.pid, proc.start_time_ticks) {
                proc.ownership = ProcessOwnership::PreExistingUserManaged;
                managed.process = Some(proc.clone());
            }
        } else if proc.ownership == ProcessOwnership::PreExistingUserManaged {
            if !self.is_pre_existing_authorized(def.id, proc.pid, proc.start_time_ticks) {
                proc.ownership = ProcessOwnership::DiscoveredUnmanaged;
                managed.process = Some(proc.clone());
            }
        }

        let mut is_alive = self.runtime.is_process_running(&proc).unwrap_or(false);

        if !is_alive && proc.ownership == ProcessOwnership::StartedByAIHub {
            if let Ok(Some(child_proc)) = self.runtime.find_associated_process(&proc, def) {
                managed.process = Some(child_proc);
                is_alive = true;
            } else if let Ok(Some(mut main_proc)) = self.runtime.find_running_process(def) {
                if let Ok(true) = self.runtime.validate_process(&main_proc, def) {
                    main_proc.ownership = proc.ownership;
                    managed.process = Some(main_proc);
                    is_alive = true;
                }
            }
        }

        if !is_alive {
            // Check for hard identity failure / PID reuse:
            if let Err(RuntimeError::ProcessVerificationFailed(err)) =
                self.runtime.validate_process(&proc, def)
            {
                return ProcessVerificationOutcome::IdentityMismatch(err);
            }

            // Bounded observation reconciliation:
            let (first_unobserved, count) = {
                let tracker = self
                    .unobserved_tracker
                    .read()
                    .unwrap_or_else(|e| e.into_inner());
                tracker.get(&def.id).copied().unwrap_or((now_ms, 0))
            };

            let elapsed = now_ms.saturating_sub(first_unobserved);
            let is_recent_change = now_ms.saturating_sub(managed.last_state_change_ms) < 5000;

            // Bounded reconciliation confirmation:
            // Require at least 3 consecutive observation misses AND >= 8000ms unobserved duration
            // outside any recent transition grace window before treating as confirmed terminated.
            if count >= 3 && elapsed >= 8000 && !is_recent_change {
                // Before declaring confirmed terminated, check if provider's genuine main application is active under another PID
                if proc.ownership == ProcessOwnership::StartedByAIHub {
                    if let Ok(Some(mut main_proc)) = self.runtime.find_running_process(def) {
                        if main_proc.pid != proc.pid {
                            if let Ok(true) = self.runtime.validate_process(&main_proc, def) {
                                main_proc.ownership = proc.ownership;
                                managed.process = Some(main_proc);
                                if let Ok(mut tracker) = self.unobserved_tracker.write() {
                                    tracker.remove(&def.id);
                                }
                                return ProcessVerificationOutcome::ConfirmedRunning;
                            }
                        }
                    }
                }

                // Check if any companion fleet processes remain alive
                let fleet = self
                    .runtime
                    .find_process_fleet(proc.pid, proc.start_time_ticks)
                    .unwrap_or_default();
                let fleet_alive: Vec<u32> = fleet
                    .into_iter()
                    .filter(|&p| {
                        self.runtime
                            .is_process_running(&ProcessIdentity::new(
                                p,
                                String::new(),
                                None,
                                ProcessOwnership::StartedByAIHub,
                            ))
                            .unwrap_or(true)
                    })
                    .collect();

                if !fleet_alive.is_empty() {
                    let companion_pid = fleet_alive[0];
                    let mut companion_proc = ProcessIdentity::new(
                        companion_pid,
                        format!("{}-companion", def.id.as_str()),
                        None,
                        proc.ownership,
                    );
                    companion_proc.executable_path = proc.executable_path.clone();
                    managed.process = Some(companion_proc);
                    if let Ok(mut tracker) = self.unobserved_tracker.write() {
                        tracker.remove(&def.id);
                    }
                    return ProcessVerificationOutcome::ConfirmedRunning;
                }

                ProcessVerificationOutcome::ConfirmedTerminated
            } else {
                ProcessVerificationOutcome::TemporarilyUnavailable
            }
        } else {
            let active_proc = managed.process.as_ref().unwrap();
            match self.runtime.validate_process(active_proc, def) {
                Ok(true) => ProcessVerificationOutcome::ConfirmedRunning,
                Ok(false) => ProcessVerificationOutcome::IdentityMismatch(format!(
                    "Process PID {} image validation failed for provider {}",
                    active_proc.pid,
                    def.id.as_str()
                )),
                Err(RuntimeError::ProcessVerificationFailed(err)) => {
                    ProcessVerificationOutcome::IdentityMismatch(err)
                }
                Err(e) => ProcessVerificationOutcome::Unresolved(e.to_string()),
            }
        }
    }

    /// Checks whether the managed process for a provider is alive and valid.
    pub(crate) fn verify_and_sync_process(
        &self,
        managed: &mut ManagedApplication,
        def: &ProviderDefinition,
    ) -> bool {
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        matches!(
            self.verify_and_sync_process_outcome(managed, def, now_ms),
            ProcessVerificationOutcome::ConfirmedRunning
        )
    }

    /// Reconciles running/starting/error state distinguishing confirmed running, confirmed terminated,
    /// temporarily unavailable observation, and identity mismatch.
    pub(crate) fn reconcile_managed_process_state(
        &self,
        managed: &mut ManagedApplication,
        def: &ProviderDefinition,
        now_ms: u64,
    ) {
        if managed.lifecycle_state != ApplicationLifecycleState::Running
            && managed.lifecycle_state != ApplicationLifecycleState::Starting
            && !(managed.lifecycle_state == ApplicationLifecycleState::Error
                && managed.process.is_some())
        {
            if managed.lifecycle_state != ApplicationLifecycleState::Stopping {
                // If the provider has a verified main process running on host, discover it!
                if let Ok(Some(mut main_proc)) = self.runtime.find_running_process(def) {
                    if let Ok(true) = self.runtime.validate_process(&main_proc, def) {
                        if self.is_pre_existing_authorized(
                            def.id,
                            main_proc.pid,
                            main_proc.start_time_ticks,
                        ) {
                            main_proc.ownership = ProcessOwnership::PreExistingUserManaged;
                        } else {
                            main_proc.ownership = ProcessOwnership::DiscoveredUnmanaged;
                        }
                        let is_win_vis = self.runtime.is_window_visible(main_proc.pid);
                        if !is_win_vis {
                            managed.shutdown_diagnostics = Some(ShutdownDiagnostics {
                                main_pid: Some(main_proc.pid),
                                remaining_process_count: 1,
                                remaining_pids: vec![main_proc.pid],
                                shutdown_stage: "window_closed".to_string(),
                                graceful_result: "gui_closed".to_string(),
                                force_result: None,
                                failure_reason: None,
                                main_alive: true,
                                force_authorized: main_proc.ownership.can_terminate(),
                                window_closed: true,
                            });
                        }
                        managed.process = Some(main_proc);
                        managed.lifecycle_state = ApplicationLifecycleState::Running;
                        managed.last_state_change_ms = now_ms;
                        managed.error_message = None;
                        if let Ok(mut tracker) = self.unobserved_tracker.write() {
                            tracker.remove(&def.id);
                        }
                    }
                }
            }
            return;
        }

        let outcome = self.verify_and_sync_process_outcome(managed, def, now_ms);
        match outcome {
            ProcessVerificationOutcome::ConfirmedRunning => {
                if let Ok(mut tracker) = self.unobserved_tracker.write() {
                    tracker.remove(&def.id);
                }
                if managed.lifecycle_state == ApplicationLifecycleState::Starting {
                    managed.lifecycle_state = ApplicationLifecycleState::Running;
                    managed.last_state_change_ms = now_ms;
                    managed.error_message = None;
                } else if managed.lifecycle_state == ApplicationLifecycleState::Running {
                    managed.error_message = None;
                }

                if let Some(proc) = managed.process.as_ref() {
                    let is_win_vis = self.runtime.is_window_visible(proc.pid);
                    if !is_win_vis {
                        let fleet = self
                            .runtime
                            .find_process_fleet(proc.pid, proc.start_time_ticks)
                            .unwrap_or_default();
                        let mut remaining_pids = fleet;
                        if !remaining_pids.contains(&proc.pid) {
                            remaining_pids.push(proc.pid);
                        }
                        let count = remaining_pids.len();
                        managed.shutdown_diagnostics = Some(ShutdownDiagnostics {
                            main_pid: Some(proc.pid),
                            remaining_process_count: count,
                            remaining_pids,
                            shutdown_stage: "window_closed".to_string(),
                            graceful_result: "gui_closed".to_string(),
                            force_result: None,
                            failure_reason: None,
                            main_alive: true,
                            force_authorized: proc.ownership.can_terminate(),
                            window_closed: true,
                        });
                    } else if let Some(diag) = managed.shutdown_diagnostics.as_mut() {
                        diag.window_closed = false;
                    }
                }
            }
            ProcessVerificationOutcome::TemporarilyUnavailable => {
                let mut tracker = self
                    .unobserved_tracker
                    .write()
                    .unwrap_or_else(|e| e.into_inner());
                let entry = tracker.entry(def.id).or_insert((now_ms, 0));
                entry.1 += 1;
                // Temporarily unavailable for observation (e.g. transient Alt+Tab, focus change, PLM minimize).
                // Preserve managed.process and keep current Running/Starting/Error state!
            }
            ProcessVerificationOutcome::ConfirmedTerminated => {
                if let Ok(mut tracker) = self.unobserved_tracker.write() {
                    tracker.remove(&def.id);
                }
                if let Ok(mut auth_map) = self.authorized_pre_existing.write() {
                    if auth_map.remove(&def.id).is_some() {
                        save_persisted_authorizations(&auth_map);
                    }
                }
                managed.process = None;
                managed.is_active = false;
                managed.error_message = None;
                managed.lifecycle_state = ApplicationLifecycleState::Installed;
                managed.last_state_change_ms = now_ms;

                if let Ok(mut active) = self.active_provider.write() {
                    if *active == Some(def.id) {
                        *active = None;
                    }
                }
            }
            ProcessVerificationOutcome::IdentityMismatch(err_msg) => {
                // Immediate security/safety transition: PID reuse or mismatched binary.
                if let Ok(mut tracker) = self.unobserved_tracker.write() {
                    tracker.remove(&def.id);
                }
                if let Ok(mut auth_map) = self.authorized_pre_existing.write() {
                    if auth_map.remove(&def.id).is_some() {
                        save_persisted_authorizations(&auth_map);
                    }
                }
                managed.process = None;
                managed.is_active = false;
                managed.error_message = Some(err_msg);
                managed.lifecycle_state = ApplicationLifecycleState::Error;
                managed.last_state_change_ms = now_ms;

                if let Ok(mut active) = self.active_provider.write() {
                    if *active == Some(def.id) {
                        *active = None;
                    }
                }
            }
            ProcessVerificationOutcome::Unresolved(_) => {
                // Observation unresolved; preserve current state
            }
        }
    }

    pub fn get_provider_state(&self, id: ProviderId) -> Result<ManagedApplication, RuntimeError> {
        let def = self.registry.get(id)?;
        let mut apps = self.managed_apps.write().map_err(|e| {
            RuntimeError::Internal(format!("Failed to acquire write lock on managed apps: {e}"))
        })?;

        let managed = apps.get_mut(&id).ok_or_else(|| {
            RuntimeError::ProviderNotFound(format!(
                "Provider {} not found in managed apps",
                id.as_str()
            ))
        })?;

        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);

        self.reconcile_managed_process_state(managed, def, now_ms);

        Ok(managed.clone())
    }

    pub fn get_active_provider(&self) -> Option<ProviderId> {
        self.active_provider.read().ok().and_then(|guard| *guard)
    }

    pub fn set_active_provider(&self, id: ProviderId) -> Result<(), RuntimeError> {
        // Validate provider exists
        self.registry.get(id)?;

        let mut active = self.active_provider.write().map_err(|e| {
            RuntimeError::Internal(format!(
                "Failed to acquire write lock on active provider: {e}"
            ))
        })?;
        *active = Some(id);

        // Update is_active flags across all managed applications
        let mut apps = self.managed_apps.write().map_err(|e| {
            RuntimeError::Internal(format!("Failed to acquire write lock on managed apps: {e}"))
        })?;

        for (pid, app) in apps.iter_mut() {
            app.is_active = *pid == id;
        }

        Ok(())
    }

    pub fn get_runtime_settings(&self) -> RuntimeSettings {
        self.settings.read().map(|s| s.clone()).unwrap_or_default()
    }

    pub fn update_runtime_settings(
        &self,
        new_settings: RuntimeSettings,
    ) -> Result<RuntimeSettings, RuntimeError> {
        new_settings.validate()?;

        let mut settings = self.settings.write().map_err(|e| {
            RuntimeError::Internal(format!(
                "Failed to acquire write lock on runtime settings: {e}"
            ))
        })?;
        *settings = new_settings.clone();
        Ok(new_settings)
    }

    pub fn discover_provider(
        &self,
        id: ProviderId,
    ) -> Result<Option<InstalledApplication>, RuntimeError> {
        let def = self.registry.get(id)?;
        let app = self.runtime.detect_application(def)?;
        let is_installed = app.is_some();
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);

        // Update managed state with discovered reality
        let mut apps = self.managed_apps.write().map_err(|e| {
            RuntimeError::Internal(format!("Failed to acquire write lock on managed apps: {e}"))
        })?;

        if let Some(managed) = apps.get_mut(&id) {
            if managed.lifecycle_state == ApplicationLifecycleState::Running
                || managed.lifecycle_state == ApplicationLifecycleState::Starting
                || (managed.lifecycle_state == ApplicationLifecycleState::Error
                    && managed.process.is_some())
            {
                self.reconcile_managed_process_state(managed, def, now_ms);
            } else {
                managed.lifecycle_state = if is_installed {
                    ApplicationLifecycleState::Installed
                } else {
                    ApplicationLifecycleState::NotInstalled
                };
                managed.last_state_change_ms = now_ms;
            }
        }

        Ok(app)
    }

    pub fn discover_all_providers(&self) -> Result<DiscoverySnapshot, RuntimeError> {
        let providers = self.registry.list();
        let snapshot = self.runtime.discover_all_applications(&providers)?;

        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);

        let mut apps = self.managed_apps.write().map_err(|e| {
            RuntimeError::Internal(format!("Failed to acquire write lock on managed apps: {e}"))
        })?;

        for res in &snapshot.results {
            if let Some(managed) = apps.get_mut(&res.provider_id) {
                if managed.lifecycle_state == ApplicationLifecycleState::Running
                    || managed.lifecycle_state == ApplicationLifecycleState::Starting
                    || (managed.lifecycle_state == ApplicationLifecycleState::Error
                        && managed.process.is_some())
                {
                    if let Ok(def) = self.registry.get(res.provider_id) {
                        self.reconcile_managed_process_state(managed, def, now_ms);
                    }
                    if managed.lifecycle_state == ApplicationLifecycleState::Running
                        || managed.lifecycle_state == ApplicationLifecycleState::Starting
                        || (managed.lifecycle_state == ApplicationLifecycleState::Error
                            && managed.process.is_some())
                    {
                        continue;
                    }
                }

                match res.status {
                    DiscoveryStatus::Confirmed => {
                        managed.lifecycle_state = ApplicationLifecycleState::Installed;
                        managed.last_state_change_ms = now_ms;
                        managed.error_message = None;
                    }
                    DiscoveryStatus::NotInstalled => {
                        managed.lifecycle_state = ApplicationLifecycleState::NotInstalled;
                        managed.last_state_change_ms = now_ms;
                        managed.error_message = None;
                    }
                    DiscoveryStatus::Ambiguous => {
                        managed.lifecycle_state = ApplicationLifecycleState::Unknown;
                        managed.last_state_change_ms = now_ms;
                        managed.error_message = res.details.clone();
                    }
                    DiscoveryStatus::Unavailable | DiscoveryStatus::Failed => {
                        managed.error_message = res.details.clone();
                    }
                }
            }
        }

        Ok(snapshot)
    }

    pub fn launch_provider(&self, id: ProviderId) -> Result<LaunchResult, RuntimeError> {
        let def = self.registry.get(id)?;
        let settings = self.get_runtime_settings();

        // 1. Check if already running with active process
        {
            let mut apps = self.managed_apps.write().map_err(|e| {
                RuntimeError::Internal(format!("Failed to acquire write lock on managed apps: {e}"))
            })?;
            if let Some(managed) = apps.get_mut(&id) {
                if managed.lifecycle_state == ApplicationLifecycleState::Running {
                    if self.verify_and_sync_process(managed, def) {
                        let proc = managed.process.as_ref().unwrap();
                        return Ok(LaunchResult {
                            provider_id: id,
                            status: LaunchStatus::AlreadyRunning,
                            process: Some(proc.clone()),
                            details: Some(format!(
                                "Application {} is already running with PID {}",
                                id.as_str(),
                                proc.pid
                            )),
                            launched_at_ms: proc
                                .start_time_ms
                                .unwrap_or(managed.last_state_change_ms),
                        });
                    }
                }
            }
        }

        // Check if an existing main process for this provider is already running on the host
        // (Fix C: Claude single-instance launch adoption / already running instances)
        if let Ok(Some(mut existing_proc)) = self.runtime.find_running_process(def) {
            let now_ms = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);

            if self.is_pre_existing_authorized(
                def.id,
                existing_proc.pid,
                existing_proc.start_time_ticks,
            ) {
                existing_proc.ownership = ProcessOwnership::PreExistingUserManaged;
            } else {
                existing_proc.ownership = ProcessOwnership::DiscoveredUnmanaged;
            }

            let mut apps = self.managed_apps.write().map_err(|e| {
                RuntimeError::Internal(format!("Failed to acquire write lock on managed apps: {e}"))
            })?;
            if let Some(managed) = apps.get_mut(&id) {
                managed.lifecycle_state = ApplicationLifecycleState::Running;
                managed.process = Some(existing_proc.clone());
                managed.is_active = true;
                managed.last_state_change_ms = now_ms;
                managed.error_message = None;
            }
            if let Ok(mut active) = self.active_provider.write() {
                *active = Some(id);
            }
            for (pid, a) in apps.iter_mut() {
                a.is_active = *pid == id;
            }

            return Ok(LaunchResult {
                provider_id: id,
                status: LaunchStatus::AlreadyRunning,
                process: Some(existing_proc.clone()),
                details: Some(format!(
                    "Application {} is already running on system with PID {}",
                    def.name, existing_proc.pid
                )),
                launched_at_ms: existing_proc.start_time_ms.unwrap_or(now_ms),
            });
        }

        // 2. Reject if another switch or launch operation is already in progress
        if self.is_switching.load(Ordering::SeqCst) {
            return Err(RuntimeError::OperationInProgress(
                "A provider switch or launch is already in progress".to_string(),
            ));
        }

        // 3. Check if other providers are currently running
        let other_running = {
            let apps = self.managed_apps.read().map_err(|e| {
                RuntimeError::Internal(format!("Failed to acquire read lock on managed apps: {e}"))
            })?;
            apps.iter().any(|(&pid, app)| {
                pid != id
                    && (app.lifecycle_state == ApplicationLifecycleState::Running
                        || app.lifecycle_state == ApplicationLifecycleState::Starting
                        || app.lifecycle_state == ApplicationLifecycleState::Stopping
                        || (app.lifecycle_state == ApplicationLifecycleState::Error
                            && app.process.is_some()))
            })
        };

        // 4. In Resource Saver (Enforced) mode, if another application is running,
        // apply the safe serialized switching policy (gracefully stop old app and verify exit before launching target)
        if settings.resource_saver_mode && other_running {
            let switched = self.switch_provider(id)?;
            return Ok(LaunchResult {
                provider_id: id,
                status: LaunchStatus::Running,
                process: switched.process,
                details: Some(format!(
                    "Application {} launched with Resource Saver single-instance enforcement (switched from previous provider)",
                    def.name
                )),
                launched_at_ms: switched.last_state_change_ms,
            });
        }

        // 5. In Advisory Only mode (or when no other app is running), launch directly
        self.launch_provider_internal(id)
    }

    pub(crate) fn launch_provider_internal(
        &self,
        id: ProviderId,
    ) -> Result<LaunchResult, RuntimeError> {
        let def = self.registry.get(id)?;
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);

        // Stage 1: State validation and in-flight guard
        {
            let mut apps = self.managed_apps.write().map_err(|e| {
                RuntimeError::Internal(format!("Failed to acquire write lock on managed apps: {e}"))
            })?;

            let managed = apps.get_mut(&id).ok_or_else(|| {
                RuntimeError::ProviderNotFound(format!(
                    "Provider {} not found in managed apps",
                    id.as_str()
                ))
            })?;

            // Guard against duplicate in-flight requests
            if managed.lifecycle_state == ApplicationLifecycleState::Starting {
                return Err(RuntimeError::OperationInProgress(format!(
                    "Launch operation already in progress for {}",
                    id.as_str()
                )));
            }

            // Check if already running with active process
            if managed.lifecycle_state == ApplicationLifecycleState::Running {
                if self.verify_and_sync_process(managed, def) {
                    let proc = managed.process.as_ref().unwrap();
                    return Ok(LaunchResult {
                        provider_id: id,
                        status: LaunchStatus::AlreadyRunning,
                        process: Some(proc.clone()),
                        details: Some(format!(
                            "Application {} is already running with PID {}",
                            id.as_str(),
                            proc.pid
                        )),
                        launched_at_ms: proc.start_time_ms.unwrap_or(now_ms),
                    });
                }
                // Process is dead / stale: clear process identity and reset state
                managed.process = None;
                managed.lifecycle_state = ApplicationLifecycleState::Installed;
            }

            // Mark Starting to lock out concurrent attempts
            managed.lifecycle_state = ApplicationLifecycleState::Starting;
            managed.last_state_change_ms = now_ms;
            managed.error_message = None;
        }

        // Stage 2: Application detection
        let app_result = self.runtime.detect_application(def);
        let app = match app_result {
            Ok(Some(app)) => app,
            Ok(None) => {
                if let Ok(mut apps) = self.managed_apps.write() {
                    if let Some(managed) = apps.get_mut(&id) {
                        managed.lifecycle_state = ApplicationLifecycleState::NotInstalled;
                        managed.error_message = Some("Application is not installed".to_string());
                        managed.last_state_change_ms = SystemTime::now()
                            .duration_since(UNIX_EPOCH)
                            .map(|d| d.as_millis() as u64)
                            .unwrap_or(0);
                    }
                }
                return Err(RuntimeError::ApplicationNotInstalled(format!(
                    "Application for provider {} is not installed on this system",
                    id.as_str()
                )));
            }
            Err(e) => {
                if let Ok(mut apps) = self.managed_apps.write() {
                    if let Some(managed) = apps.get_mut(&id) {
                        managed.lifecycle_state = ApplicationLifecycleState::Error;
                        managed.error_message = Some(e.to_string());
                        managed.last_state_change_ms = SystemTime::now()
                            .duration_since(UNIX_EPOCH)
                            .map(|d| d.as_millis() as u64)
                            .unwrap_or(0);
                    }
                }
                return Err(e);
            }
        };

        // Stage 3: Execution through runtime platform
        match self.runtime.launch_application(&app) {
            Ok(result) => {
                // Update managed application record
                let mut apps = self.managed_apps.write().map_err(|e| {
                    RuntimeError::Internal(format!(
                        "Failed to acquire write lock on managed apps: {e}"
                    ))
                })?;

                if let Some(managed) = apps.get_mut(&id) {
                    managed.process = result.process.clone();
                    managed.lifecycle_state = if result.status == LaunchStatus::Running {
                        ApplicationLifecycleState::Running
                    } else {
                        ApplicationLifecycleState::Starting
                    };
                    managed.last_state_change_ms = result.launched_at_ms;
                    managed.error_message = None;
                }

                // Set active provider
                if let Ok(mut active) = self.active_provider.write() {
                    *active = Some(id);
                }
                for (pid, a) in apps.iter_mut() {
                    a.is_active = *pid == id;
                }

                Ok(result)
            }
            Err(err) => {
                if let Ok(mut apps) = self.managed_apps.write() {
                    if let Some(managed) = apps.get_mut(&id) {
                        managed.lifecycle_state = ApplicationLifecycleState::Error;
                        managed.error_message = Some(err.to_string());
                        managed.last_state_change_ms = SystemTime::now()
                            .duration_since(UNIX_EPOCH)
                            .map(|d| d.as_millis() as u64)
                            .unwrap_or(0);
                    }
                }
                Err(err)
            }
        }
    }

    pub fn stop_provider(&self, id: ProviderId) -> Result<ManagedApplication, RuntimeError> {
        self.stop_provider_internal(id, false)
    }

    pub fn force_stop_provider(&self, id: ProviderId) -> Result<ManagedApplication, RuntimeError> {
        self.stop_provider_internal(id, true)
    }

    pub(crate) fn stop_provider_internal(
        &self,
        id: ProviderId,
        force_requested: bool,
    ) -> Result<ManagedApplication, RuntimeError> {
        let def = self.registry.get(id)?;
        let settings = self.get_runtime_settings();
        let timeout_secs = if force_requested {
            0
        } else {
            settings.graceful_shutdown_timeout_secs
        };
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);

        // 1. Inspect state, enforce concurrency guard, and atomically mark Stopping state
        let proc = {
            let mut apps = self.managed_apps.write().map_err(|e| {
                RuntimeError::Internal(format!("Failed to acquire write lock on managed apps: {e}"))
            })?;
            let managed = apps.get_mut(&id).ok_or_else(|| {
                RuntimeError::ProviderNotFound(format!(
                    "Provider {} not found in managed apps",
                    id.as_str()
                ))
            })?;

            if managed.lifecycle_state == ApplicationLifecycleState::Stopping {
                return Err(RuntimeError::OperationInProgress(format!(
                    "Stop operation already in progress for {}",
                    id.as_str()
                )));
            }

            let mut proc = match &managed.process {
                Some(p) => p.clone(),
                None => {
                    // Check if provider main process is running on host before rejecting
                    if let Ok(Some(main_proc)) = self.runtime.find_running_process(def) {
                        main_proc
                    } else if managed.lifecycle_state == ApplicationLifecycleState::Starting {
                        return Err(RuntimeError::OperationInProgress(format!(
                            "Cannot stop provider {}: launch operation is still in progress",
                            id.as_str()
                        )));
                    } else {
                        return Err(RuntimeError::ApplicationNotRunning(format!(
                            "Cannot stop provider {}: no running process tracked",
                            id.as_str()
                        )));
                    }
                }
            };

            // Sync authorization if pre-existing
            if proc.ownership == ProcessOwnership::DiscoveredUnmanaged {
                if self.is_pre_existing_authorized(def.id, proc.pid, proc.start_time_ticks) {
                    proc.ownership = ProcessOwnership::PreExistingUserManaged;
                    managed.process = Some(proc.clone());
                }
            }

            if managed.lifecycle_state != ApplicationLifecycleState::Running
                && managed.lifecycle_state != ApplicationLifecycleState::Starting
                && managed.lifecycle_state != ApplicationLifecycleState::Error
            {
                return Err(RuntimeError::ApplicationNotRunning(format!(
                    "Cannot stop provider {}: lifecycle state is {:?}",
                    id.as_str(),
                    managed.lifecycle_state
                )));
            }

            // Stage 1: Validate management authorization
            if !proc.ownership.can_terminate() {
                return Err(RuntimeError::ProcessOwnershipUnknown(format!(
                    "Cannot stop provider {}: process PID {} was not started by AI-Hub and is not authorized for management (ownership: {:?})",
                    id.as_str(),
                    proc.pid,
                    proc.ownership
                )));
            }

            // Atomically mark Stopping state to prevent duplicate concurrent stop requests
            managed.lifecycle_state = ApplicationLifecycleState::Stopping;
            managed.last_state_change_ms = now_ms;

            proc
        };

        // 2. Process identity validation & child adoption before touching the process
        let original_ownership = proc.ownership;
        let mut active_proc = proc;
        if let Some(path) = &active_proc.executable_path {
            self.runtime.cache_process_image_path(active_proc.pid, path);
        }
        match self.runtime.validate_process(&active_proc, def) {
            Ok(true) => {
                // Process is confirmed running and matches identity
            }
            Ok(false) => {
                // Process PID is not running in OS. Check if provider main process is running under another PID before clearing!
                let mut found_main = false;
                if let Ok(Some(mut main_proc)) = self.runtime.find_running_process(def) {
                    if let Ok(true) = self.runtime.validate_process(&main_proc, def) {
                        if original_ownership.is_managed() {
                            main_proc.ownership = original_ownership;
                        }
                        active_proc = main_proc;
                        found_main = true;
                        if let Ok(mut apps) = self.managed_apps.write() {
                            if let Some(managed) = apps.get_mut(&id) {
                                managed.process = Some(active_proc.clone());
                            }
                        }
                    }
                } else if let Ok(Some(mut child_proc)) =
                    self.runtime.find_associated_process(&active_proc, def)
                {
                    if let Ok(true) = self.runtime.validate_process(&child_proc, def) {
                        if original_ownership.is_managed() {
                            child_proc.ownership = original_ownership;
                        }
                        active_proc = child_proc;
                        found_main = true;
                        if let Ok(mut apps) = self.managed_apps.write() {
                            if let Some(managed) = apps.get_mut(&id) {
                                managed.process = Some(active_proc.clone());
                            }
                        }
                    }
                }

                if !found_main {
                    // Check if any fleet/companion processes remain alive
                    let fleet = self
                        .runtime
                        .find_process_fleet(active_proc.pid, active_proc.start_time_ticks)
                        .unwrap_or_default();
                    let fleet_alive: Vec<u32> = fleet
                        .into_iter()
                        .filter(|&p| {
                            self.runtime
                                .is_process_running(&ProcessIdentity::new(
                                    p,
                                    String::new(),
                                    None,
                                    ProcessOwnership::StartedByAIHub,
                                ))
                                .unwrap_or(true)
                        })
                        .collect();

                    if fleet_alive.is_empty() {
                        // Confirmed cleanly exited already: no main process running and no companion fleet alive
                        let mut apps = self.managed_apps.write().map_err(|e| {
                            RuntimeError::Internal(format!(
                                "Failed to acquire write lock on managed apps: {e}"
                            ))
                        })?;
                        if let Some(managed) = apps.get_mut(&id) {
                            managed.lifecycle_state = ApplicationLifecycleState::Installed;
                            managed.process = None;
                            managed.is_active = false;
                            managed.error_message = None;
                            managed.shutdown_diagnostics = Some(ShutdownDiagnostics {
                                main_pid: Some(active_proc.pid),
                                remaining_process_count: 0,
                                remaining_pids: Vec::new(),
                                shutdown_stage: "completed".to_string(),
                                graceful_result: "already_exited".to_string(),
                                force_result: None,
                                failure_reason: None,
                                main_alive: false,
                                force_authorized: original_ownership.can_terminate(),
                                window_closed: true,
                            });
                            managed.last_state_change_ms = now_ms;
                        }
                        if let Ok(mut tracker) = self.unobserved_tracker.write() {
                            tracker.remove(&id);
                        }
                        if let Ok(mut active) = self.active_provider.write() {
                            if *active == Some(id) {
                                *active = None;
                            }
                        }
                        return apps.get(&id).cloned().ok_or_else(|| {
                            RuntimeError::ProviderNotFound(format!(
                                "Provider {} not found",
                                id.as_str()
                            ))
                        });
                    } else {
                        // Companion processes are still alive! Adopt companion process to proceed with termination
                        let companion_pid = fleet_alive[0];
                        active_proc = ProcessIdentity {
                            pid: companion_pid,
                            process_name: format!("{}-companion", def.id.as_str()),
                            start_time_ms: Some(now_ms),
                            start_time_ticks: None,
                            executable_path: active_proc.executable_path.clone(),
                            ownership: original_ownership,
                        };
                        if let Ok(mut apps) = self.managed_apps.write() {
                            if let Some(managed) = apps.get_mut(&id) {
                                managed.process = Some(active_proc.clone());
                            }
                        }
                    }
                }
            }
            Err(e) => {
                let err_msg = e.to_string();
                if err_msg.contains("PID reuse detected") || err_msg.contains("helper process") {
                    // Check if provider main process is running under another PID before clearing!
                    let mut found_main = false;
                    if let Ok(Some(mut main_proc)) = self.runtime.find_running_process(def) {
                        if main_proc.pid != active_proc.pid {
                            if let Ok(true) = self.runtime.validate_process(&main_proc, def) {
                                if original_ownership.is_managed() {
                                    main_proc.ownership = original_ownership;
                                }
                                active_proc = main_proc;
                                found_main = true;
                                if let Ok(mut apps) = self.managed_apps.write() {
                                    if let Some(managed) = apps.get_mut(&id) {
                                        managed.process = Some(active_proc.clone());
                                    }
                                }
                            }
                        }
                    }

                    if !found_main {
                        if err_msg.contains("PID reuse detected") {
                            // Revoke persisted authorization since process identity changed
                            if let Ok(mut auth_map) = self.authorized_pre_existing.write() {
                                if auth_map.remove(&def.id).is_some() {
                                    save_persisted_authorizations(&auth_map);
                                }
                            }

                            // Check if companion fleet processes remain alive before declaring clean exit
                            let fleet = self
                                .runtime
                                .find_process_fleet(active_proc.pid, active_proc.start_time_ticks)
                                .unwrap_or_default();
                            let fleet_alive: Vec<u32> = fleet
                                .into_iter()
                                .filter(|&p| {
                                    self.runtime
                                        .is_process_running(&ProcessIdentity::new(
                                            p,
                                            String::new(),
                                            None,
                                            ProcessOwnership::StartedByAIHub,
                                        ))
                                        .unwrap_or(true)
                                })
                                .collect();

                            if !fleet_alive.is_empty() {
                                // Companion processes are still alive! Adopt companion process to proceed with termination
                                let companion_pid = fleet_alive[0];
                                active_proc = ProcessIdentity {
                                    pid: companion_pid,
                                    process_name: format!("{}-companion", def.id.as_str()),
                                    start_time_ms: Some(now_ms),
                                    start_time_ticks: None,
                                    executable_path: active_proc.executable_path.clone(),
                                    ownership: original_ownership,
                                };
                                if let Ok(mut apps) = self.managed_apps.write() {
                                    if let Some(managed) = apps.get_mut(&id) {
                                        managed.process = Some(active_proc.clone());
                                    }
                                }
                            } else {
                                // Original process exited and PID was recycled by Windows: reconcile cleanly to Installed
                                let mut apps = self.managed_apps.write().map_err(|err| {
                                    RuntimeError::Internal(format!(
                                        "Failed to acquire write lock on managed apps: {err}"
                                    ))
                                })?;
                                if let Some(managed) = apps.get_mut(&id) {
                                    managed.lifecycle_state = ApplicationLifecycleState::Installed;
                                    managed.process = None;
                                    managed.is_active = false;
                                    managed.error_message = None;
                                    managed.shutdown_diagnostics = Some(ShutdownDiagnostics {
                                        main_pid: Some(active_proc.pid),
                                        remaining_process_count: 0,
                                        remaining_pids: Vec::new(),
                                        shutdown_stage: "completed".to_string(),
                                        graceful_result: "pid_recycled_exited".to_string(),
                                        force_result: None,
                                        failure_reason: None,
                                        main_alive: false,
                                        force_authorized: false,
                                        window_closed: true,
                                    });
                                    managed.last_state_change_ms = now_ms;
                                }
                                if let Ok(mut tracker) = self.unobserved_tracker.write() {
                                    tracker.remove(&id);
                                }
                                if let Ok(mut active) = self.active_provider.write() {
                                    if *active == Some(id) {
                                        *active = None;
                                    }
                                }
                                return apps.get(&id).cloned().ok_or_else(|| {
                                    RuntimeError::ProviderNotFound(format!(
                                        "Provider {} not found",
                                        id.as_str()
                                    ))
                                });
                            }
                        } else {
                            // Helper process tracked but no main process running
                            let mut apps = self.managed_apps.write().map_err(|err| {
                                RuntimeError::Internal(format!(
                                    "Failed to acquire write lock on managed apps: {err}"
                                ))
                            })?;
                            if let Some(managed) = apps.get_mut(&id) {
                                managed.lifecycle_state = ApplicationLifecycleState::Error;
                                managed.error_message = Some(err_msg);
                                managed.last_state_change_ms = now_ms;
                            }
                            return Err(e);
                        }
                    }
                } else {
                    // Process verification failed (e.g. image mismatch)
                    if let Ok(mut auth_map) = self.authorized_pre_existing.write() {
                        if auth_map.remove(&def.id).is_some() {
                            save_persisted_authorizations(&auth_map);
                        }
                    }
                    let mut apps = self.managed_apps.write().map_err(|err| {
                        RuntimeError::Internal(format!(
                            "Failed to acquire write lock on managed apps: {err}"
                        ))
                    })?;
                    if let Some(managed) = apps.get_mut(&id) {
                        managed.lifecycle_state = ApplicationLifecycleState::Error;
                        managed.error_message = Some(err_msg);
                        managed.last_state_change_ms = now_ms;
                    }
                    return Err(e);
                }
            }
        }

        // 3. Send termination request with mandatory controlled force escalation contract
        let allow_force = true;
        match self
            .runtime
            .stop_process(&active_proc, timeout_secs, allow_force)
        {
            Ok(graceful_clean) => {
                // Verify actual exit confirmation before clearing managed record
                let start_verify = Instant::now();
                let verify_timeout = Duration::from_millis(3000);
                let mut verified_dead = false;
                let mut remaining_main = None;
                let mut remaining_fleet_alive: Vec<u32> = Vec::new();

                while start_verify.elapsed() < verify_timeout {
                    verified_dead = match self.runtime.is_process_running(&active_proc) {
                        Ok(running) => !running,
                        Err(_) => true,
                    };

                    remaining_main = self.runtime.find_running_process(def).unwrap_or(None);

                    remaining_fleet_alive.clear();
                    if let Ok(inv) = self.runtime.capture_process_inventory(&active_proc, def) {
                        for item in inv {
                            if item.pid != active_proc.pid
                                && self
                                    .runtime
                                    .is_process_running(&ProcessIdentity::new(
                                        item.pid,
                                        String::new(),
                                        None,
                                        ProcessOwnership::StartedByAIHub,
                                    ))
                                    .unwrap_or(false)
                                && !remaining_fleet_alive.contains(&item.pid)
                            {
                                remaining_fleet_alive.push(item.pid);
                            }
                        }
                    } else {
                        let remaining_fleet = self
                            .runtime
                            .find_process_fleet(active_proc.pid, active_proc.start_time_ticks)
                            .unwrap_or_default();
                        for p in remaining_fleet {
                            if self
                                .runtime
                                .is_process_running(&ProcessIdentity::new(
                                    p,
                                    String::new(),
                                    None,
                                    ProcessOwnership::StartedByAIHub,
                                ))
                                .unwrap_or(true)
                                && !remaining_fleet_alive.contains(&p)
                            {
                                remaining_fleet_alive.push(p);
                            }
                        }
                    }

                    if verified_dead && remaining_main.is_none() && remaining_fleet_alive.is_empty()
                    {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }

                if !verified_dead || remaining_main.is_some() || !remaining_fleet_alive.is_empty() {
                    let alive_proc = remaining_main.clone().unwrap_or(active_proc);
                    let mut remaining_pids = remaining_fleet_alive;
                    if !remaining_pids.contains(&alive_proc.pid) {
                        remaining_pids.push(alive_proc.pid);
                    }
                    let count = remaining_pids.len();

                    let is_win_vis = self.runtime.is_window_visible(alive_proc.pid);
                    let mut apps = self.managed_apps.write().map_err(|e| {
                        RuntimeError::Internal(format!(
                            "Failed to acquire write lock on managed apps: {e}"
                        ))
                    })?;
                    if let Some(managed) = apps.get_mut(&id) {
                        managed.lifecycle_state = ApplicationLifecycleState::Error;
                        managed.process = Some(alive_proc.clone());
                        managed.error_message = Some(format!(
                            "Application {} PID {} remains running after termination request ({} process(es) alive: {:?})",
                            def.id.as_str(),
                            alive_proc.pid,
                            count,
                            remaining_pids
                        ));
                        managed.shutdown_diagnostics = Some(ShutdownDiagnostics {
                            main_pid: Some(alive_proc.pid),
                            remaining_process_count: count,
                            remaining_pids: remaining_pids.clone(),
                            shutdown_stage: "incomplete".to_string(),
                            graceful_result: "timed_out".to_string(),
                            force_result: if allow_force {
                                Some("incomplete".to_string())
                            } else {
                                Some("unauthorized".to_string())
                            },
                            failure_reason: Some(format!(
                                "Remaining processes: {:?}",
                                remaining_pids
                            )),
                            main_alive: !verified_dead || remaining_main.is_some(),
                            force_authorized: alive_proc.ownership.can_terminate(),
                            window_closed: !is_win_vis,
                        });
                        managed.last_state_change_ms = SystemTime::now()
                            .duration_since(UNIX_EPOCH)
                            .map(|d| d.as_millis() as u64)
                            .unwrap_or(0);
                    }
                    return Err(RuntimeError::ShutdownFailed(format!(
                        "Application {} PID {} remains running after termination request",
                        def.id.as_str(),
                        alive_proc.pid
                    )));
                }

                let mut apps = self.managed_apps.write().map_err(|e| {
                    RuntimeError::Internal(format!(
                        "Failed to acquire write lock on managed apps: {e}"
                    ))
                })?;

                let managed = apps.get_mut(&id).ok_or_else(|| {
                    RuntimeError::ProviderNotFound(format!("Provider {} not found", id.as_str()))
                })?;

                managed.lifecycle_state = ApplicationLifecycleState::Installed;
                managed.process = None;
                managed.is_active = false;
                managed.error_message = None;
                managed.shutdown_diagnostics = Some(ShutdownDiagnostics {
                    main_pid: Some(active_proc.pid),
                    remaining_process_count: 0,
                    remaining_pids: Vec::new(),
                    shutdown_stage: "completed".to_string(),
                    graceful_result: if force_requested {
                        "bypassed".to_string()
                    } else if graceful_clean {
                        "succeeded".to_string()
                    } else {
                        "timed_out".to_string()
                    },
                    force_result: if !graceful_clean || force_requested {
                        Some("succeeded".to_string())
                    } else {
                        None
                    },
                    failure_reason: None,
                    main_alive: false,
                    force_authorized: original_ownership.can_terminate(),
                    window_closed: true,
                });
                managed.last_state_change_ms = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0);

                if let Ok(mut tracker) = self.unobserved_tracker.write() {
                    tracker.remove(&id);
                }

                if let Ok(mut active) = self.active_provider.write() {
                    if *active == Some(id) {
                        *active = None;
                    }
                }

                Ok(managed.clone())
            }
            Err(err) => {
                let remaining_main = self.runtime.find_running_process(def).unwrap_or(None);
                let alive_proc = if let Some(mut rm) = remaining_main {
                    if original_ownership.is_managed() {
                        rm.ownership = original_ownership;
                    }
                    rm
                } else {
                    active_proc
                };
                let fleet = self
                    .runtime
                    .find_process_fleet(alive_proc.pid, alive_proc.start_time_ticks)
                    .unwrap_or_default();
                let mut remaining_pids = fleet;
                if !remaining_pids.contains(&alive_proc.pid) {
                    remaining_pids.push(alive_proc.pid);
                }

                let is_win_vis = self.runtime.is_window_visible(alive_proc.pid);
                let mut apps = self.managed_apps.write().map_err(|e| {
                    RuntimeError::Internal(format!(
                        "Failed to acquire write lock on managed apps: {e}"
                    ))
                })?;

                if let Some(managed) = apps.get_mut(&id) {
                    managed.lifecycle_state = ApplicationLifecycleState::Error;
                    managed.process = Some(alive_proc);
                    managed.error_message = Some(err.to_string());
                    managed.shutdown_diagnostics = Some(ShutdownDiagnostics {
                        main_pid: Some(managed.process.as_ref().map(|p| p.pid).unwrap_or(0)),
                        remaining_process_count: remaining_pids.len(),
                        remaining_pids,
                        shutdown_stage: "incomplete".to_string(),
                        graceful_result: "timed_out".to_string(),
                        force_result: if allow_force {
                            Some("failed".to_string())
                        } else {
                            Some("unauthorized".to_string())
                        },
                        failure_reason: Some(err.to_string()),
                        main_alive: true,
                        force_authorized: original_ownership.can_terminate(),
                        window_closed: !is_win_vis,
                    });
                    managed.last_state_change_ms = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map(|d| d.as_millis() as u64)
                        .unwrap_or(0);
                }

                Err(err)
            }
        }
    }

    pub fn reconcile_provider_states(
        &self,
    ) -> Result<HashMap<ProviderId, ManagedApplication>, RuntimeError> {
        let providers = self.registry.list();
        let mut apps = self.managed_apps.write().map_err(|e| {
            RuntimeError::Internal(format!("Failed to acquire write lock on managed apps: {e}"))
        })?;

        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);

        for p in &providers {
            if let Some(managed) = apps.get_mut(&p.id) {
                // If this provider is currently switching, do not disrupt it
                if managed.lifecycle_state == ApplicationLifecycleState::Switching {
                    continue;
                }

                self.reconcile_managed_process_state(managed, p, now_ms);
            }
        }

        Ok(apps.clone())
    }

    pub fn get_system_resources(&self) -> Result<ResourceSnapshot, RuntimeError> {
        let mut snapshot = self.runtime.get_system_resources()?;

        if let Ok(apps) = self.managed_apps.read() {
            let running_count = apps
                .values()
                .filter(|a| a.lifecycle_state == ApplicationLifecycleState::Running)
                .count();

            if running_count > 0 {
                let diag = match snapshot.diagnostics {
                    Some(d) => format!("{d} ({running_count} provider(s) active)"),
                    None => format!("{running_count} provider(s) active"),
                };
                snapshot.diagnostics = Some(diag);
            }
        }

        Ok(snapshot)
    }

    fn set_target_installed_or_error(
        &self,
        id: ProviderId,
        error: Option<String>,
    ) -> Result<(), RuntimeError> {
        let mut apps = self.managed_apps.write().map_err(|e| {
            RuntimeError::Internal(format!("Failed to acquire write lock on managed apps: {e}"))
        })?;
        if let Some(target) = apps.get_mut(&id) {
            target.lifecycle_state = if error.is_some() {
                ApplicationLifecycleState::Error
            } else {
                ApplicationLifecycleState::Installed
            };
            target.error_message = error;
            target.last_state_change_ms = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
        }
        Ok(())
    }

    pub fn switch_provider(&self, id: ProviderId) -> Result<ManagedApplication, RuntimeError> {
        let def = self.registry.get(id)?;

        // Enforce concurrency guard against simultaneous or overlapping switch requests
        if self
            .is_switching
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err(RuntimeError::OperationInProgress(
                "Another provider switch is already in progress".to_string(),
            ));
        }

        struct SwitchingGuard<'a>(&'a AtomicBool);
        impl<'a> Drop for SwitchingGuard<'a> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::SeqCst);
            }
        }
        let _guard = SwitchingGuard(&self.is_switching);

        let settings = self.get_runtime_settings();

        // 1. Check if target is already running
        let is_target_already_running = {
            let apps = self.managed_apps.read().map_err(|e| {
                RuntimeError::Internal(format!("Failed to acquire read lock on managed apps: {e}"))
            })?;
            apps.get(&id)
                .map(|t| {
                    t.lifecycle_state == ApplicationLifecycleState::Running && t.process.is_some()
                })
                .unwrap_or(false)
        };

        // 2. Target installation and eligibility verification
        // Target must be installed before we even consider stopping any running application!
        let is_installed = match self.runtime.detect_application(def) {
            Ok(Some(_)) => true,
            Ok(None) => false,
            Err(RuntimeError::AmbiguousMatch(msg)) => {
                return Err(RuntimeError::AmbiguousMatch(msg))
            }
            Err(e) => return Err(e),
        };

        if !is_installed {
            return Err(RuntimeError::ApplicationNotInstalled(format!(
                "Cannot switch to {}: target application is not installed on this system",
                def.name
            )));
        }

        // 3. Identify running applications that require shutdown
        // In Resource Saver mode, we must stop other running managed applications.
        // If Resource Saver mode is disabled, multiple applications may run concurrently.
        let providers_to_stop: Vec<ProviderId> = if settings.resource_saver_mode {
            let apps = self.managed_apps.read().map_err(|e| {
                RuntimeError::Internal(format!("Failed to acquire read lock on managed apps: {e}"))
            })?;
            apps.iter()
                .filter(|(&pid, app)| {
                    pid != id
                        && (app.lifecycle_state == ApplicationLifecycleState::Running
                            || app.lifecycle_state == ApplicationLifecycleState::Starting
                            || app.lifecycle_state == ApplicationLifecycleState::Stopping
                            || (app.lifecycle_state == ApplicationLifecycleState::Error
                                && app.process.is_some()))
                })
                .map(|(&pid, _)| pid)
                .collect()
        } else {
            Vec::new()
        };

        // If target is already running:
        if is_target_already_running {
            // Under Resource Saver mode, stop any other running providers
            for old_id in providers_to_stop {
                self.stop_provider_internal(old_id, settings.allow_force_termination)
                    .map_err(|e| {
                        RuntimeError::SwitchFailed(format!(
                            "Failed to stop previous provider {}: {e}",
                            old_id.as_str()
                        ))
                    })?;
            }

            self.set_active_provider(id)?;
            let apps = self
                .managed_apps
                .read()
                .map_err(|e| RuntimeError::Internal(format!("Failed to acquire read lock: {e}")))?;
            return apps.get(&id).cloned().ok_or_else(|| {
                RuntimeError::ProviderNotFound(format!("Provider {} not found", id.as_str()))
            });
        }

        // 4. Mark target state as Switching to show transition in progress
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);

        {
            let mut apps = self.managed_apps.write().map_err(|e| {
                RuntimeError::Internal(format!("Failed to acquire write lock on managed apps: {e}"))
            })?;
            if let Some(target) = apps.get_mut(&id) {
                target.lifecycle_state = ApplicationLifecycleState::Switching;
                target.last_state_change_ms = now_ms;
                target.error_message = None;
            }
        }

        // 5. Gracefully stop each running provider and verify its termination
        for old_id in providers_to_stop {
            match self.stop_provider_internal(old_id, settings.allow_force_termination) {
                Ok(stopped_app) => {
                    // Double-check verification: process must be None and state must be Installed
                    if stopped_app.process.is_some()
                        || stopped_app.lifecycle_state != ApplicationLifecycleState::Installed
                    {
                        let _ = self.set_target_installed_or_error(id, None);
                        return Err(RuntimeError::SwitchFailed(format!(
                            "Failed to verify shutdown of previous provider {}",
                            old_id.as_str()
                        )));
                    }
                }
                Err(err) => {
                    // Abort switch! Old provider refused to shut down or timed out.
                    // Target must NOT be launched and should revert to Installed.
                    let _ = self.set_target_installed_or_error(id, None);
                    return Err(RuntimeError::SwitchFailed(format!(
                        "Switch aborted: previous provider {} failed to stop: {err}",
                        old_id.as_str()
                    )));
                }
            }
        }

        // 6. Launch the target provider only after previous provider has verified stopped
        match self.launch_provider_internal(id) {
            Ok(_launch_result) => {
                let apps = self.managed_apps.read().map_err(|e| {
                    RuntimeError::Internal(format!(
                        "Failed to acquire read lock on managed apps: {e}"
                    ))
                })?;
                let target_app = apps.get(&id).cloned().ok_or_else(|| {
                    RuntimeError::ProviderNotFound(format!("Provider {} not found", id.as_str()))
                })?;
                Ok(target_app)
            }
            Err(err) => {
                // Target failed to launch after old provider stopped.
                // Accurately reflect that target is in Error state, and return SwitchFailed.
                Err(RuntimeError::SwitchFailed(format!(
                    "Previous application stopped, but target provider {} failed to launch: {err}",
                    id.as_str()
                )))
            }
        }
    }
}
