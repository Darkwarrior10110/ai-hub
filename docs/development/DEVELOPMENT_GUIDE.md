# Developer & Contributor Guide

This guide details the internal development environment, repository layout, build toolchains, testing commands, and architectural conventions for **AI-Hub**.

---

## 1. Prerequisites

| Component | Minimum Version | Recommended Version |
|---|---|---|
| **Node.js** | `v18.0.0` | `v20.x` or `v22.x` (LTS) |
| **npm** | `v9.0.0` | `v10.x+` |
| **Rust** | `1.77.2` | `stable` (1.82+) |
| **Cargo** | Bundled with Rust | Latest |
| **Platform Tools** | Visual Studio Build Tools (Windows) / `libgtk-3-dev` (Linux) | VS 2022 / GCC 12+ |

---

## 2. Repository Layout

```text
ai-hub/
├── apps/
│   └── desktop/
│       ├── linux/                          # Linux AppImage packaging (AppRun, ai-hub.desktop, build-appimage.sh)
│       ├── src/                            # React 18 frontend
│       │   ├── components/                 # UI components
│       │   │   ├── dashboard/              # Gateway dashboard & provider cards
│       │   │   ├── layout/                 # Main desktop layout & navigation
│       │   │   ├── settings/               # Runtime settings modal
│       │   │   └── sidebar/                # Provider selection sidebar
│       │   ├── providers/                  # React Context providers (UIProvider.tsx)
│       │   ├── services/                   # Tauri IPC client wrapper (gateway.ts)
│       │   ├── types/                      # Frontend TypeScript models & constants
│       │   ├── App.tsx                     # Top-level application shell
│       │   └── main.tsx                    # React entrypoint
│       ├── src-tauri/                      # Tauri v2 backend
│       │   ├── src/
│       │   │   ├── bin/                    # Binaries
│       │   │   │   ├── appimage_launcher.rs# Linux AppImage bootstrap entrypoint (ai-hub-appimage)
│       │   │   │   └── installer.rs        # Cross-platform CLI installer binary (ai-hub-installer)
│       │   │   ├── commands/               # Tauri IPC command dispatchers
│       │   │   │   └── provider_commands.rs# Gateway & in-app install IPC commands
│       │   │   ├── domain/                 # Pure domain models and error types
│       │   │   │   ├── discovery.rs        # InstalledApplication, DiscoverySnapshot
│       │   │   │   ├── error.rs            # RuntimeError domain errors
│       │   │   │   ├── launch.rs           # LaunchResult, LaunchStatus
│       │   │   │   ├── lifecycle.rs        # ProcessIdentity, ShutdownDiagnostics
│       │   │   │   ├── provider.rs         # ProviderDefinition, ProviderId
│       │   │   │   ├── resource.rs         # ResourceSnapshot, SystemMemory
│       │   │   │   └── runtime.rs          # RuntimeSettings
│       │   │   ├── installer/              # Installer orchestration & security
│       │   │   │   ├── platform/           # OS-specific installer operations (windows/, linux/)
│       │   │   │   ├── ui/                 # Cyberpunk ANSI terminal UI, raw-mode CRLF, display width & spinners
│       │   │   │   ├── catalog.rs          # Source catalog for Windows & Linux installers
│       │   │   │   ├── detection.rs        # Pre-install presence scanner
│       │   │   │   ├── orchestrator.rs     # Multi-step installation pipeline
│       │   │   │   ├── planner.rs          # Dependency and selection planner
│       │   │   │   ├── security.rs         # SSRF protection, header & signature validation
│       │   │   │   └── tests.rs            # Installer core unit tests
│       │   │   ├── manager/                # State management
│       │   │   │   └── app_manager.rs      # AppLifecycleManager & serialized switching
│       │   │   ├── registry/               # Provider catalog
│       │   │   │   └── provider_registry.rs# 6 provider definitions
│       │   │   ├── runtime/                # OS runtime adapters
│       │   │   │   ├── linux.rs            # POSIX procfs, Snap/.desktop/AppImage & signal management
│       │   │   │   ├── memory.rs           # Memory parsers
│       │   │   │   ├── snap.rs             # Snap engine discovery
│       │   │   │   ├── traits.rs           # RuntimePlatform trait definition
│       │   │   │   └── windows.rs          # Native Win32 process management (ToolHelp32)
│       │   │   ├── lib.rs                  # Core app_lib crate root
│       │   │   ├── main.rs                 # Tauri GUI entrypoint
│       │   │   └── tests.rs                # Backend lifecycle & runtime integration tests
│       │   ├── tauri.conf.json             # Tauri configuration
│       │   └── Cargo.toml                  # Cargo dependencies & binary targets
│       ├── tests/                          # Frontend tests
│       │   └── GatewayLaunch.test.ts       # 42 Vitest integration tests
│       ├── package.json                    # Frontend dependencies & npm scripts
│       └── vite.config.ts                  # Vite build configuration
├── dist/                                   # Gitignored build/release outputs (e.g. dist/linux/AI-Hub.AppImage)
├── docs/                                   # Project documentation
├── install.ps1                             # Windows PowerShell bootstrapper
├── LICENSE                                 # MIT License
└── README.md                               # Root project landing page
```

---

## 3. Verified Development Commands

All commands below are verified against the repository's configuration files:

### Frontend (from `apps/desktop` or via `--prefix apps/desktop`)

```bash
# Install Node dependencies
npm --prefix apps/desktop install

# Start Vite frontend development server (http://localhost:1420)
npm --prefix apps/desktop run dev

# Run Vitest integration tests
npm --prefix apps/desktop test

# Run ESLint linter
npm --prefix apps/desktop run lint

# Compile TypeScript and create production bundle in apps/desktop/dist
npm --prefix apps/desktop run build
```

### Rust Backend (from root or via `--manifest-path`)

```bash
# Check compilation for all targets and tests
cargo check --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets

# Run the complete Rust test suite across all library and binary targets (336 tests: 335 app_lib + 1 ai_hub_installer)
cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets

# Run tests with unbuffered standard output
cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets -- --nocapture

# Check Rust formatting
cargo fmt --check --manifest-path apps/desktop/src-tauri/Cargo.toml

# Run Clippy linter on binary targets (note: --all-targets currently reports pre-existing unused-variable warnings in Windows modules when compiled on Linux)
cargo clippy --manifest-path apps/desktop/src-tauri/Cargo.toml --bins
```

### Desktop Application, Installer & Linux AppImage Builds

```bash
# Launch interactive Tauri v2 development mode (starts Vite + native window)
npm --prefix apps/desktop run tauri dev

# Compile standalone CLI installer binary (ai-hub-installer.exe on Windows, ai-hub-installer on Linux)
cargo build --release --bin ai-hub-installer --manifest-path apps/desktop/src-tauri/Cargo.toml

# Compile desktop gateway application binary
cargo build --release --bin app --manifest-path apps/desktop/src-tauri/Cargo.toml

# Build full distributable Linux AppImage (requires appimagetool or caches it under ~/.cache/ai-hub/tools)
# Set CARGO_BUILD_JOBS=1 on constrained-memory machines
./apps/desktop/linux/build-appimage.sh
```

Note: `dist/` is intentionally gitignored (`dist/` and `**/dist/` in `.gitignore`). Generated binaries such as `dist/linux/AI-Hub.AppImage` and Windows `.exe` artifacts should be distributed as GitHub Release assets rather than committed to Git.

---

## 4. Architectural Rules & Code Conventions

1. **Strict Trait Isolation**:
   - Any new operating system functionality must be added to the `RuntimePlatform` trait (`runtime/traits.rs`) and implemented across platform adapters. Direct platform-specific APIs must never be invoked directly from Tauri command handlers.

2. **Strong Typing & Serde Serialization**:
   - All IPC messages between React and Rust must serialize through strongly typed domain models in `domain/`.
   - Error values must map to `RuntimeError`, providing structured error variants rather than raw strings.

3. **No Indiscriminate Process Termination**:
   - `taskkill /IM`, `pkill`, or `killall` by process name are strictly prohibited.
   - Every termination target must be verified by PID and confirmed with creation timestamp checks.

4. **Zero API-Key or Chat Interception**:
   - Do not add features that parse AI chat payloads, store provider tokens, or require user API keys. AI-Hub is an operating system application manager, not a web proxy.
