# AI-Hub System Architecture Specification

## 1. Executive Summary & Vision

**AI-Hub** is a native, high-performance **AI Desktop Gateway, Application Lifecycle Manager, and System Resource Monitor**.

Modern AI power users and software engineers frequently rely on multiple specialized AI desktop applications—such as OpenAI ChatGPT, Anthropic Claude, Google Gemini, xAI Grok, Perplexity AI, and Moonshot AI Kimi. However, modern AI desktop applications are primarily built on Electron or Chromium shells, each consuming between 350 MB and 1.5 GB of system memory, alongside lingering GPU helpers, audio daemons, and crashpad handlers. Running several of these applications concurrently degrades system responsiveness, especially on machines with 8 GB to 16 GB of RAM, and is prohibitive on 4 GB systems.

AI-Hub addresses this operational bottleneck by serving as a unified native desktop control plane. Rather than acting as a chatbot, web scraper, or API proxy, AI-Hub provides:
1. **Deterministic Application Discovery**: Automatic detection of registered Microsoft Store packages, Windows registry entries, Linux Snaps, official APT packages (`claude-desktop`), per-user AppImages (`Kimi_0.1.4_amd64.AppImage`), and XDG `.desktop` entries across 6 major AI desktop providers.
2. **Coordinated Lifecycle Control**: Explicit launching, graceful window closure, controlled force termination, and serialized switching between providers.
3. **Resource Saver Mode**: Single-application enforcement that serializes application usage, ensuring only one heavy AI client executes at a time while preserving user state.
4. **Anti-PID-Reuse Process Tracking**: Tracking anchored by 64-bit OS process creation timestamps to eliminate process identification errors caused by PID recycling.
5. **Zero API Key / Zero Proxy Architecture**: Preserves official desktop vendor authentication, local storage, and desktop-only features without handling credentials or intercepting prompt payloads.

---

## 2. High-Level System Architecture

AI-Hub employs a hybrid native architecture: a lightweight React/TypeScript interface rendered inside a Tauri v2 webview shell, backed by an asynchronous Rust engine interacting with operating system kernel primitives.

```text
┌────────────────────────────────────────────────────────────────────────┐
│                   React 18 Desktop User Interface                      │
│                  (Vite / TypeScript / Lucide Icons)                    │
│                                                                        │
│   ┌───────────────────┐  ┌───────────────────┐  ┌───────────────────┐  │
│   │ Gateway Dashboard │  │ Resource Monitor  │  │ Settings & Policy │  │
│   └─────────┬─────────┘  └─────────┬─────────┘  └─────────┬─────────┘  │
└─────────────┼──────────────────────┼──────────────────────┼────────────┘
              │                      │                      │
              ▼                      ▼                      ▼
┌────────────────────────────────────────────────────────────────────────┐
│              Tauri v2 Native Desktop Inter-Process Shell               │
│                   Strongly Typed IPC Command Layer                     │
└────────────────────────────────────┬───────────────────────────────────┘
                                     │
                                     ▼
┌────────────────────────────────────────────────────────────────────────┐
│                          Rust Backend Core                             │
│                                                                        │
│  ┌───────────────────────┐                  ┌───────────────────────┐  │
│  │   Provider Registry   │                  │  AppLifecycleManager  │  │
│  │  (6 Provider Catalog) │                  │ (Serialized Switcher) │  │
│  └───────────┬───────────┘                  └───────────┬───────────┘  │
│              │                                          │              │
│              └─────────────────────┬────────────────────┘              │
│                                    │                                   │
│                                    ▼                                   │
│                     ┌─────────────────────────────┐                    │
│                     │ RuntimePlatform Abstraction │                    │
│                     └──────────────┬──────────────┘                    │
│                                    │                                   │
│            ┌───────────────────────┴───────────────────────┐            │
│            ▼                                               ▼            │
│  ┌───────────────────────────┐               ┌──────────────────────────┐│
│  │      Windows Runtime      │               │      Linux Runtime       ││
│  │  - Win32 ToolHelp32 Snap  │               │  - Snap Engine Query     ││
│  │  - OpenProcess / Times    │               │  - /proc/PID Inspection  ││
│  │  - PostMessageW(WM_CLOSE) │               │  - POSIX SIGTERM/SIGKILL ││
│  │  - AppExecutionAlias Lnk  │               │  - /proc/meminfo Parser  ││
│  │  - GlobalMemoryStatusEx   │               │                          ││
│  └─────────┬─────────────────┘               └───────────┬──────────────┘│
└────────────┼─────────────────────────────────────────────┼───────────────┘
             │                                             │
             ▼                                             ▼
┌────────────────────────────────────────────────────────────────────────┐
│                       Host Operating System                            │
│  [ChatGPT]    [Claude]    [Gemini]    [Grok]    [Perplexity]    [Kimi] │
└────────────────────────────────────────────────────────────────────────┘
```

---

## 3. Subsystem Decomposition & Boundaries

### 3.1. Frontend Presentation Layer (`apps/desktop/src`)

- **Role**: Pure reactive presentation and user intent dispatch.
- **Key Modules**:
  - `GatewayDashboard.tsx`: Renders the multi-card provider grid, real-time lifecycle status badges, in-app **Install** action for missing providers, resource consumption gauges, and action triggers (Launch, Stop, Force Stop, Switch, Authorize).
  - `UIProvider.tsx`: React context holding application state, settings, discovery snapshots, and polling timers.
  - `services/gateway.ts`: Strongly typed client wrapper invoking Tauri IPC commands (`list_providers`, `launch_provider`, `stop_provider`, `force_stop_provider`, `switch_provider`, `install_provider`, `reconcile_provider_states`, `get_system_resources`, `authorize_managed_provider`, `revoke_managed_provider`).
- **Architectural Invariant**: The UI never fabricates lifecycle states, never calculates or guesses process termination, never executes shell commands, and never manipulates raw operating system PIDs directly.

### 3.2. Tauri IPC Boundary (`apps/desktop/src-tauri/src/commands`)

- **Role**: Validates, deserializes, and dispatches UI requests to the underlying Rust lifecycle manager.
- **Exposed Commands**:
  - `list_providers`: Returns catalog of 6 registered providers with metadata, colors, and candidate executable patterns.
  - `get_provider_state`: Returns current `ManagedApplication` state for a specific provider.
  - `reconcile_provider_states`: Scans host OS, reconciles running states against active tracking records, and detects external closes.
  - `launch_provider`: Initiates launch sequence (with automatic switching if Resource Saver is enforced).
  - `stop_provider`: Requests graceful shutdown within configured timeout.
  - `force_stop_provider`: Requests immediate termination if allowed by policy.
  - `switch_provider`: Executes coordinated serialized shutdown of active provider followed by launch of target provider.
  - `discover_providers` / `discover_all_providers`: Discovers installed applications across all registered providers.
  - `install_provider`: Checks existing installation state first (`AlreadyInstalled` if present) and invokes the active platform installer backend for missing providers.
  - `get_system_resources`: Returns real-time RAM and swap metrics.
  - `authorize_managed_provider`: Explicitly grants managed lifecycle authority over a pre-existing external process.
  - `revoke_managed_provider`: Revokes managed authority over a process.
  - `get_runtime_settings` / `update_runtime_settings`: Manages runtime policy (Resource Saver mode, timeout durations, force kill permission).

### 3.3. Application Lifecycle Manager (`apps/desktop/src-tauri/src/manager`)

- **Role**: Core orchestration engine and single source of truth for process state transitions, concurrency locking, and policy enforcement.
- **Key Mechanisms**:
  - **Concurrency Serialization**: An atomic flag (`is_switching`) and write locks prevent overlapping lifecycle operations, race conditions, and duplicate launches.
  - **State Machine Reconciliation**: Ambient discovery scans query the OS without mutating verified in-flight transitions (e.g., an app in `Starting` or `Stopping` state is protected against stale reconciliation overwrites).
  - **Authorization Persistence**: When a user authorizes a pre-existing external process for AI-Hub lifecycle management, the authorization record (`ProviderId`, `PID`, `start_time_ticks`, `executable_path`, timestamp) is persisted to local application storage (`%LOCALAPPDATA%\ai-hub\managed_authorizations.json` on Windows; `~/.config/ai-hub/managed_authorizations.json` on Linux).

### 3.4. Provider Catalog & Registry (`apps/desktop/src-tauri/src/registry`)

- **Role**: In-memory catalog defining the 6 supported AI providers:
  1. **ChatGPT**: OpenAI desktop application.
  2. **Claude**: Anthropic Claude desktop application.
  3. **Gemini**: Google Gemini desktop application.
  4. **Grok**: xAI Grok desktop application (community build by AnRkey).
  5. **Perplexity**: Perplexity AI desktop application (Comet).
  6. **Kimi**: Moonshot AI Kimi desktop application.
- **Attributes per Provider**: Unique `ProviderId`, display name, vendor, accent color, candidate executable names, main process executable names, Windows registry uninstall keys, and Linux Snap package identifiers.

### 3.5. OS Platform Runtime Layer (`apps/desktop/src-tauri/src/runtime`)

- **Role**: Encapsulates all operating system kernel calls behind the unified `RuntimePlatform` trait.
- **Implementations**:
  - `WindowsRuntime` (`runtime/windows.rs`): Native Win32 implementation utilizing `CreateToolhelp32Snapshot`, `Process32FirstW`/`Process32NextW`, `OpenProcess`, `GetProcessTimes`, `QueryFullProcessImageNameW`, `EnumWindows`, `PostMessageW(WM_CLOSE)`, `TerminateProcess`, and `GlobalMemoryStatusEx`.
  - `LinuxRuntime` (`runtime/linux.rs`): Native Linux implementation utilizing `/proc/<PID>/stat`, `/proc/<PID>/cmdline`, Snap discovery, `.desktop` / AppImage validation, POSIX signals (`SIGTERM`, `SIGKILL`), and `/proc/meminfo`.

### 3.6. Cross-Platform Installer & Linux AppImage Subsystem (`apps/desktop/src-tauri/src/installer` & `bin/`)

- **Role**: Standalone CLI installer (`ai-hub-installer`) and Linux AppImage bootstrapper (`ai-hub-appimage`) delivering interactive and automated deployment of supported desktop AI clients and AI-Hub itself.
- **Components**:
  - `InstallerCatalog`: Source specifications for Windows (Microsoft Store, direct Google HTTPS, community GitHub release) and Linux (Snap packages for ChatGPT/Gemini/Grok/Perplexity, official Anthropic signed APT repo for Claude Desktop, and direct HTTPS AppImage for Kimi).
  - `SecurityValidator`: Enforces HTTPS port 443, SSRF loopback/private IP blocking, PE/ELF64 header verification, Windows Authenticode & Linux GPG fingerprint checks, and scoped third-party consent gates.
  - `InstallerOrchestrator`: Sequences detection, user selection, installation planning, execution, verification, and non-root GUI launch.
  - `InstallerUI` (`installer/ui/`): ANSI TrueColor cyberpunk interactive terminal interface with Linux raw-mode CRLF frame normalization (`selection.rs`) and display-width column alignment (`terminal_display_width()`).
  - `Linux AppImage Bootstrap` (`appimage_bootstrap.rs`, `appimage_state.rs`): Handles first-run terminal spawning, exclusive `install.lock` coordination, `sudo`/`pkexec` elevation strictly for system packages, atomic `~/.local/bin/ai-hub` + `.desktop` + state JSON installation, and direct subsequent GUI launches as the regular user.

---

## 4. Formal Lifecycle State Machine

Each managed application exists in one of nine explicit, mutually exclusive states:

```text
                  ┌───────────────┐
                  │ NotInstalled  │
                  └───────┬───────┘
                          │ Package / binary discovered
                          ▼
                  ┌───────────────┐
                  │   Installed   │◀─────────────────────────┐
                  └───────┬───────┘                          │
                          │ User triggers Launch             │
                          ▼                                  │
                  ┌───────────────┐                          │
                  │   Starting    │                          │
                  └───────┬───────┘                          │
                          │ Process spawn verified + adopted │
                          ▼                                  │
                  ┌───────────────┐                          │
      ┌──────────▶│    Running    │                          │
      │           └───────┬───────┘                          │
      │                   │ Graceful stop or switch          │
      │                   ▼                                  │
      │           ┌───────────────┐                          │
      │           │   Stopping    │                          │
      │           └───────┬───────┘                          │
      │                   │ Clean exit verified              │
      │                   ├──────────────────────────────────┘
      │                   │ Timeout + force termination failed
      │                   ▼
      │           ┌───────────────┐
      └───────────┤     Error     │
  Retry or resume └───────────────┘
```

### Lifecycle States Defined

| State | Semantic Meaning | Process Association |
|---|---|---|
| `not_installed` | Application executable or package is absent from the host system. | None |
| `installed` | Executable or package detected on the system and ready for launch. | None |
| `ready` | Executable validated and ready for immediate invocation. | None |
| `starting` | Process invocation initiated; awaiting process spawn or child adoption. | Pending / Transient |
| `running` | Process verified alive, validated by PID creation ticks, actively tracked. | Verified `ProcessIdentity` |
| `stopping` | Graceful shutdown requested; awaiting window close or exit within timeout. | Verified `ProcessIdentity` |
| `switching` | Serialized transition underway (stopping active provider -> launching target). | Transitional |
| `error` | Lifecycle transition failed (e.g., launch failure, uncooperative process). | Optional diagnostics |
| `unknown` | State pending initial discovery or transient operating system read error. | None |

---

## 5. Process Lifecycle Engineering & Safety

### 5.1. The Process Identity Hazard: PID Reuse Prevention

Operating systems assign process IDs (PIDs) using non-cryptographic recycling counters. On active workstations, a PID assigned to a terminating application can be reassigned to an unrelated program within milliseconds.

To prevent sending shutdown signals or termination commands to unrelated applications:
1. When AI-Hub spawns or adopts a process, it captures the **64-bit creation timestamp**:
   - On Windows: The `ftCreationTime` member from `GetProcessTimes` represented in 100-nanosecond `FILETIME` ticks (`start_time_ticks`).
   - On Linux: The 22nd token in `/proc/<PID>/stat` (`starttime` in jiffies).
2. During every subsequent lifecycle query, shutdown request, or force termination, AI-Hub queries the current process's creation ticks.
3. If the PID exists but its creation timestamp differs from the recorded value, AI-Hub flags a `PID Reuse Detected` hazard, immediately disclaims ownership, and aborts destructive operations.

### 5.2. Electron Multi-Process Fleet Management

Desktop AI applications built on Electron (such as ChatGPT, Claude, and Kimi) spawn multiple auxiliary processes:
- Main browser process (top-level window owner)
- Crashpad handler (`crashpad_handler.exe`, `chrome_crashpad_handler.exe`)
- Utility and GPU processes (`--type=gpu-process`, `--type=utility`)
- Renderer processes (`--type=renderer`)

AI-Hub's process manager incorporates specialized filters:
1. **Helper Process Exclusion**: Examines executable image paths and command-line arguments to distinguish auxiliary helpers from the main browser process.
2. **Fleet Discovery**: When tracking or terminating an owned process, AI-Hub queries the complete process tree (`ToolHelp32` snapshot parent-child graph) to enumerate all verified companion processes belonging to that application instance.
3. **Companion Adoption**: For applications like Google Gemini that use an external bootstrapper (`GeminiAppLauncher.exe`), AI-Hub tracks the launcher and transparently adopts the spawned main application process.

### 5.3. Two-Stage Shutdown Architecture

```text
User Request / Switch Policy
           │
           ▼
[Stage 1: Graceful Window Close]
   - Windows: EnumWindows -> PostMessageW(hwnd, WM_CLOSE, 0, 0)
   - Linux:   kill(pid, SIGTERM)
   - Start graceful countdown timer (default: 5s, configurable 1-60s)
           │
           ├───────────────────────────────┐
           ▼                               ▼
    [Process Exits]                [Timeout Expires]
           │                               │
           ▼                               ▼
[Stage 2: Verification]            [Policy Check: allow_force_termination]
   - Verify PID dead                      │
   - Verify fleet dead                    ├───────────────┬───────────────┐
           │                              ▼               ▼               ▼
           ▼                         [Disabled]       [Enabled]      [Unmanaged]
    [State -> Installed]                  │               │               │
                                          ▼               ▼               ▼
                                    [State -> Error] [Stage 3: Force] [Abort]
                                    (Main alive)     - TerminateProcess
                                                     - Verify dead
                                                          │
                                                          ▼
                                                   [State -> Installed]
```

---

## 6. Resource Saver Mode Specification

### 6.1. Problem Statement

Multiple running AI desktop clients consume gigabytes of physical RAM and dedicated VRAM even when idle in the background. In addition, background sync daemons and Electron renderers periodically wake up the CPU, impacting laptop battery life and responsiveness.

### 6.2. Modes of Operation

1. **Enforced Mode (`resource_saver_mode: true`, Default)**:
   - Enforces a strict single-active-application policy.
   - When a user requests to launch Provider B while Provider A is running:
     1. Concurrency lock (`is_switching`) is acquired.
     2. Provider A transitions to `stopping`.
     3. Graceful shutdown message (`WM_CLOSE` / `SIGTERM`) is dispatched to Provider A.
     4. Process manager awaits exit verification within `graceful_shutdown_timeout_secs`.
     5. If Provider A terminates cleanly, Provider B is launched and transitions to `starting` -> `running`.
     6. **Safeguard**: If Provider A fails to terminate (e.g., unsaved user draft or timeout expiration with force kill disabled), the switch is safely aborted, Provider A remains reported as running or uncooperative, and Provider B is not launched.
2. **Advisory Mode (`resource_saver_mode: false`)**:
   - Allows concurrent execution of multiple AI desktop clients.
   - The UI displays real-time memory usage and flags high-pressure warnings when available system RAM drops below critical thresholds.

---

## 7. Security Architecture & Threat Model

| Threat | Mitigation Mechanism | Implementation |
|---|---|---|
| **Accidental Kill of Unrelated Programs** | PID creation tick validation; ownership categorization; prohibition of `killall` / `pkill`. | `runtime/windows.rs`, `runtime/linux.rs` |
| **Tampered Installer Binaries** | WinVerifyTrust Authenticode signature validation; PE header parsing; machine type check. | `installer/security.rs`, `authenticode.rs` |
| **SSRF via Installer Redirects** | Strict rejection of loopback, private, carrier-grade NAT, and link-local IP addresses. | `installer/security.rs` |
| **Unverified Community Builds** | Explicit scoped consent required before executing third-party distributions (Grok). | `installer/security.rs`, `orchestrator.rs` |
| **Privilege Escalation** | AI-Hub operates strictly within user-space permissions; does not bypass UAC or SmartScreen. | Native execution model |
| **Credential & Privacy Exposure** | Zero storage, logging, or proxying of API keys, session tokens, or user chat payloads. | Complete gateway architecture |
