import { useState } from 'react';
import { useUI } from '../../providers/UIProvider';
import { PROVIDERS, getProviderInitial } from '../../types';
import type { ProviderId } from '../../services/gateway';
import {
  Sparkles,
  Play,
  Square,
  ShieldCheck,
  Cpu,
  AlertCircle,
  RefreshCw,
  Layers,
  CheckCircle2,
  XCircle,
  Info,
  ArrowRightLeft,
  Download,
} from 'lucide-react';
import './GatewayDashboard.css';

export function GatewayDashboard() {
  const {
    selectedProvider,
    setSelectedProvider,
    managedApps,
    runtimeSettings,
    discoverySnapshot,
    systemResources,
    isScanning,
    isInstalling,
    installingProviderId,
    lastInstallOutcome,
    clearInstallOutcome,
    isLaunching,
    launchingProviderId,
    isStopping,
    shutdownProgress,
    isSwitching,
    switchingTargetId,
    switchError,
    clearSwitchError,
    lastLaunchResult,
    scanApplications,
    installProvider,
    launchProvider,
    stopProvider,
    forceStopProvider,
    authorizeManagedProvider,
    revokeManagedProvider,
    switchProvider,
    updateSettings,
  } = useUI();

  const providerMeta = PROVIDERS.find((p) => p.id === selectedProvider) || PROVIDERS[0];
  const appState = managedApps[selectedProvider];
  const discoveryResult = discoverySnapshot?.results.find((r) => r.provider_id === selectedProvider);
  const [actionError, setActionError] = useState<string | null>(null);
  const [pendingSwitchProviderId, setPendingSwitchProviderId] = useState<ProviderId | null>(null);
  const [confirmingAuth, setConfirmingAuth] = useState(false);

  // Compute active running providers (including starting, stopping, and uncooperative processes that failed shutdown)
  const runningProviders = PROVIDERS.filter((p) => {
    const a = managedApps[p.id];
    return (
      a?.lifecycle_state === 'running' ||
      a?.lifecycle_state === 'starting' ||
      a?.lifecycle_state === 'stopping' ||
      (a?.lifecycle_state === 'error' && a?.process != null)
    );
  });
  const otherRunningProviders = runningProviders.filter((p) => p.id !== selectedProvider);
  const isAnyStopping = Object.values(isStopping).some(Boolean);
  const isBusy = isLaunching || isSwitching || isInstalling || isAnyStopping || isScanning;

  const handleLaunch = async () => {
    setActionError(null);
    clearSwitchError();

    // In Enforced Resource Saver mode, if another provider is running, route through switch flow
    if (runtimeSettings.resource_saver_mode && otherRunningProviders.length > 0) {
      handleSwitchRequest(selectedProvider);
      return;
    }

    try {
      await launchProvider(selectedProvider);
    } catch (err: unknown) {
      setActionError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleCardLaunch = async (e: React.MouseEvent, providerId: ProviderId) => {
    e.stopPropagation();
    setSelectedProvider(providerId);
    setActionError(null);
    clearSwitchError();

    // In Enforced Resource Saver mode, if another provider is running, route through switch flow
    const otherRunning = runningProviders.filter((p) => p.id !== providerId);
    if (runtimeSettings.resource_saver_mode && otherRunning.length > 0) {
      handleSwitchRequest(providerId);
      return;
    }

    try {
      await launchProvider(providerId);
    } catch (err: unknown) {
      setActionError(err instanceof Error ? err.message : String(err));
    }
  };

  const runInstallForProvider = async (providerId: ProviderId) => {
    setActionError(null);
    clearSwitchError();
    clearInstallOutcome();

    try {
      const outcome = await installProvider(providerId, true);
      if (outcome.status === 'Failed' || outcome.status === 'SkippedByUser') {
        setActionError(outcome.message);
      }
    } catch (err: unknown) {
      setActionError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleInstall = async () => {
    await runInstallForProvider(selectedProvider);
  };

  const handleCardInstall = async (e: React.MouseEvent, providerId: ProviderId) => {
    e.stopPropagation();
    setSelectedProvider(providerId);
    await runInstallForProvider(providerId);
  };

  const handleSwitchRequest = (targetId: ProviderId) => {
    setActionError(null);
    clearSwitchError();
    const otherRunning = runningProviders.filter((p) => p.id !== targetId);
    if (
      runtimeSettings.confirm_before_switching &&
      runtimeSettings.resource_saver_mode &&
      otherRunning.length > 0
    ) {
      setPendingSwitchProviderId(targetId);
    } else {
      executeSwitch(targetId);
    }
  };

  const executeSwitch = async (targetId: ProviderId) => {
    setPendingSwitchProviderId(null);
    setActionError(null);
    clearSwitchError();
    try {
      await switchProvider(targetId);
    } catch (err: unknown) {
      setActionError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleToggleResourceSaver = async () => {
    setActionError(null);
    try {
      await updateSettings({
        ...runtimeSettings,
        resource_saver_mode: !runtimeSettings.resource_saver_mode,
      });
    } catch (err: unknown) {
      setActionError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleStop = async () => {
    setActionError(null);
    clearSwitchError();
    try {
      await stopProvider(selectedProvider);
    } catch (err: unknown) {
      setActionError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleCardStop = async (e: React.MouseEvent, providerId: ProviderId) => {
    e.stopPropagation();
    setActionError(null);
    clearSwitchError();
    try {
      await stopProvider(providerId);
    } catch (err: unknown) {
      setActionError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleForceStop = async () => {
    setActionError(null);
    clearSwitchError();
    try {
      await forceStopProvider(selectedProvider);
    } catch (err: unknown) {
      setActionError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleAuthorize = async () => {
    setActionError(null);
    clearSwitchError();
    try {
      await authorizeManagedProvider(selectedProvider);
    } catch (err: unknown) {
      setActionError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleRevoke = async () => {
    setActionError(null);
    clearSwitchError();
    try {
      await revokeManagedProvider(selectedProvider);
    } catch (err: unknown) {
      setActionError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleScan = async () => {
    setActionError(null);
    clearSwitchError();
    await scanApplications();
  };

  const isConfirmed = discoveryResult?.status === 'confirmed';
  const isRunning =
    appState?.lifecycle_state === 'running' ||
    appState?.lifecycle_state === 'starting' ||
    appState?.lifecycle_state === 'stopping' ||
    (appState?.lifecycle_state === 'error' && appState?.process != null);
  const isWindowClosed = isRunning && Boolean(appState?.shutdown_diagnostics?.window_closed);
  const isShutdownIncomplete = appState?.lifecycle_state === 'error' || appState?.shutdown_diagnostics?.shutdown_stage === 'incomplete';
  const isApplicationStopped = !isRunning && (appState?.lifecycle_state === 'installed' || appState?.shutdown_diagnostics?.shutdown_stage === 'completed');
  const isInstalled = appState?.lifecycle_state === 'installed' || isConfirmed || isRunning;
  const displayError = actionError || switchError || (appState?.lifecycle_state === 'error' ? appState.error_message : null);

  return (
    <div className="gateway-dashboard">
      {/* Top Header */}
      <header className="gateway-header">
        <div className="header-provider-badge" style={{ backgroundColor: providerMeta.color }}>
          <Sparkles size={16} />
        </div>
        <div className="header-info">
          <div className="header-title-row">
            <h1 className="header-provider-name">{providerMeta.name}</h1>
            <span className="vendor-tag">{providerMeta.description}</span>
            {discoveryResult?.version && (
              <span className="vendor-tag" title={`Package version: ${discoveryResult.version}`}>
                v{discoveryResult.version}
              </span>
            )}
          </div>
          <div className="header-status-row">
            {discoveryResult?.status === 'confirmed' ? (
              <span className="status-pill installed">
                <span className="status-indicator-dot" />
                {discoveryResult?.source === 'windows_app'
                  ? 'Detected (Windows)'
                  : discoveryResult?.source === 'snap'
                  ? 'Detected (Snap)'
                  : discoveryResult?.source === 'desktop_entry'
                  ? 'Detected (Desktop App)'
                  : discoveryResult?.source === 'app_image'
                  ? 'Detected (AppImage)'
                  : 'Detected'}
              </span>
            ) : discoveryResult?.status === 'ambiguous' ? (
              <span className="status-pill ambiguous" title={discoveryResult.details || undefined}>
                <span className="status-indicator-dot" />
                Needs Review
              </span>
            ) : discoveryResult?.status === 'unavailable' ? (
              <span className="status-pill unavailable" title="Snap tooling unavailable">
                <span className="status-indicator-dot" />
                {discoverySnapshot?.platform === 'windows' ? 'Unavailable' : 'Snap Unavailable'}
              </span>
            ) : (
              <span className="status-pill not_installed">
                <span className="status-indicator-dot" />
                Not Installed
              </span>
            )}

            {isRunning && (
              <span
                className={`status-pill ${
                  isShutdownIncomplete
                    ? 'ambiguous'
                    : isWindowClosed
                    ? 'ambiguous'
                    : appState?.lifecycle_state === 'starting' || appState?.lifecycle_state === 'stopping'
                    ? 'ambiguous'
                    : 'running'
                }`}
              >
                <span className="status-indicator-dot" />
                {isStopping[selectedProvider]
                  ? (shutdownProgress[selectedProvider] || 'Stopping…')
                  : isShutdownIncomplete
                  ? 'Shutdown Incomplete'
                  : isWindowClosed
                  ? 'Window Closed (Processes Active)'
                  : appState?.lifecycle_state === 'starting'
                  ? 'Starting'
                  : 'Running'}
              </span>
            )}

            {isApplicationStopped && appState?.shutdown_diagnostics?.shutdown_stage === 'completed' && (
              <span className="status-pill installed">
                <span className="status-indicator-dot" />
                Application Stopped
              </span>
            )}

            <button
              type="button"
              className={`resource-saver-pill toggleable ${runtimeSettings.resource_saver_mode ? 'enforced' : 'advisory'}`}
              onClick={handleToggleResourceSaver}
              title={
                runtimeSettings.resource_saver_mode
                  ? 'Resource Saver Mode: Single-Instance Enforced. Click to set Advisory Only.'
                  : 'Resource Saver Mode: Advisory Only. Click to enforce Single-Instance.'
              }
            >
              <ShieldCheck size={13} />
              <span>
                {runtimeSettings.resource_saver_mode
                  ? 'Resource Saver: Enforced'
                  : 'Resource Saver: Advisory Only'}
              </span>
            </button>
          </div>
        </div>

        <div className="header-actions">
          <button
            className="refresh-btn"
            onClick={handleScan}
            disabled={isScanning || isBusy}
            title={discoverySnapshot ? `Scanned ${discoverySnapshot.total_packages_scanned} packages` : 'Scan installed applications'}
          >
            <RefreshCw size={15} className={isScanning ? 'spinning' : ''} />
            <span>{isScanning ? 'Scanning…' : 'Scan System'}</span>
          </button>
        </div>
      </header>

      {/* Main Content Area */}
      <div className="gateway-content">
        {/* Error notification banner if any action failed */}
        {displayError && (
          <div className="gateway-alert-banner">
            <AlertCircle size={18} />
            <div className="alert-content">
              <strong>Application Lifecycle Notice</strong>
              <p>{displayError}</p>
            </div>
            <button
              className="alert-close"
              onClick={() => {
                setActionError(null);
                clearSwitchError();
              }}
            >
              ×
            </button>
          </div>
        )}

        {/* Switching In-Flight Banner */}
        {isSwitching && (
          <div className="gateway-switching-banner">
            <RefreshCw size={16} className="spinning" />
            <div>
              <strong>Switching Applications…</strong>
              <p>
                {switchingTargetId
                  ? `Gracefully closing active provider and launching ${PROVIDERS.find((p) => p.id === switchingTargetId)?.name || switchingTargetId} to protect system memory.`
                  : 'Coordinating safe process switch and resource conservation.'}
              </p>
            </div>
          </div>
        )}

        {/* Primary Control Card */}
        <section className="control-hero-card">
          <div className="hero-glow" style={{ background: `radial-gradient(circle, ${providerMeta.color}18 0%, transparent 70%)` }} />
          
          <div className="hero-content">
            <div className="hero-meta">
              <span className="hero-category">Managed AI Desktop Application</span>
              <h2 className="hero-title">{providerMeta.name} Control Center</h2>
              <p className="hero-description">
                AI-Hub coordinates external application launching, safe process tracking, and single-instance resource saving without requiring in-app browser overhead.
              </p>
            </div>

            <div className="hero-actions">
              {isInstalled ? (
                <>
                  <div className="discovery-meta-row">
                    <span className="discovery-meta-badge">
                      Package: <strong>{discoveryResult?.matched_package || providerMeta.id}</strong>
                    </span>
                    {discoveryResult?.version && (
                      <span className="discovery-meta-badge">
                        Version: <strong>{discoveryResult.version}</strong>
                      </span>
                    )}
                    <span className="discovery-meta-badge">
                      Source: <strong>{
                        discoveryResult?.source === 'windows_app'
                          ? 'Windows App'
                          : discoveryResult?.source === 'desktop_entry'
                          ? 'Desktop App'
                          : discoveryResult?.source === 'app_image'
                          ? 'AppImage'
                          : discoveryResult?.source || 'Native Application'
                      }</strong>
                    </span>
                  </div>
                  <div style={{ display: 'flex', gap: '10px', marginTop: '12px' }}>
                    {!isRunning && runtimeSettings.resource_saver_mode && otherRunningProviders.length > 0 ? (
                      <button
                        className="launch-btn switch-primary"
                        onClick={() => handleSwitchRequest(selectedProvider)}
                        disabled={isBusy || !isInstalled || discoveryResult?.status === 'ambiguous'}
                      >
                        {isSwitching && switchingTargetId === selectedProvider ? (
                          <>
                            <RefreshCw size={15} className="spinning" />
                            <span>Switching to {providerMeta.name}…</span>
                          </>
                        ) : (
                          <>
                            <ArrowRightLeft size={16} />
                            <span>Switch to {providerMeta.name}</span>
                          </>
                        )}
                      </button>
                    ) : (
                      <button
                        className="launch-btn primary"
                        onClick={handleLaunch}
                        disabled={isBusy || !isInstalled || discoveryResult?.status === 'ambiguous'}
                        style={{ backgroundColor: providerMeta.color }}
                      >
                        {isLaunching && launchingProviderId === selectedProvider ? (
                          <>
                            <RefreshCw size={15} className="spinning" />
                            <span>Launching {providerMeta.name}…</span>
                          </>
                        ) : (
                          <>
                            <Play size={16} fill="currentColor" />
                            <span>
                              {isRunning
                                ? `Launch Again (PID: ${appState?.process?.pid ?? 'Active'})`
                                : `Launch ${providerMeta.name}`}
                            </span>
                          </>
                        )}
                      </button>
                    )}
                    <button
                      className="stop-btn secondary"
                      onClick={handleStop}
                      disabled={!isRunning || isBusy}
                    >
                      {isStopping[selectedProvider] ? (
                        <>
                          <RefreshCw size={15} className="spinning" />
                          <span>{shutdownProgress[selectedProvider] || 'Stopping…'}</span>
                        </>
                      ) : (
                        <>
                          <Square size={15} />
                          <span>Stop Process</span>
                        </>
                      )}
                    </button>
                    {appState?.lifecycle_state === 'error' && isRunning && (
                      <button
                        className="stop-btn force-stop"
                        onClick={handleForceStop}
                        disabled={isBusy}
                        style={{ backgroundColor: '#e11d48', color: '#fff', marginLeft: '8px' }}
                        title="Controlled force termination of uncooperative application fleet"
                      >
                        <AlertCircle size={15} />
                        <span>Force Terminate</span>
                      </button>
                    )}
                  </div>

                  {isWindowClosed && (
                    <div
                      className="gateway-window-closed-banner"
                      style={{
                        marginTop: '12px',
                        padding: '10px 14px',
                        background: 'rgba(245, 158, 11, 0.1)',
                        border: '1px solid rgba(245, 158, 11, 0.3)',
                        borderRadius: '6px',
                        fontSize: '12px',
                        display: 'flex',
                        alignItems: 'center',
                        gap: '8px',
                      }}
                    >
                      <AlertCircle size={16} color="#f59e0b" />
                      <div>
                        <strong style={{ color: '#f59e0b' }}>Window Closed: </strong>
                        <span>Application GUI is closed, but background processes remain active in Windows Task Manager. Use Stop Process or Force Terminate to release resources.</span>
                      </div>
                    </div>
                  )}

                  {isRunning && appState?.process && (
                    <div className="discovery-meta-row" style={{ marginTop: '8px' }}>
                      <span className="discovery-meta-badge">
                        PID: <strong>{appState.process.pid}</strong>
                      </span>
                      {appState.process.start_time_ticks != null && (
                        <span className="discovery-meta-badge">
                          Start Ticks: <strong>{appState.process.start_time_ticks}</strong>
                        </span>
                      )}
                      <span className="discovery-meta-badge">
                        Ownership:{' '}
                        <strong>
                          {appState.process.ownership === 'started_by_ai_hub'
                            ? 'AI-Hub Managed'
                            : appState.process.ownership === 'pre_existing_user_managed'
                            ? 'AI-Hub Authorized (Pre-Existing)'
                            : appState.process.ownership === 'discovered_unmanaged'
                            ? 'Pre-Existing (Unmanaged)'
                            : 'External'}
                        </strong>
                      </span>
                    </div>
                  )}

                  {isRunning && appState?.process?.ownership === 'discovered_unmanaged' && (
                    <div
                      className="gateway-authorization-banner"
                      style={{
                        marginTop: '12px',
                        padding: '12px',
                        background: 'rgba(234, 179, 8, 0.1)',
                        border: '1px solid rgba(234, 179, 8, 0.3)',
                        borderRadius: '6px',
                      }}
                    >
                      <div style={{ display: 'flex', alignItems: 'center', gap: '8px', marginBottom: '6px' }}>
                        <ShieldCheck size={16} color="#eab308" />
                        <strong style={{ color: '#eab308' }}>Pre-Existing Application Detected</strong>
                      </div>
                      <p style={{ margin: '0 0 8px 0', fontSize: '13px', color: 'var(--text-secondary)' }}>
                        This application was running before AI-Hub started. Detection alone does not grant termination permission. Authorize AI-Hub to manage and terminate this verified process when Stop or Resource Saver requires it.
                      </p>
                      {confirmingAuth ? (
                        <div style={{ marginTop: '8px', padding: '10px', background: 'rgba(0,0,0,0.2)', borderRadius: '4px' }}>
                          <p style={{ margin: '0 0 8px 0', fontSize: '12px', color: '#fef08a' }}>
                            <strong>Confirm Authorization:</strong> Enabling management authorizes AI-Hub to close and force-terminate verified processes for {providerMeta.name} (PID: {appState?.process?.pid}) when Stop or Resource Saver requires it.
                          </p>
                          <div style={{ display: 'flex', gap: '8px' }}>
                            <button
                              type="button"
                              className="authorize-confirm-btn"
                              onClick={async () => {
                                setConfirmingAuth(false);
                                await handleAuthorize();
                              }}
                              disabled={isBusy}
                              style={{
                                padding: '6px 14px',
                                background: '#22c55e',
                                color: '#000',
                                border: 'none',
                                borderRadius: '4px',
                                fontWeight: 600,
                                cursor: 'pointer',
                              }}
                            >
                              Confirm Authorization
                            </button>
                            <button
                              type="button"
                              className="authorize-cancel-btn"
                              onClick={() => setConfirmingAuth(false)}
                              disabled={isBusy}
                              style={{
                                padding: '6px 12px',
                                background: 'transparent',
                                color: 'var(--text-secondary)',
                                border: '1px solid var(--border-color)',
                                borderRadius: '4px',
                                cursor: 'pointer',
                              }}
                            >
                              Cancel
                            </button>
                          </div>
                        </div>
                      ) : (
                        <button
                          type="button"
                          className="authorize-btn"
                          onClick={() => setConfirmingAuth(true)}
                          disabled={isBusy}
                          style={{
                            padding: '6px 14px',
                            background: '#eab308',
                            color: '#000',
                            border: 'none',
                            borderRadius: '4px',
                            fontWeight: 600,
                            cursor: 'pointer',
                          }}
                        >
                          Authorize AI-Hub Management
                        </button>
                      )}
                    </div>
                  )}

                  {isRunning && appState?.process?.ownership === 'pre_existing_user_managed' && (
                    <div
                      className="gateway-authorization-banner"
                      style={{
                        marginTop: '12px',
                        padding: '8px 12px',
                        background: 'rgba(34, 197, 94, 0.1)',
                        border: '1px solid rgba(34, 197, 94, 0.3)',
                        borderRadius: '6px',
                        display: 'flex',
                        alignItems: 'center',
                        justifyContent: 'space-between',
                      }}
                    >
                      <div style={{ display: 'flex', alignItems: 'center', gap: '8px' }}>
                        <ShieldCheck size={16} color="#22c55e" />
                        <span style={{ fontSize: '13px', color: '#22c55e' }}>
                          Management Authorized by User (Pre-Existing Application)
                        </span>
                      </div>
                      <button
                        type="button"
                        onClick={handleRevoke}
                        disabled={isBusy}
                        style={{
                          padding: '4px 8px',
                          background: 'transparent',
                          color: 'var(--text-muted)',
                          border: '1px solid var(--border-color)',
                          borderRadius: '4px',
                          fontSize: '11px',
                          cursor: 'pointer',
                        }}
                      >
                        Revoke
                      </button>
                    </div>
                  )}

                  {appState?.shutdown_diagnostics && (
                    <div
                      className="shutdown-diagnostics-card"
                      style={{
                        marginTop: '12px',
                        padding: '10px 14px',
                        background: 'rgba(255, 255, 255, 0.03)',
                        border: '1px solid var(--border-color)',
                        borderRadius: '6px',
                        fontSize: '12px',
                      }}
                    >
                      <div style={{ fontWeight: 600, marginBottom: '6px', color: 'var(--text-primary)', display: 'flex', justifyContent: 'space-between' }}>
                        <span>Shutdown Diagnostics</span>
                        <span style={{ fontSize: '11px', color: appState.shutdown_diagnostics.shutdown_stage === 'completed' ? '#22c55e' : '#f59e0b' }}>
                          {appState.shutdown_diagnostics.shutdown_stage === 'completed'
                            ? 'Application Stopped'
                            : appState.shutdown_diagnostics.shutdown_stage === 'window_closed'
                            ? 'Window Closed'
                            : 'Shutdown Incomplete'}
                        </span>
                      </div>
                      <div style={{ display: 'grid', gridTemplateColumns: 'repeat(auto-fit, minmax(160px, 1fr))', gap: '6px', color: 'var(--text-secondary)' }}>
                        <div>Stage: <strong>{appState.shutdown_diagnostics.shutdown_stage}</strong></div>
                        <div>Graceful: <strong>{appState.shutdown_diagnostics.graceful_result}</strong></div>
                        <div>Force Result: <strong>{appState.shutdown_diagnostics.force_result ?? 'none'}</strong></div>
                        <div>
                          Force Authorized: <strong>{appState.shutdown_diagnostics.force_authorized ? 'Yes' : 'No'}</strong>
                        </div>
                        <div>
                          Main Process: <strong>{appState.shutdown_diagnostics.main_alive ? `Alive (PID: ${appState.shutdown_diagnostics.main_pid ?? 'unknown'})` : 'Terminated'}</strong>
                        </div>
                        <div>
                          Remaining: <strong>{appState.shutdown_diagnostics.remaining_process_count} process(es)</strong>
                          {appState.shutdown_diagnostics.remaining_pids.length > 0 && ` (${appState.shutdown_diagnostics.remaining_pids.join(', ')})`}
                        </div>
                      </div>
                      {appState.shutdown_diagnostics.failure_reason && (
                        <div style={{ marginTop: '6px', color: '#f43f5e' }}>
                          Reason: {appState.shutdown_diagnostics.failure_reason}
                        </div>
                      )}
                    </div>
                  )}

                  {lastLaunchResult && lastLaunchResult.provider_id === selectedProvider && (
                    <div className={`launch-feedback-banner ${lastLaunchResult.status}`}>
                      {lastLaunchResult.status === 'running' ? (
                        <CheckCircle2 size={16} />
                      ) : lastLaunchResult.status === 'already_running' ? (
                        <Info size={16} />
                      ) : (
                        <AlertCircle size={16} />
                      )}
                      <div>
                        <div className="launch-feedback-title">
                          {lastLaunchResult.status === 'running'
                            ? `Application Running (PID: ${lastLaunchResult.process?.pid})`
                            : lastLaunchResult.status === 'already_running'
                            ? `Application Already Running (PID: ${lastLaunchResult.process?.pid})`
                            : lastLaunchResult.status === 'launch_requested'
                            ? 'Launch Requested'
                            : `Launch ${lastLaunchResult.status}`}
                        </div>
                        {lastLaunchResult.details && (
                          <div className="launch-feedback-desc">{lastLaunchResult.details}</div>
                        )}
                      </div>
                    </div>
                  )}

                  <p className="milestone-notice">
                    ✓ Milestone 5.1 Active: Safe Provider Switching & Enforced-Mode Safety.
                  </p>
                </>
              ) : discoveryResult?.status === 'ambiguous' ? (
                <div className="not-installed-box">
                  <AlertCircle size={16} />
                  <span>
                    Ambiguous match found for {providerMeta.name}: {discoveryResult.matched_package}. {discoveryResult.details}
                  </span>
                </div>
              ) : (
                <>
                  <div className="not-installed-box">
                    <Info size={16} />
                    <span>
                      No native desktop application or Snap package detected for {providerMeta.name} on this system.
                    </span>
                  </div>
                  <div style={{ display: 'flex', gap: '10px', marginTop: '12px' }}>
                    <button
                      type="button"
                      className="launch-btn primary"
                      onClick={handleInstall}
                      disabled={isBusy}
                      data-testid={`install-primary-btn-${selectedProvider}`}
                      style={{ backgroundColor: providerMeta.color }}
                    >
                      {isInstalling && installingProviderId === selectedProvider ? (
                        <>
                          <RefreshCw size={15} className="spinning" />
                          <span>Installing {providerMeta.name}…</span>
                        </>
                      ) : (
                        <>
                          <Download size={16} />
                          <span>Install {providerMeta.name}</span>
                        </>
                      )}
                    </button>
                  </div>
                </>
              )}
              {lastInstallOutcome && lastInstallOutcome.provider_id === selectedProvider && (
                <div
                  className={`launch-feedback-banner ${
                    lastInstallOutcome.status === 'Success'
                      ? 'running'
                      : lastInstallOutcome.status === 'AlreadyInstalled'
                      ? 'already_running'
                      : 'rejected'
                  }`}
                  data-testid={`install-outcome-banner-${selectedProvider}`}
                >
                  {lastInstallOutcome.status === 'Success' ? (
                    <CheckCircle2 size={16} />
                  ) : lastInstallOutcome.status === 'AlreadyInstalled' ? (
                    <Info size={16} />
                  ) : (
                    <AlertCircle size={16} />
                  )}
                  <div>
                    <div className="launch-feedback-title">
                      {lastInstallOutcome.status === 'Success'
                        ? `Installed ${lastInstallOutcome.display_name}`
                        : lastInstallOutcome.status === 'AlreadyInstalled'
                        ? `${lastInstallOutcome.display_name} Already Installed`
                        : `Install ${lastInstallOutcome.status}`}
                    </div>
                    <div className="launch-feedback-desc">{lastInstallOutcome.message}</div>
                  </div>
                </div>
              )}
            </div>
          </div>
        </section>

        {/* Memory Pressure Advisory Banner */}
        {systemResources?.memory_pressure_warning && (
          <div className="gateway-resource-warning-banner">
            <AlertCircle size={18} />
            <div className="alert-content">
              <strong>Resource Saver Advisory</strong>
              <p>
                {systemResources.memory_pressure_message ||
                  'System memory pressure detected. Applications may run slower under heavy memory load.'}
              </p>
            </div>
          </div>
        )}

        {/* System Monitoring & Resource Guard Grid */}
        <section className="metrics-grid">
          <div className="metric-card">
            <div className="metric-icon">
              <Cpu size={18} />
            </div>
            <div className="metric-details">
              <span className="metric-label">System Memory (/proc/meminfo)</span>
              <span className="metric-value">
                {systemResources?.system_memory
                  ? `${systemResources.system_memory.used_percentage}% Used (${(systemResources.system_memory.available_bytes / (1024 * 1024 * 1024)).toFixed(1)} GB Free)`
                  : 'Monitoring active'}
              </span>
              <span className="metric-hint">
                {systemResources?.system_memory
                  ? `RAM: ${(systemResources.system_memory.used_bytes / (1024 * 1024 * 1024)).toFixed(1)} / ${(systemResources.system_memory.total_bytes / (1024 * 1024 * 1024)).toFixed(1)} GB • Swap: ${(systemResources.system_memory.swap_used_bytes / (1024 * 1024)).toFixed(0)} MB`
                  : 'Parsing /proc/meminfo'}
              </span>
            </div>
          </div>

          <div className="metric-card">
            <div className="metric-icon">
              <ShieldCheck size={18} />
            </div>
            <div className="metric-details">
              <span className="metric-label">Process Safety Policy</span>
              <span className="metric-value">Graceful ({runtimeSettings.graceful_shutdown_timeout_secs}s timeout)</span>
              <span className="metric-hint">Verified PID/UID before SIGTERM. Zero dangerous killall commands</span>
            </div>
          </div>

          <div className="metric-card">
            <div className="metric-icon">
              <Layers size={18} />
            </div>
            <div className="metric-details">
              <span className="metric-label">Tracked Processes</span>
              <span className="metric-value">
                {appState?.process
                  ? `PID: ${appState.process.pid}`
                  : `${systemResources?.tracked_processes_count ?? 0} active`}
              </span>
              <span className="metric-hint">
                {appState?.process
                  ? `Ticks: ${appState.process.start_time_ticks ?? 'verified'} • AI-Hub Managed`
                  : 'Real-time OS process monitoring'}
              </span>
            </div>
          </div>
        </section>

        {/* Application Catalog Fleet Matrix */}
        <section className="fleet-section">
          <div className="fleet-header">
            <h3>Provider Fleet Status</h3>
            <span className="fleet-subtitle">Real operating system discovery across Linux Snap & Desktop environments</span>
          </div>

          <div className="fleet-grid">
            {PROVIDERS.map((p) => {
              const disc = discoverySnapshot?.results.find((r) => r.provider_id === p.id);
              const isSelected = selectedProvider === p.id;
              const pState = managedApps[p.id];
              const cardConfirmed = disc?.status === 'confirmed';
              const cardAmbiguous = disc?.status === 'ambiguous';
              const cardRunning =
                pState?.lifecycle_state === 'running' ||
                pState?.lifecycle_state === 'starting' ||
                pState?.lifecycle_state === 'stopping' ||
                (pState?.lifecycle_state === 'error' && pState?.process != null);
              const cardInstalled = pState?.lifecycle_state === 'installed' || cardConfirmed || cardRunning;
              const isThisLaunching = isLaunching && launchingProviderId === p.id;
              const isThisInstalling = isInstalling && installingProviderId === p.id;
              const isThisSwitching = isSwitching && switchingTargetId === p.id;
              const isOldStopping = isSwitching && cardRunning && switchingTargetId !== p.id;
              const otherRunningForCard = runningProviders.filter((rp) => rp.id !== p.id);
              const isSwitchAction =
                cardInstalled &&
                !cardAmbiguous &&
                !cardRunning &&
                runtimeSettings.resource_saver_mode &&
                otherRunningForCard.length > 0;
              const isLaunchDisabled = isBusy || !cardInstalled || cardAmbiguous;

              return (
                <div
                  key={p.id}
                  className={`fleet-card ${isSelected ? 'selected' : ''}`}
                  onClick={() => setSelectedProvider(p.id)}
                >
                  <div className="fleet-card-top">
                    <div
                      className="fleet-avatar"
                      style={{
                        backgroundColor: isSelected ? p.color : 'var(--bg-tertiary)',
                        color: isSelected ? '#fff' : p.color,
                        borderColor: p.color,
                      }}
                    >
                      {getProviderInitial(p.id)}
                    </div>
                    <div className="fleet-name-wrap">
                      <span className="fleet-name">{p.name}</span>
                      <span className="fleet-vendor">
                        {disc?.version
                          ? `v${disc.version} • ${
                              disc.source === 'windows_app'
                                ? 'Windows'
                                : disc.source === 'snap'
                                ? 'Snap'
                                : disc.source === 'app_image'
                                ? 'AppImage'
                                : disc.source === 'desktop_entry'
                                ? 'Desktop App'
                                : 'Native'
                            }`
                          : p.description}
                      </span>
                    </div>
                    <div className="fleet-badge-wrap">
                      {disc?.status === 'confirmed' ? (
                        <span
                          className="fleet-installed-tag"
                          title={
                            disc.source === 'windows_app'
                              ? `Confirmed Windows App: ${disc.matched_package}`
                              : disc.source === 'snap'
                              ? `Confirmed Snap: ${disc.matched_package}`
                              : disc.source === 'app_image'
                              ? `Confirmed AppImage: ${disc.matched_package}`
                              : `Confirmed Desktop App: ${disc.matched_package}`
                          }
                        >
                          <CheckCircle2 size={13} />
                          <span>Detected</span>
                        </span>
                      ) : disc?.status === 'ambiguous' ? (
                        <span className="fleet-ambiguous-tag" title={disc.details || 'Ambiguous package name'}>
                          <AlertCircle size={13} />
                          <span>Needs Review</span>
                        </span>
                      ) : disc?.status === 'unavailable' ? (
                        <span className="fleet-unavailable-tag" title="Snap tooling unavailable">
                          <Info size={13} />
                          <span>Unavailable</span>
                        </span>
                      ) : (
                        <span className="fleet-missing-tag" title="Not found on system">
                          <XCircle size={13} />
                          <span>Not Installed</span>
                        </span>
                      )}
                      {cardRunning && pState?.process?.ownership === 'discovered_unmanaged' && (
                        <span className="fleet-ambiguous-tag" title="Pre-existing process, not yet authorized for AI-Hub management">
                          <AlertCircle size={13} />
                          <span>Unmanaged</span>
                        </span>
                      )}
                    </div>
                  </div>

                  <div className="fleet-card-bottom">
                    <div className="fleet-actions-row">
                      {isSwitchAction ? (
                        <button
                          type="button"
                          className="fleet-launch-btn fleet-switch-btn installed"
                          onClick={(e) => {
                            e.stopPropagation();
                            setSelectedProvider(p.id);
                            handleSwitchRequest(p.id);
                          }}
                          disabled={isLaunchDisabled}
                          data-testid={`switch-btn-${p.id}`}
                          title={
                            isThisSwitching
                              ? `Switching to ${p.name}…`
                              : `Switch to ${p.name} (stops running application)`
                          }
                        >
                          {isThisSwitching ? (
                            <>
                              <RefreshCw size={13} className="spinning" />
                              <span>Switching…</span>
                            </>
                          ) : (
                            <>
                              <ArrowRightLeft size={13} />
                              <span>Switch to {p.name}</span>
                            </>
                          )}
                        </button>
                      ) : !cardInstalled && !cardAmbiguous ? (
                        <button
                          type="button"
                          className="fleet-launch-btn install"
                          onClick={(e) => handleCardInstall(e, p.id)}
                          disabled={isBusy}
                          data-testid={`install-btn-${p.id}`}
                          title={isThisInstalling ? `Installing ${p.name}…` : `Install ${p.name}`}
                        >
                          {isThisInstalling ? (
                            <>
                              <RefreshCw size={13} className="spinning" />
                              <span>Installing…</span>
                            </>
                          ) : (
                            <>
                              <Download size={13} />
                              <span>Install {p.name}</span>
                            </>
                          )}
                        </button>
                      ) : (
                        <button
                          type="button"
                          className={`fleet-launch-btn ${cardInstalled ? 'installed' : ''} ${cardRunning ? 'running' : ''}`}
                          onClick={(e) => handleCardLaunch(e, p.id)}
                          disabled={isLaunchDisabled}
                          data-testid={`launch-btn-${p.id}`}
                          title={
                            isThisLaunching
                              ? `Launching ${p.name}…`
                              : !cardInstalled
                              ? `${p.name} is not installed on this system`
                              : cardAmbiguous
                              ? `${p.name} detection is ambiguous and requires review`
                              : cardRunning
                              ? `${p.name} is currently running (PID: ${pState?.process?.pid ?? 'Active'})`
                              : `Launch ${p.name}`
                          }
                        >
                          {isThisLaunching ? (
                            <>
                              <RefreshCw size={13} className="spinning" />
                              <span>Launching…</span>
                            </>
                          ) : (
                            <>
                              <Play size={13} fill={cardRunning ? 'currentColor' : 'none'} />
                              <span>
                                {cardRunning
                                  ? `Running (${pState?.process?.pid ? `PID: ${pState.process.pid}` : 'Active'})`
                                  : `Launch ${p.name}`}
                              </span>
                            </>
                          )}
                        </button>
                      )}
                      {cardRunning && (
                        <button
                          type="button"
                          className="fleet-stop-btn"
                          onClick={(e) => handleCardStop(e, p.id)}
                          disabled={isStopping[p.id] || isOldStopping || isBusy}
                          data-testid={`stop-btn-${p.id}`}
                          title={`Stop ${p.name}`}
                        >
                          {isStopping[p.id] || isOldStopping ? (
                            <RefreshCw size={12} className="spinning" />
                          ) : (
                            <Square size={12} />
                          )}
                          <span>Stop</span>
                        </button>
                      )}
                    </div>
                  </div>
                </div>
              );
            })}
          </div>
        </section>
      </div>

      {/* Switch Confirmation Modal */}
      {pendingSwitchProviderId && (
        <div className="switch-modal-backdrop" onClick={() => setPendingSwitchProviderId(null)}>
          <div className="switch-modal-card" onClick={(e) => e.stopPropagation()}>
            <div className="switch-modal-header">
              <ArrowRightLeft size={20} className="switch-modal-icon" />
              <h3>Confirm Application Switch</h3>
            </div>
            <p className="switch-modal-body">
              Resource Saver Mode is active to protect system memory. Switching to{' '}
              <strong>{PROVIDERS.find((p) => p.id === pendingSwitchProviderId)?.name}</strong> will
              gracefully stop{' '}
              <strong>
                {runningProviders
                  .filter((p) => p.id !== pendingSwitchProviderId)
                  .map((p) => p.name)
                  .join(', ')}
              </strong>
              . Continue?
            </p>
            <div className="switch-modal-actions">
              <button
                type="button"
                className="switch-modal-cancel-btn"
                onClick={() => setPendingSwitchProviderId(null)}
              >
                Cancel
              </button>
              <button
                type="button"
                className="switch-modal-confirm-btn"
                onClick={() => executeSwitch(pendingSwitchProviderId)}
              >
                Switch to {PROVIDERS.find((p) => p.id === pendingSwitchProviderId)?.name}
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
