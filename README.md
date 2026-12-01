<p align="center">
  <img src="apps/desktop/src-tauri/icons/128x128.png" width="96" height="96" alt="AI-Hub Logo" />
</p>

# AI-Hub

### Native AI Desktop Gateway, Application Lifecycle Manager, and Resource Monitor

<p align="center">
  <strong>One native control center. Six desktop AI providers. Zero wasted RAM.</strong><br>
  A high-assurance desktop application lifecycle manager, resource monitor, and serialized switcher built for systems where every gigabyte matters.
</p>

<p align="center">
  <a href="https://github.com/Darkwarrior10110/ai-hub/releases/latest"><img src="https://img.shields.io/badge/release-v0.1.0-blue?style=flat-square" alt="Release v0.1.0"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-green?style=flat-square" alt="License: MIT"></a>
  <a href="https://www.rust-lang.org/"><img src="https://img.shields.io/badge/rust-1.77.2%2B-orange?style=flat-square&logo=rust" alt="Rust"></a>
  <a href="https://v2.tauri.app/"><img src="https://img.shields.io/badge/tauri-v2.0.0-24C8DB?style=flat-square&logo=tauri" alt="Tauri v2"></a>
  <a href="https://react.dev/"><img src="https://img.shields.io/badge/react-18.3.1-61DAFB?style=flat-square&logo=react" alt="React 18"></a>
  <a href="https://www.typescriptlang.org/"><img src="https://img.shields.io/badge/typescript-5.5.3-3178C6?style=flat-square&logo=typescript" alt="TypeScript"></a>
  <a href="#testing-and-verification"><img src="https://img.shields.io/badge/rust__tests-305%20passed-brightgreen?style=flat-square" alt="Rust Tests: 305 Passed"></a>
  <a href="#testing-and-verification"><img src="https://img.shields.io/badge/vitest-39%20passed-brightgreen?style=flat-square" alt="Vitest: 39 Passed"></a>
  <a href="#installation-and-quick-start"><img src="https://img.shields.io/badge/platform-Windows%2011%20%7C%20Linux-lightgrey?style=flat-square" alt="Platform: Windows 11 & Linux"></a>
</p>

<p align="center">
  <a href="#project-overview"><strong>Overview</strong></a> ·
  <a href="#application-screenshots-and-interface-specification"><strong>Screenshots</strong></a> ·
  <a href="#feature-showcase"><strong>Features</strong></a> ·
  <a href="#supported-providers"><strong>Supported Providers</strong></a> ·
  <a href="#system-architecture"><strong>Architecture</strong></a> ·
  <a href="#process-lifecycle-engineering"><strong>Lifecycle Engineering</strong></a> ·
  <a href="#resource-saver"><strong>Resource Saver</strong></a> ·
  <a href="#installation-and-quick-start"><strong>Installation</strong></a> ·
  <a href="#development-setup"><strong>Development</strong></a> ·
  <a href="#testing-and-verification"><strong>Verification</strong></a> ·
  <a href="#security-and-privacy"><strong>Security</strong></a>
</p>

---

## Documentation Index

- [Project Overview](#project-overview)
- [Application Screenshots & Interface Specification](#application-screenshots-and-interface-specification)
- [Feature Showcase](#feature-showcase)
- [Supported Providers](#supported-providers)
- [System Architecture](#system-architecture)
- [Process Lifecycle Engineering](#process-lifecycle-engineering)
- [Resource Saver](#resource-saver)
- [Installation and Quick Start](#installation-and-quick-start)
- [Development Setup](#development-setup)
- [Testing and Verification](#testing-and-verification)
- [Security and Privacy](#security-and-privacy)
- [Project Roadmap](#project-roadmap)
- [Contributing](#contributing)
- [License and Acknowledgements](#license-and-acknowledgements)

---

## Project Overview

**AI-Hub** is a native desktop application lifecycle manager, system resource monitor, and multi-provider application switcher. It acts as an operational control plane for official AI desktop clients installed on your machine: **ChatGPT**, **Claude**, **Gemini**, **Grok**, **Perplexity**, and **Kimi**.

### The Operational Problem

Software engineers, researchers, and technical power users increasingly rely on multiple specialized AI desktop applications throughout their workday. However, nearly all official AI desktop clients are built on Electron or Chromium shells:
- Each running client consumes **400 MB to 1.5 GB** of resident memory.
- Auxiliary processes (crashpad handlers, GPU helpers, utility workers, and audio daemons) persist even when an application window is closed to the system tray.
- Running several AI applications concurrently leads to heavy paging, reduced system responsiveness, and rapid battery drain on 8 GB–16 GB workstations, making concurrent execution impractical on 4 GB systems.

### How AI-Hub Addresses the Bottleneck

AI-Hub bridges the gap between operating system process management and desktop AI workflows:
1. **Deterministic Discovery**: Automatically scans and registers installed desktop clients across Microsoft Store packages, Windows registry entries, and Linux Snaps.
2. **Coordinated Lifecycle Control**: Dispatches graceful window closures, monitors process fleets, and executes verified shutdown workflows without manual task manager hunting.
3. **Single-Instance Resource Saver Mode**: Automatically coordinates application usage so that launching a new AI client safely exits the previous active client, preserving RAM and preventing concurrent resource spikes.
4. **Anti-PID-Reuse Protection**: Pairs every process with its 64-bit creation timestamp (`GetProcessTimes` filetime ticks on Windows; `/proc/<PID>/stat` jiffies on Linux) to eliminate process identity errors caused by OS PID recycling.

> [!IMPORTANT]
> **What AI-Hub is NOT:**
> - It is **NOT** an AI chatbot or prompt generator.
> - It is **NOT** an LLM API aggregator (it does not require or collect API keys from OpenAI, Anthropic, Google, or xAI).
> - It is **NOT** a browser-based web wrapper or headless scraper.
> - It is a **native operating system control plane** managing official desktop applications directly on your workstation.

---

## Application Screenshots and Interface Specification

To ensure technical authenticity, AI-Hub distinguishes between actual terminal execution outputs, genuine UI layout specifications, and authentic production screenshots.

### 1. Authentic Terminal Installer Execution (`ai-hub-installer`)

The standalone Windows CLI installer provides interactive keyboard-driven selection, TrueColor ANSI gradients, and automated unattended flags:

```text
    █████╗ ██╗      ██╗  ██╗██╗   ██╗██████╗
   ██╔══██╗██║      ██║  ██║██║   ██║██╔══██╗
   ███████║██║█████╗███████║██║   ██║██████╔╝
   ██╔══██║██║╚════╝██╔══██║██║   ██║██╔══██╗
   ██║  ██║██║      ██║  ██║╚██████╔╝██████╔╝
   ╚═╝  ╚═╝╚═╝      ╚═╝  ╚═╝ ╚═════╝ ╚═════╝

   [ NEURAL INSTALLATION INTERFACE // v2.6 ]
   ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
       ENGINEERING WHAT COMES NEXT

━━━ [ ENVIRONMENT INITIALIZATION ] ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

[✓] Operating system detected: Windows 11 x86_64
[✓] Installer integrity check passed
[✓] Installation engine initialized

━━━ [ PROVIDER DETECTION ] ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

  ChatGPT        ALREADY INSTALLED  Discovered Microsoft Store package 'OpenAI.ChatGPT-Desktop'
  Claude         ALREADY INSTALLED  Discovered Microsoft Store package 'AnthropicPBC.Claude'
  Gemini         ALREADY INSTALLED  Discovered via Uninstall registry entry 'Gemini'
  Grok           ALREADY INSTALLED  Discovered via Uninstall registry entry 'Grok Desktop'
  Perplexity     ALREADY INSTALLED  Discovered via Uninstall registry entry 'Comet'
  Kimi           ALREADY INSTALLED  Discovered via Uninstall registry entry 'Kimi'

━━━ [ INSTALLATION REPORT ] ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
╭──────────────────────────────────────────────────────────────────────╮
│                      FINAL INSTALLATION REPORT                       │
├──────────────────────────────────────────────────────────────────────┤
│  Environment: Windows 11 (x86_64)                                    │
│  SUMMARY: 6 Providers Detected | 0 Failed | 0 Pending                │
│  AI-Hub Gateway: Launched desktop controller PID 3248                │
│╰──────────────────────────────────────────────────────────────────────╯
```

### 2. Desktop Gateway Dashboard Layout Specification

The Tauri v2 React desktop interface provides a high-density, dark-themed control center:

```text
┌──────────────────────────────────────────────────────────────────────────────────┐
│  AI-HUB GATEWAY              [RAM: 7.2 GB / 15.8 GB (45%)]   [Resource Saver: ON]│
├──────────────────────────────────────────────────────────────────────────────────┤
│                                                                                  │
│   ┌────────────────────┐  ┌────────────────────┐  ┌────────────────────┐         │
│   │  ChatGPT           │  │  Claude            │  │  Gemini            │         │
│   │  ● RUNNING         │  │  ○ INSTALLED       │  │  ○ INSTALLED       │         │
│   │  PID: 1860 (Owned) │  │  Anthropic PBC     │  │  Google LLC        │         │
│   │  [ STOP ] [SWITCH] │  │  [ LAUNCH ]        │  │  [ LAUNCH ]        │         │
│   └────────────────────┘  └────────────────────┘  └────────────────────┘         │
│                                                                                  │
│   ┌────────────────────┐  ┌────────────────────┐  ┌────────────────────┐         │
│   │  Grok Desktop      │  │  Perplexity (Comet)│  │  Kimi Assistant    │         │
│   │  ○ INSTALLED       │  │  ○ INSTALLED       │  │  ○ INSTALLED       │         │
│   │  Community Build   │  │  Perplexity AI     │  │  Moonshot AI       │         │
│   │  [ LAUNCH ]        │  │  [ LAUNCH ]        │  │  [ LAUNCH ]        │         │
│   └────────────────────┘  └────────────────────┘  └────────────────────┘         │
│                                                                                  │
├──────────────────────────────────────────────────────────────────────────────────┤
│  [✓] Verified Process Safety: Anti-PID-Reuse Active | ToolHelp32 Fleet Tracking  │
└──────────────────────────────────────────────────────────────────────────────────┘
```

### 3. Production Screenshot Specification Matrix

In accordance with strict verification standards, dummy captures (such as blank test PNGs) have been excluded from the release presentation. Contributors capturing official screenshot assets should follow this specification:

| View | Target File Path | Resolution | Description & Target State |
|---|---|---|---|
| **Gateway Dashboard** | `docs/assets/screenshots/dashboard_multi_provider.png` | 1280x800 | Full multi-provider grid showing active provider (Running) alongside installed clients. |
| **Resource Monitor** | `docs/assets/screenshots/resource_monitor_pressure.png` | 1280x800 | System RAM and swap gauges showing memory pressure warnings when capacity drops below 10%. |
| **Serialized Switching** | `docs/assets/screenshots/switching_dialog.png` | 1280x800 | Modal dialog confirming coordinated shutdown of Provider A and launch of Provider B. |
| **Shutdown Diagnostics** | `docs/assets/screenshots/shutdown_diagnostics.png` | 1280x800 | Transparent diagnostics card detailing surviving companion PIDs and uncooperative states. |
| **Terminal Installer** | `docs/assets/screenshots/cli_installer_menu.png` | 80x24 ANSI | Interactive keyboard selection menu with braille activity spinners. |

*Note: Maintainers capturing screenshots should launch the application via `npm --prefix apps/desktop run tauri dev` at 1280x800 resolution on Windows 11 with dark mode enabled.*

---

## Feature Showcase

### 1. Multi-Provider Management
Provides direct, unified lifecycle management for six major AI desktop clients: OpenAI ChatGPT, Anthropic Claude, Google Gemini, xAI Grok, Perplexity AI (Comet), and Moonshot AI Kimi. Each provider is modeled with dedicated candidate executable lists, uninstall registry keys, and platform-specific launch semantics.

### 2. Application Lifecycle Control
Governed by a formal nine-state lifecycle engine (`not_installed`, `installed`, `ready`, `starting`, `running`, `stopping`, `switching`, `error`, `unknown`). The frontend never fabricates lifecycle states; all transitions are validated by the Rust backend against kernel process tables.

### 3. Intelligent Process Discovery
Combines Windows registry inspection (`HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall`), Microsoft Store package query APIs, Windows `AppExecutionAlias` link resolution, and Linux Snap package inspection (`/usr/bin/snap list`). Generic keyword filters prevent false positive matches on unrelated applications.

### 4. Verified Shutdown
Closing an Electron window does not necessarily terminate background worker threads. AI-Hub dispatches standard window close messages (`WM_CLOSE` on Windows, `SIGTERM` on Linux) with a configurable timeout (1–60 seconds, default: 5s). If an application remains resident after timeout, transparent shutdown diagnostics report remaining PIDs rather than claiming false success.

### 5. Controlled Force Termination
Force termination (`TerminateProcess` / `SIGKILL`) is **strictly disabled by default** (`allow_force_termination: false`). It is permitted only when explicitly authorized by the user in settings and restricted strictly to owned (`StartedByAIHub`) or authorized (`PreExistingUserManaged`) PIDs. Indiscriminate `killall` or `pkill` operations are prohibited.

### 6. Application Switching
Seamlessly switch between providers with single-click ease. In Resource Saver mode, AI-Hub safely stops the active provider, confirms its exit, and only then launches the target provider. If the active application cannot stop safely (e.g., an unsaved prompt prevents exit), the switch safely aborts to protect user data.

### 7. Resource Monitoring
Samples total system memory, available memory, memory percentage, and swap space directly from kernel structures (`GlobalMemoryStatusEx` on Windows, `/proc/meminfo` on Linux). Displays immediate high-pressure alerts when available memory is critically low.

### 8. Resource Saver
Prevents concurrent resource bloat by serializing desktop client usage. Offers **Enforced Mode** (single active provider; stops active client before launching new client) and **Advisory Mode** (allows multiple concurrent clients with live resource telemetry).

### 9. Automated Provider Installation
A standalone Rust binary (`ai-hub-installer.exe`) with Authenticode verification, strict HTTPS enforcement (port 443 only), SSRF protection (rejection of loopback, private, and link-local destinations), PE executable header validation, and explicit user consent gates for third-party community distributions.

### 10. Cross-Platform Runtime Architecture
All OS-level interactions are decoupled behind a clean Rust `RuntimePlatform` trait, with production Win32 implementations for Windows and Snap/procfs implementations for Linux.

---

## Supported Providers

The following table documents verified capabilities implemented in the codebase:

| Provider | Detection | Launch | Shutdown | Installation |
|---|---|---|---|---|
| **ChatGPT** | ✓ Verified (Win Store) / ⚙ Implemented (Snap) | ✓ Verified (Store Protocol & Shell) | ✓ Verified (Two-stage `WM_CLOSE` + PID Ticks) | ✓ Verified (Store URI `9NT1R1C2HH7J` & Snap) |
| **Claude** | ✓ Verified (Win Store) / ⚙ Implemented (Snap) | ✓ Verified (Store Protocol & Shell) | ✓ Verified (Two-stage `WM_CLOSE` + Crashpad filter) | ✓ Verified (Store URI `9P6K58THS811` & Snap) |
| **Gemini** | ✓ Verified (Win Registry) / ⚙ Implemented (Snap) | ✓ Verified (`GeminiAppLauncher` adoption) | ✓ Verified (Two-stage `WM_CLOSE` + Fleet cleanup) | ✓ Verified (Google Authenticode HTTPS & Snap) |
| **Grok** | ✓ Verified (Win Registry) / ⚙ Implemented (Debian) | ✓ Verified (Direct Exe in LocalAppData) | ✓ Verified (Two-stage `WM_CLOSE` + PID Ticks) | ⚠ Verified (Requires `--confirm-unverified=grok`) |
| **Perplexity** | ✓ Verified (Win Registry) / ⚙ Implemented (Snap) | ✓ Verified (Direct Exe / Comet) | ✓ Verified (Two-stage `WM_CLOSE` + Fleet check) | ✓ Verified (Store URI `9P9XG917PWCJ` & Snap) |
| **Kimi** | ✓ Verified (Win Registry) / ⚙ Implemented (Snap) | ✓ Verified (Direct Exe in LocalAppData) | ✓ Verified (Two-stage `WM_CLOSE` + WebBridge cleanup) | ✓ Verified (Store URI `XPDDSNJVV005GV` & Snap) |

*Status Legend:*
- `✓ Verified`: Validated through real-world host execution and test suite assertions.
- `⚙ Implemented`: Implemented and covered by mocked unit tests; physical Linux hardware verification pending.
- `⚠ Scoped Consent`: Community distribution requiring explicit user authorization.

*Disclaimer: AI-Hub is an independent open-source project and is not affiliated with, sponsored by, or endorsed by OpenAI, Anthropic, Google, xAI, Perplexity AI, or Moonshot AI.*

---

## System Architecture

AI-Hub isolates responsibilities across five distinct layers: presentation, inter-process communication, lifecycle state management, platform runtime abstractions, and operating system process fleets.

```mermaid
graph TD
    subgraph UI ["Desktop User Interface (React 18 + TypeScript)"]
        Dashboard["Gateway Dashboard"]
        ResourceMon["Resource Monitor"]
        SettingsModal["Settings & Policy Modal"]
    end

    subgraph IPC ["Tauri v2 Inter-Process Bridge"]
        Commands["Typed Tauri Commands & Queries"]
    end

    subgraph Backend ["Rust Backend Core (app_lib)"]
        Mgr["AppLifecycleManager (State Machine)"]
        Reg["Provider Registry (6 Providers)"]
        Settings["RuntimeSettings & Policy"]
        Auth["Persisted Authorizations Store"]
    end

    subgraph InstallerSubsystem ["Installer Subsystem (CLI Binary & Orchestrator)"]
        CLI["ai-hub-installer CLI"]
        Orchestrator["InstallerOrchestrator"]
        Catalog["InstallerCatalog"]
        Security["SecurityValidator (SSRF / Authenticode)"]
    end

    subgraph Runtime ["Platform Abstraction (RuntimePlatform Trait)"]
        WinRuntime["Windows Runtime (Win32 APIs)"]
        LinuxRuntime["Linux Runtime (procfs / Snap)"]
    end

    subgraph OS ["Operating System Process Fleet"]
        ChatGPT["OpenAI ChatGPT"]
        Claude["Anthropic Claude"]
        Gemini["Google Gemini"]
        Grok["xAI Grok"]
        Perplexity["Perplexity Comet"]
        Kimi["Moonshot Kimi"]
    end

    Dashboard -->|IPC Dispatch| Commands
    ResourceMon -->|Poll Resources| Commands
    SettingsModal -->|Update Settings| Commands
    Commands --> Mgr
    Mgr --> Reg
    Mgr --> Settings
    Mgr --> Auth
    Mgr --> WinRuntime
    Mgr --> LinuxRuntime
    CLI --> Orchestrator
    Orchestrator --> Catalog
    Orchestrator --> Security
    WinRuntime --> OS
    LinuxRuntime --> OS
```

### Architectural Subsystems Explained

1. **React/TypeScript Frontend (`apps/desktop/src`)**: Reactive dashboard rendering provider cards, status badges, real-time memory gauges, and switching dialogs. Never guesses process states.
2. **Tauri Application Shell (`apps/desktop/src-tauri`)**: Fast, lightweight webview container providing strongly typed IPC boundaries between frontend TypeScript and backend Rust.
3. **Rust Application Lifecycle Manager (`app_manager.rs`)**: Single source of truth for application states, concurrency serialization locks, and policy enforcement.
4. **Provider Registry (`provider_registry.rs`)**: In-memory catalog defining executable names, registry keys, snap IDs, and vendor metadata for all 6 supported AI providers.
5. **Runtime Platform Abstraction (`runtime/traits.rs`)**: Rust `RuntimePlatform` trait abstracting discovery, process inspection, window closing, signal dispatch, and memory reading.
6. **Windows-Specific Process Management (`runtime/windows.rs`)**: Win32 implementation using `ToolHelp32` snapshot trees, `GetProcessTimes`, `PostMessageW(WM_CLOSE)`, and `GlobalMemoryStatusEx`.
7. **Linux-Specific Process Management (`runtime/linux.rs`, `snap.rs`)**: POSIX implementation using `/proc/<PID>/stat` parsing, `/proc/meminfo`, `/usr/bin/snap list`, and signals (`SIGTERM`, `SIGKILL`).
8. **Installer Orchestration (`installer/`)**: Standalone CLI installer engine featuring `InstallerOrchestrator`, `InstallerCatalog`, `SecurityValidator` (SSRF filter, PE header parser, Authenticode checks), and ANSI terminal UI.

For comprehensive details on system boundaries and data flow, see [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

---

## Process Lifecycle Engineering

The lifecycle of every managed application is engineered around a deterministic five-stage pipeline:

```text
  [1. Capture] ───▶ [2. Graceful Close] ───▶ [3. Controlled Force Termination]
                                                        │
  [5. State Reconciliation] ◀─── [4. Independent Verification] ◀┘
```

### 1. Capture (Temporal Process Identity)
When an application is launched or adopted, AI-Hub captures its numerical PID paired with its **64-bit creation timestamp** (`FILETIME` ticks via `GetProcessTimes` on Windows; field 22 `starttime` in `/proc/<PID>/stat` on Linux).

### 2. Graceful Close (`WM_CLOSE` / `SIGTERM`)
Closing a window is not necessarily equivalent to exiting an application. Many Electron clients minimize to the system notification area. AI-Hub dispatches standard top-level window close messages (`PostMessageW(WM_CLOSE)` on Windows, `SIGTERM` on Linux) and initiates a non-blocking countdown timer (1–60s).

### 3. Controlled Force Termination
If the graceful shutdown countdown expires and the application remains active:
- If `allow_force_termination` is `false` (default): Force termination is bypassed. The application transitions to `Error` state, preserving process tracking truthfully.
- If `allow_force_termination` is `true`: AI-Hub validates that the candidate PID's current creation ticks still match the recorded value. Only if the identity matches does it issue `TerminateProcess` or `SIGKILL`.

### 4. Independent Verification
AI-Hub continuously queries OS kernel structures (`ToolHelp32` / `/procfs`) rather than trusting window close events. It also inspects companion process fleets (GPU helpers, crashpad daemons) to confirm that auxiliary workers do not remain lingering as zombies.

### 5. State Reconciliation
Once the process exit is confirmed by the OS kernel, the state transitions to `Installed` and the PID is cleared. If termination fails, structured `ShutdownDiagnostics` (containing remaining PIDs and status codes) are surfaced to the UI.

### Why PID Creation Time Matters (Anti-PID-Reuse)
Operating systems recycle numerical PIDs rapidly. If an application terminates and the OS reassigns its PID to an unrelated program (e.g., an IDE or text editor), an unanchored lifecycle manager might kill the wrong application. Anchoring process identity with 64-bit creation ticks completely eliminates this hazard.

Read the full technical deep dive in [docs/architecture/PROCESS_LIFECYCLE.md](docs/architecture/PROCESS_LIFECYCLE.md).

---

## Resource Saver

Resource Saver manages desktop memory consumption across workstations with varying hardware profiles.

### Mode Comparison

| Mode | Behavior | Concurrency | RAM Optimization | Use Case |
|---|---|---|---|---|
| **Enforced Mode** *(Default)* | When a provider is launched, any currently active provider is gracefully closed. Launch proceeds only after verified termination. | Single active application | **Maximum**: Prevents multiple 1 GB+ Electron apps from running concurrently. | 4 GB to 16 GB RAM workstations; battery-saving on laptops. |
| **Advisory Mode** | Launches proceed without terminating running providers. Aggregated system memory and swap usage are monitored in real time. | Multiple concurrent applications | **Advisory**: Warns when available memory is critically low (< 10%). | High-end workstations (32 GB+ RAM) where users need simultaneous models. |

### Technical Limitations

- **Advisory Mode Limitations**: Does not restrict application concurrency. If a user launches multiple heavy clients simultaneously, physical RAM and swap will be consumed according to the applications' native demands. AI-Hub flags memory pressure warnings but does not forcefully throttle external processes.
- **Enforced Mode Limitations**: If an active application has an unsaved prompt or blocking dialog open, graceful shutdown may time out. If force termination is disabled (`allow_force_termination: false`), the serialized switch is safely aborted to protect user data, and the target application will not launch until the active application is resolved.

---

## Installation and Quick Start

### 1. Prerequisites

- **Windows**: Windows 11 or Windows 10 Version 1903+ (`x86_64` / AMD64).
- **Linux**: Debian 12/13, Ubuntu 22.04/24.04, Parrot OS 6/7, or equivalent with `snapd` enabled.
- **System Memory**: Minimum 4 GB RAM; 8 GB+ recommended.

### 2. Windows Installation

#### Method A: Automated PowerShell Bootstrapper
Run PowerShell as your standard user account from the repository root:

```powershell
# Interactive Cyberpunk CLI installer
.\install.ps1

# Install all supported providers automatically
.\install.ps1 --all --yes

# Perform a safe dry-run simulation
.\install.ps1 --dry-run --all
```

#### Method B: Standalone CLI Installer Binary
The pre-compiled installer executable is located in `dist\windows\ai-hub-installer.exe`:

```powershell
# Launch interactive installer interface
.\dist\windows\ai-hub-installer.exe

# Select and install specific providers
.\dist\windows\ai-hub-installer.exe --providers chatgpt,claude,gemini
```

### 3. Linux Setup

```bash
# Install required runtime dependencies (Debian/Ubuntu/Parrot)
sudo apt update && sudo apt install -y build-essential libgtk-3-dev libwebkit2gtk-4.1-dev libssl-dev snapd

# Install available providers via Snap
sudo snap install chatgpt-desktop claude-desktop gemini-desktop perplexity-desktop kimi-desktop
```

### 4. First Launch

To start the AI-Hub desktop gateway:
- **From Source**: Run `npm --prefix apps/desktop run tauri dev`.
- **From Packaged Binary**: Execute `dist\windows\app.exe`.

### 5. Provider Setup

1. On launch, AI-Hub automatically scans your system for registered providers.
2. Installed applications are highlighted with colored status badges and enabled **Launch** buttons.
3. If an application was running prior to launching AI-Hub, click **Authorize** on its card to supervise it, or leave it unmanaged.
4. Click **Rescan** at any time to refresh detection after installing new clients.

### 6. Troubleshooting

- **PowerShell Execution Policy**: If `install.ps1` is blocked, run `Set-ExecutionPolicy -Scope Process -ExecutionPolicy Bypass` before executing the script.
- **Microsoft Store Issues**: Ensure the `AppXSvc` and `ClipSVC` services are running.
- **Linux WebKit2GTK Display Artifacts**: Run with `WEBKIT_DISABLE_DMABUF_RENDERER=1 npm --prefix apps/desktop run tauri dev`.

Detailed guides:
- [Windows Installation Guide](docs/installation/WINDOWS_INSTALLATION.md)
- [Linux Setup Guide](docs/installation/LINUX_SETUP.md)

---

## Development Setup

All commands below are verified against repository configuration files:

### Prerequisites
- **Node.js**: v18.0.0+ (v20+ recommended)
- **npm**: v9.0.0+
- **Rust Toolchain**: 1.77.2+ (stable)
- **Cargo**: Included with Rust toolchain

### 1. Clone & Install Dependencies

```bash
git clone https://github.com/Darkwarrior10110/ai-hub.git
cd ai-hub

# Install frontend dependencies
npm --prefix apps/desktop install
```

### 2. Run in Development Mode

```bash
# Starts Vite dev server and launches the Tauri v2 native desktop window
npm --prefix apps/desktop run tauri dev
```

### 3. Run Verification Checks

```bash
# Frontend integration tests (Vitest)
npm --prefix apps/desktop test

# Frontend linting (ESLint)
npm --prefix apps/desktop run lint

# Rust compilation check across all targets
cargo check --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets

# Rust unit and integration test suite
cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml --lib

# Rust code formatting check
cargo fmt --check --manifest-path apps/desktop/src-tauri/Cargo.toml

# Rust Clippy linter
cargo clippy --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets -- -D warnings
```

### 4. Build Production Binaries

```bash
# Compile standalone Windows CLI installer binary
cargo build --release --bin ai-hub-installer --manifest-path apps/desktop/src-tauri/Cargo.toml

# Compile desktop gateway application binary
cargo build --release --bin app --manifest-path apps/desktop/src-tauri/Cargo.toml
```

Full developer instructions: [docs/development/DEVELOPMENT_GUIDE.md](docs/development/DEVELOPMENT_GUIDE.md).

---

## Testing and Verification

AI-Hub enforces rigorous test verification across all platform adapters and lifecycle contracts.

### Part A: Tests Executed During Current Release Verification

The following suites were executed directly against the current repository state:

| Test Suite | Tool / Command | Result | Duration | Scope |
|---|---|---|---|---|
| **Frontend Tests** | `npm --prefix apps/desktop test` | **39 passed** (100%) | 0.46s | Contracts, switching logic, reconciliation, error handling |
| **Rust Backend Tests** | `cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml --lib` | **305 passed** (0 failed, 1 ignored) | 11.10s | Win32/Linux lifecycle, anti-PID-reuse, fleet adoption |
| **Installer Dry-Run** | `.\dist\windows\ai-hub-installer.exe --dry-run -a` | **Verified** | 1.12s | 6/6 desktop providers detected on Windows 11 host |
| **Installer CLI Help** | `.\dist\windows\ai-hub-installer.exe --help` | **Verified** | 0.85s | Usage, flag definitions, and provider catalog verified |

```bash
$ cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml --lib
    Finished `test` profile [unoptimized + debuginfo] target(s) in 2.83s
     Running unittests src\lib.rs
test result: ok. 305 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 11.10s

$ npm --prefix apps/desktop test
 ✓ tests/GatewayLaunch.test.ts (39 tests) 14ms
 Test Files  1 passed (1)
      Tests  39 passed (39)
```

### Part B: Historical Live Integration Benchmarks

The following benchmarks represent end-to-end integration tests verified in prior project milestones:

- **Live Sequential Switching Test**: Sequential switching on Windows across Kimi -> ChatGPT -> Claude with verified companion process termination and zero PID reuse collisions.
- **Live Six-Provider Windows Lifecycle Test**: Full discovery, launch, tracking, and shutdown across all 6 desktop providers (ChatGPT, Claude, Kimi, Gemini, Perplexity Comet, Grok Desktop).

Read the complete test records in [docs/testing/TEST_RECORDS.md](docs/testing/TEST_RECORDS.md).

---

## Security and Privacy

AI-Hub is built on a defensive local-first engineering foundation:

1. **Zero Credential Collection**: AI-Hub does not act as an LLM proxy. It never requests, captures, stores, or transmits user API keys or account passwords.
2. **Targeted Process Ownership**: Only processes explicitly spawned by AI-Hub (`StartedByAIHub`) or explicitly authorized by the user (`PreExistingUserManaged`) are eligible for managed termination. Unmanaged external processes are strictly protected.
3. **SSRF-Hardened Network Operations**: The CLI installer enforces HTTPS on port 443 only and actively blocks loopback (`127.0.0.0/8`), private RFC 1918 spaces, carrier-grade NAT, and link-local destinations.
4. **Binary & Authenticode Integrity**: Direct downloads undergo MS-DOS `MZ` header checks, `PE\0\0` validation, machine architecture checks, and Windows Authenticode digital signature validation.
5. **Scoped Consent for Community Builds**: Community-maintained installers without enterprise corporate signatures (e.g., Grok Desktop by AnRkey) require explicit, provider-scoped user consent (`--confirm-unverified=grok`).
6. **Zero Telemetry**: AI-Hub contains no analytics beacons, tracking cookies, or remote telemetry reporting. Verified by codebase inspection: zero telemetry SDKs in `package.json` and `Cargo.toml`.

Detailed security documentation: [docs/security/SECURITY_MODEL.md](docs/security/SECURITY_MODEL.md) and [SECURITY.md](SECURITY.md).

---

## Project Roadmap

### Completed (v0.1.0)
- [x] Complete 6-provider discovery and registry (ChatGPT, Claude, Gemini, Grok, Perplexity, Kimi).
- [x] Win32 process management engine with ToolHelp32 fleet traversal and window messaging.
- [x] Anti-PID-reuse verification using 64-bit creation timestamps.
- [x] Serialized switching engine with atomic concurrency locking and Resource Saver modes.
- [x] Standalone Cyberpunk CLI installer (`ai-hub-installer`) with Authenticode & SSRF validation.
- [x] PowerShell automated deployment bootstrapper (`install.ps1`).
- [x] 305 Rust unit and integration tests; 39 Vitest frontend tests.

### In Progress
- [ ] Automated background update check for installed provider binaries.
- [ ] Extended Linux desktop integration (`.desktop` entry parser for custom local installs).
- [ ] System tray minimization option for the AI-Hub desktop gateway itself.

### Planned
- [ ] Native macOS runtime adapter utilizing Mach kernel process inspection and AppleScript window events.
- [ ] Per-provider CPU and VRAM telemetry graphs over time.
- [ ] Customizable provider hotkeys for rapid desktop switching.

---

## Contributing

Contributions are warmly welcomed! Please review our [Contribution Guidelines](CONTRIBUTING.md) and [Code of Conduct](CODE_OF_CONDUCT.md) before opening issues or submitting pull requests.

1. Fork the repository.
2. Create a feature branch: `git checkout -b feat/my-new-feature`
3. Commit your changes: `git commit -m 'feat: add support for custom provider executable path'`
4. Verify with test suites: `npm --prefix apps/desktop test && cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml --lib`
5. Push to your branch: `git push origin feat/my-new-feature`
6. Open a Pull Request using our [PR Template](.github/pull_request_template.md).

---

## License and Acknowledgements

This project is licensed under the **MIT License** — see the [LICENSE](LICENSE) file for details.

### Third-Party Acknowledgements
- [Tauri](https://v2.tauri.app/) — Native desktop application framework.
- [React](https://react.dev/) & [Vite](https://vite.dev/) — Fast frontend development environment.
- [Lucide Icons](https://lucide.dev/) — Crisp, consistent icon library.
- [Crossterm](https://github.com/crossterm-rs/crossterm) — Cross-platform terminal manipulation for the CLI installer.
- [windows-sys](https://github.com/microsoft/windows-rs) — Low-level Win32 bindings.

---

<p align="center">
  <strong>AI-Hub — Engineered for resource-conscious AI workflows.</strong><br>
  <sub>Maintained by <a href="https://github.com/Darkwarrior10110">Darkwarrior10110</a> and the open-source community.</sub>
</p>
