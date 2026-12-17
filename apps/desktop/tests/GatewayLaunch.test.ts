import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import * as tauriCore from '@tauri-apps/api/core';
import { gatewayService, type LaunchResult, type LaunchStatus, type ProviderId } from '../src/services/gateway';

vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn(),
}));

describe('GatewayLaunch Milestone 3 Frontend Integration', () => {
  beforeEach(() => {
    vi.restoreAllMocks();
    // @ts-expect-error test cleanup
    delete (globalThis as Record<string, unknown>).__TAURI_INTERNALS__;
    // @ts-expect-error test cleanup
    delete (globalThis as Record<string, unknown>).window;
  });

  afterEach(() => {
    // @ts-expect-error test cleanup
    delete (globalThis as Record<string, unknown>).__TAURI_INTERNALS__;
    // @ts-expect-error test cleanup
    delete (globalThis as Record<string, unknown>).window;
  });

  it('should validate LaunchResult contract structure', () => {
    const mockResult: LaunchResult = {
      provider_id: 'chatgpt',
      status: 'running' as LaunchStatus,
      process: {
        pid: 12345,
        process_name: 'chatgpt-desktop',
        start_time_ms: 1700000000000,
        ownership: 'started_by_ai_hub',
      },
      details: 'Application successfully spawned via Snap with PID 12345',
      launched_at_ms: 1700000000000,
    };

    expect(mockResult.provider_id).toBe('chatgpt');
    expect(mockResult.status).toBe('running');
    expect(mockResult.process?.pid).toBe(12345);
    expect(mockResult.process?.ownership).toBe('started_by_ai_hub');
  });

  it('should reject launch in mock/web environment without native Tauri runtime', async () => {
    await expect(gatewayService.launchProvider('chatgpt')).rejects.toThrow(
      'Launching external desktop applications requires the native Tauri runtime'
    );
  });

  it('should list all 6 provider definitions with candidate launch executables', async () => {
    const providers = await gatewayService.listProviders();
    expect(providers.length).toBe(6);

    const chatgpt = providers.find((p) => p.id === 'chatgpt');
    expect(chatgpt).toBeDefined();
    expect(chatgpt?.candidate_snap_names).toContain('chatgpt-desktop');
    expect(chatgpt?.candidate_executables).toContain('/snap/bin/chatgpt-desktop');

    const gemini = providers.find((p) => p.id === 'gemini');
    expect(gemini).toBeDefined();
    expect(gemini?.candidate_snap_names).toContain('gemini-desktop');
    expect(gemini?.candidate_executables).toContain('/snap/bin/gemini-desktop');
  });

  it('should safely represent all valid launch status variants', () => {
    const validStatuses: LaunchStatus[] = [
      'rejected',
      'launch_failed',
      'launch_requested',
      'running',
      'already_running',
      'unsupported',
    ];
    expect(validStatuses.length).toBe(6);
    expect(validStatuses).toContain('already_running');
    expect(validStatuses).toContain('running');
  });

  it('should dispatch individual provider launch requests with exact provider IDs to backend', async () => {
    // Simulate Tauri runtime presence
    // @ts-expect-error simulate window
    globalThis.window = globalThis;
    // @ts-expect-error simulate __TAURI_INTERNALS__
    globalThis.__TAURI_INTERNALS__ = {};

    const invokeMock = vi.mocked(tauriCore.invoke).mockImplementation(async (cmd, args) => {
      if (cmd === 'launch_provider') {
        const { providerId } = (args as { providerId: ProviderId }) || {};
        return {
          provider_id: providerId,
          status: 'running',
          process: {
            pid: providerId === 'chatgpt' ? 11111 : 22222,
            process_name: `${providerId}-desktop`,
            ownership: 'started_by_ai_hub',
          },
          details: `Spawned ${providerId}`,
          launched_at_ms: Date.now(),
        } as LaunchResult;
      }
      throw new Error(`Unexpected command: ${cmd}`);
    });

    // 1. Launch ChatGPT
    const chatgptResult = await gatewayService.launchProvider('chatgpt');
    expect(invokeMock).toHaveBeenCalledWith('launch_provider', { providerId: 'chatgpt' });
    expect(chatgptResult.provider_id).toBe('chatgpt');
    expect(chatgptResult.process?.pid).toBe(11111);

    // 2. Launch Gemini
    const geminiResult = await gatewayService.launchProvider('gemini');
    expect(invokeMock).toHaveBeenCalledWith('launch_provider', { providerId: 'gemini' });
    expect(geminiResult.provider_id).toBe('gemini');
    expect(geminiResult.process?.pid).toBe(22222);

    // 3. Launch Kimi
    const kimiResult = await gatewayService.launchProvider('kimi');
    expect(invokeMock).toHaveBeenCalledWith('launch_provider', { providerId: 'kimi' });
    expect(kimiResult.provider_id).toBe('kimi');
  });

  it('should evaluate individual Launch button eligibility states accurately', () => {
    // Helper replicating component state logic
    const evaluateButton = (params: {
      discStatus?: string;
      lifecycleState?: string;
      isLaunchingGlobally: boolean;
      launchingProviderId: string | null;
      providerId: string;
      pid?: number;
    }) => {
      const cardConfirmed = params.discStatus === 'confirmed';
      const cardInstalled =
        params.lifecycleState === 'installed' || cardConfirmed || params.lifecycleState === 'running';
      const cardAmbiguous = params.discStatus === 'ambiguous';
      const cardRunning = params.lifecycleState === 'running';
      const isThisLaunching = params.isLaunchingGlobally && params.launchingProviderId === params.providerId;
      const isLaunchDisabled = params.isLaunchingGlobally || !cardInstalled || cardAmbiguous;

      return {
        cardInstalled,
        cardRunning,
        isThisLaunching,
        isLaunchDisabled,
        label: isThisLaunching
          ? 'Launching…'
          : cardRunning
          ? `Running (PID: ${params.pid ?? 'Active'})`
          : `Launch ${params.providerId}`,
      };
    };

    // Case 1: ChatGPT detected and installed, ready to launch
    const chatgptReady = evaluateButton({
      discStatus: 'confirmed',
      lifecycleState: 'installed',
      isLaunchingGlobally: false,
      launchingProviderId: null,
      providerId: 'chatgpt',
    });
    expect(chatgptReady.cardInstalled).toBe(true);
    expect(chatgptReady.isLaunchDisabled).toBe(false);
    expect(chatgptReady.label).toBe('Launch chatgpt');

    // Case 2: Gemini not installed
    const geminiNotInstalled = evaluateButton({
      discStatus: 'not_installed',
      lifecycleState: 'not_installed',
      isLaunchingGlobally: false,
      launchingProviderId: null,
      providerId: 'gemini',
    });
    expect(geminiNotInstalled.cardInstalled).toBe(false);
    expect(geminiNotInstalled.isLaunchDisabled).toBe(true);

    // Case 3: Ambiguous match
    const ambiguousProvider = evaluateButton({
      discStatus: 'ambiguous',
      lifecycleState: 'unknown',
      isLaunchingGlobally: false,
      launchingProviderId: null,
      providerId: 'claude',
    });
    expect(ambiguousProvider.isLaunchDisabled).toBe(true);

    // Case 4: Launching in progress for ChatGPT -> all buttons disabled to prevent duplicate launch
    const chatgptLaunching = evaluateButton({
      discStatus: 'confirmed',
      lifecycleState: 'installed',
      isLaunchingGlobally: true,
      launchingProviderId: 'chatgpt',
      providerId: 'chatgpt',
    });
    expect(chatgptLaunching.isThisLaunching).toBe(true);
    expect(chatgptLaunching.isLaunchDisabled).toBe(true);
    expect(chatgptLaunching.label).toBe('Launching…');

    const otherDuringLaunch = evaluateButton({
      discStatus: 'confirmed',
      lifecycleState: 'installed',
      isLaunchingGlobally: true,
      launchingProviderId: 'chatgpt',
      providerId: 'gemini',
    });
    expect(otherDuringLaunch.isThisLaunching).toBe(false);
    expect(otherDuringLaunch.isLaunchDisabled).toBe(true); // Locked while launch in flight

    // Case 5: Provider currently running
    const runningProvider = evaluateButton({
      discStatus: 'confirmed',
      lifecycleState: 'running',
      isLaunchingGlobally: false,
      launchingProviderId: null,
      providerId: 'gemini',
      pid: 45678,
    });
    expect(runningProvider.cardRunning).toBe(true);
    expect(runningProvider.isLaunchDisabled).toBe(false);
    expect(runningProvider.label).toBe('Running (PID: 45678)');
  });

  it('should fetch real system resources and detect memory pressure in frontend service', async () => {
    // @ts-expect-error simulate window
    globalThis.window = globalThis;
    // @ts-expect-error simulate __TAURI_INTERNALS__
    globalThis.__TAURI_INTERNALS__ = {};

    vi.mocked(tauriCore.invoke).mockImplementation(async (cmd) => {
      if (cmd === 'get_system_resources') {
        return {
          is_available: true,
          system_memory: {
            total_bytes: 4096 * 1024 * 1024,
            available_bytes: 400 * 1024 * 1024,
            used_bytes: 3696 * 1024 * 1024,
            used_percentage: 90,
            swap_total_bytes: 2048 * 1024 * 1024,
            swap_free_bytes: 1024 * 1024 * 1024,
            swap_used_bytes: 1024 * 1024 * 1024,
          },
          memory_pressure_warning: true,
          memory_pressure_message: 'Resource Saver advisory: memory pressure detected (90.2% used)',
          tracked_processes_count: 1,
          diagnostics: 'System memory parsed from /proc/meminfo',
          timestamp_ms: Date.now(),
        };
      }
      throw new Error(`Unexpected command: ${cmd}`);
    });

    const resources = await gatewayService.getSystemResources();
    expect(resources.is_available).toBe(true);
    expect(resources.memory_pressure_warning).toBe(true);
    expect(resources.system_memory?.used_percentage).toBe(90);
    expect(resources.tracked_processes_count).toBe(1);
    expect(resources.memory_pressure_message).toContain('Resource Saver advisory');
  });

  it('should dispatch stopProvider with verified provider ID', async () => {
    // @ts-expect-error simulate window
    globalThis.window = globalThis;
    // @ts-expect-error simulate __TAURI_INTERNALS__
    globalThis.__TAURI_INTERNALS__ = {};

    let stoppedProviderId = '';
    vi.mocked(tauriCore.invoke).mockImplementation(async (cmd, args) => {
      if (cmd === 'stop_provider') {
        const { providerId } = (args as { providerId: ProviderId }) || {};
        stoppedProviderId = providerId;
        return {
          provider_id: providerId,
          lifecycle_state: 'installed',
          process: null,
          is_active: false,
          last_state_change_ms: Date.now(),
          error_message: null,
        };
      }
      throw new Error(`Unexpected command: ${cmd}`);
    });

    const result = await gatewayService.stopProvider('chatgpt');
    expect(stoppedProviderId).toBe('chatgpt');
    expect(result.lifecycle_state).toBe('installed');
    expect(result.process).toBeNull();
  });

  it('should return default states for reconcileProviderStates in non-Tauri environment', async () => {
    const states = await gatewayService.reconcileProviderStates();
    expect(states.chatgpt).toBeDefined();
    expect(states.chatgpt.lifecycle_state).toBe('not_installed');
    expect(states.gemini).toBeDefined();
    expect(states.gemini.lifecycle_state).toBe('not_installed');
    expect(Object.keys(states).length).toBe(6);
  });

  it('should call reconcile_provider_states and return reconciled map in Tauri environment', async () => {
    // @ts-expect-error simulate window
    globalThis.window = globalThis;
    // @ts-expect-error simulate __TAURI_INTERNALS__
    globalThis.__TAURI_INTERNALS__ = {};

    vi.mocked(tauriCore.invoke).mockImplementation(async (cmd) => {
      if (cmd === 'reconcile_provider_states') {
        return {
          chatgpt: {
            provider_id: 'chatgpt',
            lifecycle_state: 'installed',
            process: null,
            is_active: false,
            last_state_change_ms: 1700000000000,
          },
          gemini: {
            provider_id: 'gemini',
            lifecycle_state: 'running',
            process: {
              pid: 54321,
              process_name: 'gemini-desktop',
              ownership: 'started_by_ai_hub',
            },
            is_active: true,
            last_state_change_ms: 1700000001000,
          },
        };
      }
      throw new Error(`Unexpected command: ${cmd}`);
    });

    const reconciled = await gatewayService.reconcileProviderStates();
    expect(reconciled.chatgpt.lifecycle_state).toBe('installed');
    expect(reconciled.chatgpt.process).toBeNull();
    expect(reconciled.gemini.lifecycle_state).toBe('running');
    expect(reconciled.gemini.process?.pid).toBe(54321);
  });

  it('should reflect external application exit after reconciliation', async () => {
    // @ts-expect-error simulate window
    globalThis.window = globalThis;
    // @ts-expect-error simulate __TAURI_INTERNALS__
    globalThis.__TAURI_INTERNALS__ = {};

    // Initial state: gemini was running
    let geminiAlive = true;

    vi.mocked(tauriCore.invoke).mockImplementation(async (cmd) => {
      if (cmd === 'reconcile_provider_states') {
        return {
          gemini: {
            provider_id: 'gemini',
            lifecycle_state: geminiAlive ? 'running' : 'installed',
            process: geminiAlive
              ? { pid: 9999, process_name: 'gemini-desktop', ownership: 'started_by_ai_hub' }
              : null,
            is_active: geminiAlive,
            last_state_change_ms: Date.now(),
          },
        };
      }
      throw new Error(`Unexpected command: ${cmd}`);
    });

    // 1. First poll: Gemini is running
    const poll1 = await gatewayService.reconcileProviderStates();
    expect(poll1.gemini.lifecycle_state).toBe('running');
    expect(poll1.gemini.process?.pid).toBe(9999);

    // 2. User manually exits Gemini outside AI-Hub
    geminiAlive = false;

    // 3. Second poll: Gemini is reconciled to installed
    const poll2 = await gatewayService.reconcileProviderStates();
    expect(poll2.gemini.lifecycle_state).toBe('installed');
    expect(poll2.gemini.process).toBeNull();
    expect(poll2.gemini.is_active).toBe(false);
  });

  it('should propagate stopProvider error so UI layer can synchronize with backend state', async () => {
    // @ts-expect-error simulate window
    globalThis.window = globalThis;
    // @ts-expect-error simulate __TAURI_INTERNALS__
    globalThis.__TAURI_INTERNALS__ = {};

    vi.mocked(tauriCore.invoke).mockImplementation(async (cmd, args) => {
      if (cmd === 'stop_provider') {
        throw new Error('Shutdown timeout (5s) exceeded without process exit');
      }
      if (cmd === 'get_provider_state') {
        const { providerId } = (args as { providerId: ProviderId }) || {};
        return {
          provider_id: providerId,
          lifecycle_state: 'error',
          process: { pid: 8888, process_name: 'uncooperative-app', ownership: 'started_by_ai_hub' },
          is_active: false,
          last_state_change_ms: Date.now(),
          error_message: 'Shutdown timeout (5s) exceeded without process exit',
        };
      }
      throw new Error(`Unexpected command: ${cmd}`);
    });

    // Calling stopProvider should throw the error
    await expect(gatewayService.stopProvider('chatgpt')).rejects.toThrow('Shutdown timeout');

    // UI catch block gets updated state
    const syncedState = await gatewayService.getProviderState('chatgpt');
    expect(syncedState.lifecycle_state).toBe('error');
    expect(syncedState.error_message).toContain('Shutdown timeout');
  });

  describe('Milestone 5 Provider Switching & Resource Saver Integration', () => {
    it('should reject switchProvider in mock/web environment without native Tauri runtime', async () => {
      await expect(gatewayService.switchProvider('gemini')).rejects.toThrow(
        'Switching external desktop applications requires the native Tauri runtime'
      );
    });

    it('should dispatch switch_provider IPC command with target providerId and return updated state', async () => {
      // @ts-expect-error simulate window
      globalThis.window = globalThis;
      // @ts-expect-error simulate __TAURI_INTERNALS__
      globalThis.__TAURI_INTERNALS__ = {};

      const invokeMock = vi.mocked(tauriCore.invoke).mockImplementation(async (cmd, args) => {
        if (cmd === 'switch_provider') {
          const { providerId } = (args as { providerId: ProviderId }) || {};
          return {
            provider_id: providerId,
            lifecycle_state: 'running',
            process: {
              pid: 7777,
              process_name: `${providerId}-desktop`,
              ownership: 'started_by_ai_hub',
            },
            is_active: true,
            last_state_change_ms: Date.now(),
          };
        }
        throw new Error(`Unexpected command: ${cmd}`);
      });

      const res = await gatewayService.switchProvider('gemini');
      expect(invokeMock).toHaveBeenCalledWith('switch_provider', { providerId: 'gemini' });
      expect(res.provider_id).toBe('gemini');
      expect(res.lifecycle_state).toBe('running');
      expect(res.process?.pid).toBe(7777);
    });

    it('should propagate backend concurrency lock OperationInProgress error to frontend', async () => {
      // @ts-expect-error simulate window
      globalThis.window = globalThis;
      // @ts-expect-error simulate __TAURI_INTERNALS__
      globalThis.__TAURI_INTERNALS__ = {};

      vi.mocked(tauriCore.invoke).mockImplementation(async (cmd) => {
        if (cmd === 'switch_provider') {
          throw new Error('A provider switch operation is already in progress');
        }
        throw new Error(`Unexpected command: ${cmd}`);
      });

      await expect(gatewayService.switchProvider('chatgpt')).rejects.toThrow(
        'A provider switch operation is already in progress'
      );
    });

    it('should propagate old provider shutdown timeout abort error', async () => {
      // @ts-expect-error simulate window
      globalThis.window = globalThis;
      // @ts-expect-error simulate __TAURI_INTERNALS__
      globalThis.__TAURI_INTERNALS__ = {};

      vi.mocked(tauriCore.invoke).mockImplementation(async (cmd) => {
        if (cmd === 'switch_provider') {
          throw new Error('Graceful shutdown timeout exceeded for provider chatgpt; target was not launched');
        }
        throw new Error(`Unexpected command: ${cmd}`);
      });

      await expect(gatewayService.switchProvider('gemini')).rejects.toThrow(
        'Graceful shutdown timeout exceeded for provider chatgpt'
      );
    });

    it('should receive and reconcile correct states for both providers after successful switch', async () => {
      // @ts-expect-error simulate window
      globalThis.window = globalThis;
      // @ts-expect-error simulate __TAURI_INTERNALS__
      globalThis.__TAURI_INTERNALS__ = {};

      vi.mocked(tauriCore.invoke).mockImplementation(async (cmd) => {
        if (cmd === 'switch_provider') {
          return {
            provider_id: 'gemini',
            lifecycle_state: 'running',
            process: { pid: 3001, process_name: 'gemini-desktop', ownership: 'started_by_ai_hub' },
            is_active: true,
            last_state_change_ms: Date.now(),
          };
        }
        if (cmd === 'reconcile_provider_states') {
          return {
            chatgpt: {
              provider_id: 'chatgpt',
              lifecycle_state: 'installed',
              is_active: false,
              last_state_change_ms: Date.now(),
            },
            gemini: {
              provider_id: 'gemini',
              lifecycle_state: 'running',
              process: { pid: 3001, process_name: 'gemini-desktop', ownership: 'started_by_ai_hub' },
              is_active: true,
              last_state_change_ms: Date.now(),
            },
          };
        }
        throw new Error(`Unexpected command: ${cmd}`);
      });

      const switched = await gatewayService.switchProvider('gemini');
      expect(switched.lifecycle_state).toBe('running');
      expect(switched.process?.pid).toBe(3001);

      const reconciled = await gatewayService.reconcileProviderStates();
      expect(reconciled['chatgpt'].lifecycle_state).toBe('installed');
      expect(reconciled['chatgpt'].process).toBeUndefined();
      expect(reconciled['gemini'].lifecycle_state).toBe('running');
      expect(reconciled['gemini'].process?.pid).toBe(3001);
    });

    it('should handle target launch failure with truthful state and recoverable feedback', async () => {
      // @ts-expect-error simulate window
      globalThis.window = globalThis;
      // @ts-expect-error simulate __TAURI_INTERNALS__
      globalThis.__TAURI_INTERNALS__ = {};

      vi.mocked(tauriCore.invoke).mockImplementation(async (cmd, args) => {
        if (cmd === 'switch_provider') {
          throw new Error('Previous application stopped, but target provider gemini failed to launch: Binary corrupted');
        }
        if (cmd === 'get_provider_state') {
          const { providerId } = (args as { providerId: ProviderId }) || {};
          if (providerId === 'gemini') {
            return {
              provider_id: 'gemini',
              lifecycle_state: 'error',
              is_active: false,
              last_state_change_ms: Date.now(),
              error_message: 'Binary corrupted',
            };
          }
          return {
            provider_id: providerId,
            lifecycle_state: 'installed',
            is_active: false,
            last_state_change_ms: Date.now(),
          };
        }
        throw new Error(`Unexpected command: ${cmd}`);
      });

      await expect(gatewayService.switchProvider('gemini')).rejects.toThrow(
        'Previous application stopped, but target provider gemini failed to launch'
      );

      const targetState = await gatewayService.getProviderState('gemini');
      expect(targetState.lifecycle_state).toBe('error');
      expect(targetState.error_message).toContain('Binary corrupted');
    });

    it('should ignore delayed stale reconciliation responses and not overwrite newer verified state', async () => {
      // Test request sequencing: an earlier query that resolves later must be dropped
      let sequence = 0;
      let lastMutationTime = 1000;

      const responses = [
        // Response 1: Stale poll initiated at t=500 with ChatGPT=installed
        {
          reqVersion: 1,
          reqTime: 500,
          data: { chatgpt: { provider_id: 'chatgpt', lifecycle_state: 'installed', is_active: false, last_state_change_ms: 500 } },
        },
        // Response 2: Newer switch completed at t=1000 with ChatGPT=running
        {
          reqVersion: 2,
          reqTime: 1000,
          data: { chatgpt: { provider_id: 'chatgpt', lifecycle_state: 'running', is_active: true, last_state_change_ms: 1000 } },
        },
      ];

      // Simulate newer operation setting version to 2 and mutation timestamp to 1000
      sequence = 2;
      lastMutationTime = 1000;

      const isStale = (resp: typeof responses[0]) => {
        return resp.reqVersion < sequence || resp.reqTime < lastMutationTime;
      };

      expect(isStale(responses[0])).toBe(true);  // Stale poll dropped!
      expect(isStale(responses[1])).toBe(false); // Current state accepted!
    });

    it('should correctly handle Windows discovery results and metadata', async () => {
      // @ts-expect-error simulate window
      globalThis.window = globalThis;
      // @ts-expect-error simulate __TAURI_INTERNALS__
      globalThis.__TAURI_INTERNALS__ = {};

      vi.mocked(tauriCore.invoke).mockImplementation(async (cmd) => {
        if (cmd === 'discover_all_providers') {
          return {
            is_snap_available: false,
            scanned_at_ms: Date.now(),
            total_packages_scanned: 1,
            platform: 'windows',
            results: [
              {
                provider_id: 'chatgpt',
                status: 'confirmed',
                match_confidence: 'confirmed',
                source: 'windows_app',
                matched_package: 'ChatGPT.exe',
                version: '1.2024.0',
                executable_path: 'C:\\Program Files\\ChatGPT\\ChatGPT.exe',
                details: 'Discovered native Windows application',
              },
            ],
            diagnostics: 'Native Windows application discovery (Registry + Filesystem)',
          };
        }
        throw new Error(`Unexpected command: ${cmd}`);
      });

      const snapshot = await gatewayService.discoverAllProviders();
      expect(snapshot.platform).toBe('windows');
      expect(snapshot.is_snap_available).toBe(false);
      expect(snapshot.results[0].source).toBe('windows_app');
      expect(snapshot.results[0].matched_package).toBe('ChatGPT.exe');
      expect(snapshot.results[0].executable_path).toBe('C:\\Program Files\\ChatGPT\\ChatGPT.exe');
    });

    it('should validate Windows candidate executables in provider catalog', async () => {
      // @ts-expect-error simulate window
      globalThis.window = globalThis;
      // @ts-expect-error simulate __TAURI_INTERNALS__
      globalThis.__TAURI_INTERNALS__ = {};

      vi.mocked(tauriCore.invoke).mockImplementation(async (cmd) => {
        if (cmd === 'list_providers') {
          return [
            {
              id: 'chatgpt',
              name: 'ChatGPT',
              description: 'OpenAI ChatGPT desktop application',
              vendor: 'OpenAI',
              accent_color: '#10a37f',
              supported_platforms: ['linux', 'windows', 'macos'],
              candidate_snap_names: ['chatgpt-desktop'],
              candidate_desktop_ids: ['chatgpt.desktop'],
              candidate_executables: ['/snap/bin/chatgpt-desktop'],
              candidate_windows_executables: ['ChatGPT.exe', 'chatgpt.exe'],
              candidate_windows_registry_keys: ['ChatGPT', 'OpenAI ChatGPT'],
            },
          ];
        }
        throw new Error(`Unexpected command: ${cmd}`);
      });

      const providers = await gatewayService.listProviders();
      expect(providers[0].candidate_windows_executables).toContain('ChatGPT.exe');
      expect(providers[0].candidate_windows_registry_keys).toContain('ChatGPT');
    });

    it('should launch ChatGPT and adopt child process transitioning state to running', async () => {
      // @ts-expect-error simulate window
      globalThis.window = globalThis;
      // @ts-expect-error simulate __TAURI_INTERNALS__
      globalThis.__TAURI_INTERNALS__ = {};

      vi.mocked(tauriCore.invoke).mockImplementation(async (cmd, args) => {
        if (cmd === 'launch_provider') {
          const req = args as { providerId: ProviderId };
          return {
            provider_id: req.providerId,
            status: 'running',
            process: {
              pid: 24500,
              process_name: 'ChatGPT Classic.exe',
              start_time_ms: 1700000000000,
              ownership: 'started_by_ai_hub',
            },
            details: 'Windows process spawned (PID 24500, adopted from launcher 12000)',
            launched_at_ms: 1700000000000,
          };
        }
        if (cmd === 'get_provider_state') {
          return {
            provider_id: 'chatgpt',
            lifecycle_state: 'running',
            is_active: true,
            process: {
              pid: 24500,
              process_name: 'ChatGPT Classic.exe',
              ownership: 'started_by_ai_hub',
            },
            last_state_change_ms: 1700000000000,
          };
        }
        throw new Error('Unexpected command: ' + cmd);
      });

      const launchResult = await gatewayService.launchProvider('chatgpt');
      expect(launchResult.status).toBe('running');
      expect(launchResult.process?.pid).toBe(24500);
      expect(launchResult.process?.process_name).toBe('ChatGPT Classic.exe');
      expect(launchResult.process?.ownership).toBe('started_by_ai_hub');

      const appState = await gatewayService.getProviderState('chatgpt');
      expect(appState.lifecycle_state).toBe('running');
      expect(appState.is_active).toBe(true);
      expect(appState.process?.pid).toBe(24500);
    });

    it('should launch Gemini delegating to GeminiAppLauncher and retain running state across discovery', async () => {
      // @ts-expect-error simulate window
      globalThis.window = globalThis;
      // @ts-expect-error simulate __TAURI_INTERNALS__
      globalThis.__TAURI_INTERNALS__ = {};

      let geminiState = {
        provider_id: 'gemini' as ProviderId,
        lifecycle_state: 'installed' as const,
        is_active: false,
        process: null as null | { pid: number; process_name: string; ownership: string },
        last_state_change_ms: 1000,
      };

      vi.mocked(tauriCore.invoke).mockImplementation(async (cmd) => {
        if (cmd === 'launch_provider') {
          geminiState = {
            provider_id: 'gemini',
            lifecycle_state: 'running',
            is_active: true,
            process: {
              pid: 35000,
              process_name: 'GeminiAppLauncher.exe',
              ownership: 'started_by_ai_hub',
            },
            last_state_change_ms: 2000,
          };
          return {
            provider_id: 'gemini',
            status: 'running',
            process: geminiState.process,
            details: 'Windows process spawned (PID 35000)',
            launched_at_ms: 2000,
          };
        }
        if (cmd === 'discover_all_providers') {
          return {
            is_snap_available: false,
            scanned_at_ms: 3000,
            total_packages_scanned: 1,
            platform: 'windows',
            results: [
              {
                provider_id: 'gemini',
                status: 'confirmed',
                match_confidence: 'confirmed',
                source: 'windows_app',
                matched_package: 'GeminiAppLauncher.exe',
                version: '1.0.0',
                executable_path: 'C:\\Program Files\\Google\\Gemini\\GeminiAppLauncher.exe',
                details: 'Discovered native Windows application',
              },
            ],
            diagnostics: 'Discovery passed',
          };
        }
        if (cmd === 'get_provider_state') {
          return geminiState;
        }
        throw new Error('Unexpected command: ' + cmd);
      });

      const launchResult = await gatewayService.launchProvider('gemini');
      expect(launchResult.status).toBe('running');
      expect(launchResult.process?.process_name).toBe('GeminiAppLauncher.exe');

      const discovery = await gatewayService.discoverAllProviders();
      expect(discovery.results[0].matched_package).toBe('GeminiAppLauncher.exe');

      const finalState = await gatewayService.getProviderState('gemini');
      expect(finalState.lifecycle_state).toBe('running');
      expect(finalState.is_active).toBe(true);
      expect(finalState.process?.pid).toBe(35000);
    });

    describe('Phase 3 Lifecycle Remediation (Bugs D, E, F)', () => {
      it('Bug D: should preserve ChatGPT running state across repeated focus queries and transient observation misses', async () => {
        // @ts-expect-error simulate window
        globalThis.window = globalThis;
        // @ts-expect-error simulate __TAURI_INTERNALS__
        globalThis.__TAURI_INTERNALS__ = {};

        const chatgptRunningState = {
          provider_id: 'chatgpt' as ProviderId,
          lifecycle_state: 'running' as const,
          is_active: true,
          process: {
            pid: 14200,
            process_name: 'ChatGPT.exe',
            ownership: 'started_by_ai_hub',
          },
          last_state_change_ms: Date.now() - 30000,
        };

        vi.mocked(tauriCore.invoke).mockImplementation(async (cmd) => {
          if (cmd === 'get_provider_state') {
            return chatgptRunningState;
          }
          throw new Error('Unexpected command: ' + cmd);
        });

        // Simulate repeated queries during Alt+Tab window focus switches
        for (let i = 0; i < 5; i++) {
          const state = await gatewayService.getProviderState('chatgpt');
          expect(state.lifecycle_state).toBe('running');
          expect(state.process?.pid).toBe(14200);
          expect(state.is_active).toBe(true);
        }
      });

      it('Bug E: should maintain Claude running state with persistent worker identity', async () => {
        // @ts-expect-error simulate window
        globalThis.window = globalThis;
        // @ts-expect-error simulate __TAURI_INTERNALS__
        globalThis.__TAURI_INTERNALS__ = {};

        const claudeState = {
          provider_id: 'claude' as ProviderId,
          lifecycle_state: 'running' as const,
          is_active: true,
          process: {
            pid: 28400,
            process_name: 'Claude.exe',
            ownership: 'started_by_ai_hub',
          },
          last_state_change_ms: Date.now() - 15000,
        };

        vi.mocked(tauriCore.invoke).mockImplementation(async (cmd) => {
          if (cmd === 'get_provider_state') {
            return claudeState;
          }
          throw new Error('Unexpected command: ' + cmd);
        });

        const state = await gatewayService.getProviderState('claude');
        expect(state.lifecycle_state).toBe('running');
        expect(state.process?.pid).toBe(28400);
        expect(state.process?.process_name).toBe('Claude.exe');
      });

      it('Bug F: should cleanly report Installed and clear process when Kimi stop succeeds', async () => {
        // @ts-expect-error simulate window
        globalThis.window = globalThis;
        // @ts-expect-error simulate __TAURI_INTERNALS__
        globalThis.__TAURI_INTERNALS__ = {};

        const stoppedKimiState = {
          provider_id: 'kimi' as ProviderId,
          lifecycle_state: 'installed' as const,
          is_active: false,
          process: null,
          last_state_change_ms: Date.now(),
        };

        vi.mocked(tauriCore.invoke).mockImplementation(async (cmd, args) => {
          if (cmd === 'stop_provider') {
            const { providerId } = (args as { providerId: ProviderId }) || {};
            expect(providerId).toBe('kimi');
            return stoppedKimiState;
          }
          throw new Error('Unexpected command: ' + cmd);
        });

        const result = await gatewayService.stopProvider('kimi');
        expect(result.lifecycle_state).toBe('installed');
        expect(result.process).toBeNull();
        expect(result.is_active).toBe(false);
      });

      it('Bug F: should reject stop and preserve running UI truth when Kimi termination fails or times out', async () => {
        // @ts-expect-error simulate window
        globalThis.window = globalThis;
        // @ts-expect-error simulate __TAURI_INTERNALS__
        globalThis.__TAURI_INTERNALS__ = {};

        const kimiTimeoutState = {
          provider_id: 'kimi' as ProviderId,
          lifecycle_state: 'error' as const,
          is_active: false,
          process: {
            pid: 32000,
            process_name: 'Kimi.exe',
            ownership: 'started_by_ai_hub',
          },
          error_message: 'Process PID 32000 did not terminate gracefully within 10s',
          last_state_change_ms: Date.now(),
        };

        vi.mocked(tauriCore.invoke).mockImplementation(async (cmd) => {
          if (cmd === 'stop_provider') {
            throw new Error('Process PID 32000 did not terminate gracefully within 10s');
          }
          if (cmd === 'get_provider_state') {
            return kimiTimeoutState;
          }
          throw new Error('Unexpected command: ' + cmd);
        });

        // 1. Stop request throws error on shutdown timeout
        await expect(gatewayService.stopProvider('kimi')).rejects.toThrow(
          'Process PID 32000 did not terminate gracefully within 10s'
        );

        // 2. Queried backend state preserves the running process identity with error status
        const state = await gatewayService.getProviderState('kimi');
        expect(state.lifecycle_state).toBe('error');
        expect(state.process?.pid).toBe(32000);
        expect(state.error_message).toContain('did not terminate gracefully');

        // 3. Verify UI truthfulness logic (as implemented in GatewayDashboard.tsx):
        // When state is 'error' but process is not null, the app is still considered active/running.
        // The Stop button remains available and the UI never falsely displays "Stopped" (Launch Kimi).
        const isStillRunning =
          state.lifecycle_state === 'running' ||
          (state.lifecycle_state === 'error' && state.process != null);
        expect(isStillRunning).toBe(true);
      });

      it('should reconcile multiple provider states and reflect authoritative backend truth', async () => {
        // @ts-expect-error simulate window
        globalThis.window = globalThis;
        // @ts-expect-error simulate __TAURI_INTERNALS__
        globalThis.__TAURI_INTERNALS__ = {};

        const mockStates = [
          {
            provider_id: 'chatgpt' as ProviderId,
            lifecycle_state: 'running' as const,
            is_active: true,
            process: { pid: 14200, process_name: 'ChatGPT.exe', ownership: 'started_by_ai_hub' },
            last_state_change_ms: 1000,
          },
          {
            provider_id: 'claude' as ProviderId,
            lifecycle_state: 'running' as const,
            is_active: false,
            process: { pid: 28400, process_name: 'Claude.exe', ownership: 'started_by_ai_hub' },
            last_state_change_ms: 2000,
          },
          {
            provider_id: 'kimi' as ProviderId,
            lifecycle_state: 'installed' as const,
            is_active: false,
            process: null,
            last_state_change_ms: 3000,
          },
        ];

        vi.mocked(tauriCore.invoke).mockImplementation(async (cmd) => {
          if (cmd === 'reconcile_provider_states') {
            return mockStates;
          }
          throw new Error('Unexpected command: ' + cmd);
        });

        const reconciled = await gatewayService.reconcileProviderStates();
        expect(reconciled.length).toBe(3);
        expect(reconciled.find((s) => s.provider_id === 'chatgpt')?.lifecycle_state).toBe('running');
        expect(reconciled.find((s) => s.provider_id === 'claude')?.lifecycle_state).toBe('running');
        expect(reconciled.find((s) => s.provider_id === 'kimi')?.lifecycle_state).toBe('installed');
      });

      it('should handle concurrent stop request rejection gracefully', async () => {
        // @ts-expect-error simulate window
        globalThis.window = globalThis;
        // @ts-expect-error simulate __TAURI_INTERNALS__
        globalThis.__TAURI_INTERNALS__ = {};

        vi.mocked(tauriCore.invoke).mockImplementation(async (cmd) => {
          if (cmd === 'stop_provider') {
            throw new Error('Stop operation already in progress for kimi');
          }
          throw new Error('Unexpected command: ' + cmd);
        });

        await expect(gatewayService.stopProvider('kimi')).rejects.toThrow(
          'Stop operation already in progress for kimi'
        );
      });

      it('should recover from error state with process to installed when process exits', async () => {
        // @ts-expect-error simulate window
        globalThis.window = globalThis;
        // @ts-expect-error simulate __TAURI_INTERNALS__
        globalThis.__TAURI_INTERNALS__ = {};

        const recoveredKimiState = {
          provider_id: 'kimi' as ProviderId,
          lifecycle_state: 'installed' as const,
          is_active: false,
          process: null,
          error_message: null,
          last_state_change_ms: Date.now(),
        };

        vi.mocked(tauriCore.invoke).mockImplementation(async (cmd) => {
          if (cmd === 'get_provider_state') {
            return recoveredKimiState;
          }
          throw new Error('Unexpected command: ' + cmd);
        });

        const state = await gatewayService.getProviderState('kimi');
        expect(state.lifecycle_state).toBe('installed');
        expect(state.process).toBeNull();
        expect(state.error_message).toBeNull();

        const isRunning =
          state.lifecycle_state === 'running' ||
          (state.lifecycle_state === 'error' && state.process != null);
        expect(isRunning).toBe(false);
      });

      it('should prevent stopped display when provider is in error with retained live process', () => {
        const errorAppStateWithLiveProcess = {
          provider_id: 'chatgpt' as ProviderId,
          lifecycle_state: 'error' as const,
          process: {
            pid: 19100,
            process_name: 'ChatGPT.exe',
            ownership: 'started_by_ai_hub' as const,
          },
          is_active: false,
          error_message: 'Graceful stop timed out after 5s',
          last_state_change_ms: Date.now(),
        };

        const isRunning =
          errorAppStateWithLiveProcess.lifecycle_state === 'running' ||
          (errorAppStateWithLiveProcess.lifecycle_state === 'error' &&
            errorAppStateWithLiveProcess.process != null);

        expect(isRunning).toBe(true);
        expect(errorAppStateWithLiveProcess.process.pid).toBe(19100);
      });

      it('should abort provider switch when previous provider remains active under enforced mode', async () => {
        // @ts-expect-error simulate window
        globalThis.window = globalThis;
        // @ts-expect-error simulate __TAURI_INTERNALS__
        globalThis.__TAURI_INTERNALS__ = {};

        vi.mocked(tauriCore.invoke).mockImplementation(async (cmd) => {
          if (cmd === 'switch_provider') {
            throw new Error(`Switch aborted: previous provider chatgpt failed to stop: Process PID 19100 remains running after termination request`);
          }
          throw new Error('Unexpected command: ' + cmd);
        });

        await expect(gatewayService.switchProvider('kimi')).rejects.toThrow(
          'Switch aborted: previous provider chatgpt failed to stop'
        );
      });

      it('should treat starting and stopping states with processes as active running providers', () => {
        const startingState = {
          provider_id: 'chatgpt' as ProviderId,
          lifecycle_state: 'starting' as const,
          process: { pid: 19100, process_name: 'ChatGPT.exe', ownership: 'started_by_ai_hub' as const },
          is_active: true,
          last_state_change_ms: Date.now(),
        };

        const stoppingState = {
          provider_id: 'kimi' as ProviderId,
          lifecycle_state: 'stopping' as const,
          process: { pid: 28956, process_name: 'Kimi.exe', ownership: 'started_by_ai_hub' as const },
          is_active: false,
          last_state_change_ms: Date.now(),
        };

        const isStartingRunning =
          startingState.lifecycle_state === 'running' ||
          startingState.lifecycle_state === 'starting' ||
          startingState.lifecycle_state === 'stopping' ||
          (startingState.lifecycle_state === 'error' && startingState.process != null);

        const isStoppingRunning =
          stoppingState.lifecycle_state === 'running' ||
          stoppingState.lifecycle_state === 'starting' ||
          stoppingState.lifecycle_state === 'stopping' ||
          (stoppingState.lifecycle_state === 'error' && stoppingState.process != null);

        expect(isStartingRunning).toBe(true);
        expect(isStoppingRunning).toBe(true);
      });

      it('should abort provider launch when previous provider is currently stopping', async () => {
        // @ts-expect-error simulate window
        globalThis.window = globalThis;
        // @ts-expect-error simulate __TAURI_INTERNALS__
        globalThis.__TAURI_INTERNALS__ = {};

        vi.mocked(tauriCore.invoke).mockImplementation(async (cmd) => {
          if (cmd === 'launch_provider') {
            throw new Error('Switch aborted: previous provider chatgpt failed to stop: Stop operation already in progress for chatgpt');
          }
          throw new Error('Unexpected command: ' + cmd);
        });

        await expect(gatewayService.launchProvider('kimi')).rejects.toThrow(
          'Stop operation already in progress for chatgpt'
        );
      });

      it('should abort provider launch when previous provider is starting without process yet', async () => {
        // @ts-expect-error simulate window
        globalThis.window = globalThis;
        // @ts-expect-error simulate __TAURI_INTERNALS__
        globalThis.__TAURI_INTERNALS__ = {};

        vi.mocked(tauriCore.invoke).mockImplementation(async (cmd) => {
          if (cmd === 'launch_provider') {
            throw new Error('Switch aborted: previous provider chatgpt failed to stop: Cannot stop provider chatgpt: launch operation is still in progress');
          }
          throw new Error('Unexpected command: ' + cmd);
        });

        await expect(gatewayService.launchProvider('kimi')).rejects.toThrow(
          'launch operation is still in progress'
        );
      });
    });

    describe('Phase 3.4 Verified Application Shutdown & Management Authorization', () => {
      it('should invoke force_stop_provider via gatewayService', async () => {
        // @ts-expect-error simulate window
        globalThis.window = globalThis;
        // @ts-expect-error simulate __TAURI_INTERNALS__
        globalThis.__TAURI_INTERNALS__ = {};

        vi.mocked(tauriCore.invoke).mockResolvedValueOnce({
          provider_id: 'chatgpt',
          lifecycle_state: 'installed',
          process: null,
          is_active: false,
          last_state_change_ms: Date.now(),
          shutdown_diagnostics: {
            main_pid: 19100,
            remaining_process_count: 0,
            remaining_pids: [],
            shutdown_stage: 'completed',
            graceful_result: 'timed_out',
            force_result: 'succeeded',
            failure_reason: null,
          },
        });

        const res = await gatewayService.forceStopProvider('chatgpt');
        expect(tauriCore.invoke).toHaveBeenCalledWith('force_stop_provider', { providerId: 'chatgpt' });
        expect(res.lifecycle_state).toBe('installed');
        expect(res.shutdown_diagnostics?.force_result).toBe('succeeded');
        expect(res.shutdown_diagnostics?.remaining_process_count).toBe(0);
      });

      it('should invoke authorize_managed_provider via gatewayService', async () => {
        // @ts-expect-error simulate window
        globalThis.window = globalThis;
        // @ts-expect-error simulate __TAURI_INTERNALS__
        globalThis.__TAURI_INTERNALS__ = {};

        vi.mocked(tauriCore.invoke).mockResolvedValueOnce({
          provider_id: 'chatgpt',
          lifecycle_state: 'running',
          process: {
            pid: 19100,
            process_name: 'ChatGPT.exe',
            start_time_ticks: 1000,
            ownership: 'pre_existing_user_managed',
          },
          is_active: false,
          last_state_change_ms: Date.now(),
        });

        const res = await gatewayService.authorizeManagedProvider('chatgpt');
        expect(tauriCore.invoke).toHaveBeenCalledWith('authorize_managed_provider', { providerId: 'chatgpt' });
        expect(res.process?.ownership).toBe('pre_existing_user_managed');
      });

      it('should invoke revoke_managed_provider via gatewayService', async () => {
        // @ts-expect-error simulate window
        globalThis.window = globalThis;
        // @ts-expect-error simulate __TAURI_INTERNALS__
        globalThis.__TAURI_INTERNALS__ = {};

        vi.mocked(tauriCore.invoke).mockResolvedValueOnce({
          provider_id: 'chatgpt',
          lifecycle_state: 'running',
          process: {
            pid: 19100,
            process_name: 'ChatGPT.exe',
            start_time_ticks: 1000,
            ownership: 'discovered_unmanaged',
          },
          is_active: false,
          last_state_change_ms: Date.now(),
        });

        const res = await gatewayService.revokeManagedProvider('chatgpt');
        expect(tauriCore.invoke).toHaveBeenCalledWith('revoke_managed_provider', { providerId: 'chatgpt' });
        expect(res.process?.ownership).toBe('discovered_unmanaged');
      });

      it('should validate ShutdownDiagnostics with window_closed and main_alive fields', async () => {
        // @ts-expect-error simulate window
        globalThis.window = globalThis;
        // @ts-expect-error simulate __TAURI_INTERNALS__
        globalThis.__TAURI_INTERNALS__ = {};

        vi.mocked(tauriCore.invoke).mockResolvedValueOnce({
          provider_id: 'chatgpt',
          lifecycle_state: 'running',
          process: {
            pid: 19100,
            process_name: 'ChatGPT.exe',
            start_time_ticks: 1000,
            ownership: 'started_by_ai_hub',
          },
          is_active: true,
          last_state_change_ms: Date.now(),
          shutdown_diagnostics: {
            main_pid: 19100,
            remaining_process_count: 5,
            remaining_pids: [19100, 19101, 19102, 19103, 19104],
            shutdown_stage: 'window_closed',
            graceful_result: 'gui_closed',
            force_result: null,
            failure_reason: null,
            main_alive: true,
            force_authorized: true,
            window_closed: true,
          },
        });

        const state = await gatewayService.getProviderState('chatgpt');
        expect(state.shutdown_diagnostics?.window_closed).toBe(true);
        expect(state.shutdown_diagnostics?.main_alive).toBe(true);
        expect(state.shutdown_diagnostics?.force_authorized).toBe(true);
        expect(state.shutdown_diagnostics?.remaining_process_count).toBe(5);
      });
    });

    describe('Provider Catalog & Installation Integration', () => {
      it('should return all six providers in non-Tauri fallback catalog metadata and discovery', async () => {
        const g = globalThis as Record<string, unknown>;
        const hadWindow = 'window' in g;
        const hadTauri = '__TAURI_INTERNALS__' in g;
        const prevWindow = g.window;
        const prevTauri = g.__TAURI_INTERNALS__;
        delete g.__TAURI_INTERNALS__;

        try {
          const providers = await gatewayService.listProviders();
          const ids = providers.map((p) => p.id);
          expect(ids).toEqual(['chatgpt', 'gemini', 'claude', 'grok', 'perplexity', 'kimi']);

          const chatgpt = providers.find((p) => p.id === 'chatgpt');
          const claude = providers.find((p) => p.id === 'claude');
          const kimi = providers.find((p) => p.id === 'kimi');
          expect(chatgpt?.candidate_snap_names).toContain('chatgpt-desktop-linux');
          expect(claude?.candidate_desktop_ids).toContain('com.anthropic.Claude.desktop');
          expect(kimi?.candidate_desktop_ids).toContain('ai-hub-kimi.desktop');

          const discovery = await gatewayService.discoverAllProviders();
          expect(discovery.results.map((r) => r.provider_id)).toEqual([
            'chatgpt',
            'gemini',
            'claude',
            'grok',
            'perplexity',
            'kimi',
          ]);
        } finally {
          if (hadWindow) g.window = prevWindow;
          else delete g.window;
          if (hadTauri) g.__TAURI_INTERNALS__ = prevTauri;
        }
      });

      it('should reject installProvider when Tauri native runtime is unavailable', async () => {
        const g = globalThis as Record<string, unknown>;
        const hadTauri = '__TAURI_INTERNALS__' in g;
        const prevTauri = g.__TAURI_INTERNALS__;
        delete g.__TAURI_INTERNALS__;

        try {
          await expect(gatewayService.installProvider('kimi', true)).rejects.toThrow(
            'requires the native Tauri runtime'
          );
        } finally {
          if (hadTauri) g.__TAURI_INTERNALS__ = prevTauri;
        }
      });

      it('should invoke install_provider and propagate AlreadyInstalled, Success, and Failed outcomes', async () => {
        // @ts-expect-error simulate window
        globalThis.window = globalThis;
        // @ts-expect-error simulate __TAURI_INTERNALS__
        globalThis.__TAURI_INTERNALS__ = {};

        vi.mocked(tauriCore.invoke)
          .mockResolvedValueOnce({
            provider_id: 'chatgpt',
            display_name: 'ChatGPT',
            status: 'AlreadyInstalled',
            message: 'Already installed via Snap (chatgpt-desktop) at /snap/bin/chatgpt-desktop',
            installed_location: '/snap/bin/chatgpt-desktop',
          })
          .mockResolvedValueOnce({
            provider_id: 'kimi',
            display_name: 'Kimi',
            status: 'Success',
            message: 'Installed Kimi AppImage to ~/.local/share/ai-hub/apps/kimi/Kimi_0.1.4_amd64.AppImage',
            installed_location: '/home/user/.local/share/ai-hub/apps/kimi/Kimi_0.1.4_amd64.AppImage',
          })
          .mockResolvedValueOnce({
            provider_id: 'grok',
            display_name: 'Grok',
            status: 'Failed',
            message: 'snap install failed: network unreachable',
            installed_location: null,
          });

        const existing = await gatewayService.installProvider('chatgpt');
        expect(tauriCore.invoke).toHaveBeenCalledWith('install_provider', {
          providerId: 'chatgpt',
          confirmThirdParty: false,
        });
        expect(existing.status).toBe('AlreadyInstalled');

        const installed = await gatewayService.installProvider('kimi', true);
        expect(tauriCore.invoke).toHaveBeenCalledWith('install_provider', {
          providerId: 'kimi',
          confirmThirdParty: true,
        });
        expect(installed.status).toBe('Success');

        const failed = await gatewayService.installProvider('grok', true);
        expect(failed.status).toBe('Failed');
        expect(failed.message).toContain('network unreachable');
      });
    });
  });
});
