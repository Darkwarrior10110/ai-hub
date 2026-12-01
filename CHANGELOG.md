# Changelog

All notable changes to the **AI-Hub** project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

---

## [0.1.0] - 2026-11-26

### Initial Public Release

This marks the first production-ready release of **AI-Hub**, a native desktop application lifecycle manager, resource monitor, and multi-provider switcher built for Windows and Linux systems.

### Added

#### Core Lifecycle Architecture
- **Multi-Provider Catalog**: Complete support for six leading AI desktop clients:
  - **ChatGPT**: OpenAI desktop client (Microsoft Store package and Linux Snap).
  - **Claude**: Anthropic Claude desktop client (Microsoft Store package and Linux Snap).
  - **Gemini**: Google Gemini desktop client (verified Google Windows installer and Linux Snap).
  - **Grok**: xAI Grok desktop client (community distribution by AnRkey and Debian package).
  - **Perplexity**: Perplexity AI client (Microsoft Store package / Comet application and Linux Snap).
  - **Kimi**: Moonshot AI Kimi desktop client (Microsoft Store package and Linux Snap).
- **Process State Machine**: Formalized nine-state application lifecycle: `not_installed`, `installed`, `ready`, `starting`, `running`, `stopping`, `switching`, `error`, `unknown`.
- **Verified Two-Stage Shutdown**:
  - Graceful closure via OS window messaging (`WM_CLOSE` on Windows, `SIGTERM` on Linux) with configurable timeout (1–60s, default 5s).
  - Controlled force termination (`TerminateProcess` / `SIGKILL`) restricted to verified owned or authorized processes.
  - Transparent shutdown diagnostics reporting stage, remaining PIDs, and failure reasons.
- **PID Creation-Ticks Anti-Reuse Validation**:
  - Protection against OS PID recycling hazards by comparing 64-bit creation timestamps (`FILETIME` ticks on Windows, `starttime` on Linux) before executing lifecycle operations.
- **Process Fleet & Electron Companion Discovery**:
  - Specialized filtering and tracking for multi-process Electron applications, distinguishing root browser processes from crashpad handlers, GPU helpers, and renderer processes.
- **Serialized Switching & Resource Saver Mode**:
  - **Enforced Mode**: Guarantees single-application execution by cleanly shutting down the active provider and verifying termination before launching the target provider.
  - **Advisory Mode**: Allows concurrent provider execution while delivering live system memory metrics and memory pressure alerts.
  - Prevention of concurrency collisions through atomic switching locks.
- **Process Ownership & Authorization Persistence**:
  - Classification of processes into `StartedByAIHub`, `PreExistingUserManaged`, `DiscoveredUnmanaged`, and `OwnershipUnknown`.
  - Ability for users to explicitly authorize pre-existing external desktop clients for lifecycle supervision, persisted across application restarts in local app data.

#### Windows Distribution & CLI Installer
- **Cyberpunk Terminal Installer (`ai-hub-installer`)**:
  - Standalone Rust binary compiled with ANSI TrueColor gradients and 16-color plain fallback.
  - Interactive keyboard-driven selection menu (Arrow keys, Space toggle, Select All/None hotkeys).
  - Unattended CLI flags: `--all`, `--providers <list>`, `--yes`, `--dry-run`, `--confirm-unverified`, `--no-launch`.
  - Microsoft Store package deployment via modern Win32 store integration.
  - Direct HTTPS verified downloads for Google Gemini and community distributions.
- **Security & Integrity Engine**:
  - Authenticode digital signature verification via Windows crypto APIs.
  - Strict HTTPS port 443 enforcement and SSRF protection blocking private, loopback, and link-local IP addresses.
  - Binary PE header verification (MZ signature, PE header, machine architecture verification) preventing HTML error pages from masquerading as executables.
  - Scoped explicit user consent requirements for unverified community distributions.
- **PowerShell Bootstrapper (`install.ps1`)**:
  - Automated deployment script with architecture verification (AMD64/ARM64), PE header magic checks, argument forwarding, and compilation fallback.

#### User Interface & Desktop Shell
- **Tauri v2 Desktop Shell**: Ultra-lightweight native desktop window running React 18, TypeScript, and Vite.
- **Gateway Dashboard**:
  - Multi-card provider grid with live status indicators, accent color accents, and launch/stop controls.
  - Live system resource gauge displaying total RAM, available RAM, swap usage, and high-pressure warnings.
  - Interactive switching dialog with confirmation safeguards.
  - Transparent shutdown diagnostics view detailing remaining companion processes and closure stages.
  - Dark technical aesthetic with responsive layout.

#### Verification & Quality Assurance
- **Extensive Test Coverage**:
  - **305 Rust unit and integration tests** passing (0 failed, 1 ignored).
  - **39 Vitest frontend integration tests** passing (0 failed).
  - Real-world end-to-end switching tests verified across Kimi, ChatGPT, Claude, and Gemini.
  - Live six-provider Windows lifecycle test suite.
