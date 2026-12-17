# Contributing to AI-Hub

Thank you for your interest in contributing to **AI-Hub**! We welcome contributions from developers, technical writers, and systems engineers who want to make native AI desktop application lifecycle management faster, safer, and more resource-conscious.

Please take a moment to review this guide before submitting bug reports, feature requests, or pull requests.

---

## Code of Conduct

All contributors and maintainers are expected to adhere to our [Code of Conduct](CODE_OF_CONDUCT.md). By participating in this project, you agree to abide by its standards of mutual respect and constructive collaboration.

---

## Reporting Bugs

Before opening an issue, please search the [existing GitHub Issues](https://github.com/Darkwarrior10110/ai-hub/issues) to verify whether the problem has already been reported.

When filing a bug report, use our [Bug Report Template](.github/ISSUE_TEMPLATE/bug_report.yml) and provide:
- **Operating system and build** (e.g., Windows 11 23H2 x86_64, Debian 13 Bookworm x86_64).
- **Installed desktop providers and versions** (e.g., ChatGPT Store build, Claude Store build, Gemini exe).
- **Exact steps to reproduce** the failure.
- **Observed behavior vs. expected behavior**.
- **Relevant terminal logs or shutdown diagnostics** (such as PID, stage, exit code, or error output).

---

## Proposing Improvements

We welcome proposals that improve lifecycle robustness, add discovery patterns for verified AI desktop clients, or optimize resource monitoring.

When requesting a feature:
- Clearly define the operational problem being solved.
- Explain how your proposal preserves AI-Hub's core architectural boundaries: **local process management only, zero API-key collection, zero blanket process killing**.
- Use our [Feature Request Template](.github/ISSUE_TEMPLATE/feature_request.yml).

---

## Development Workflow

### Prerequisites

- **Node.js**: v18.0.0 or newer (v20+ recommended).
- **npm**: v9.0.0 or newer.
- **Rust toolchain**: 1.77.2+ (tested up to Rust 1.82+ / 1.98 nightly).
- **Operating System Tools**:
  - **Windows**: Visual Studio 2022 C++ Build Tools with Windows 10/11 SDK.
  - **Linux**: `build-essential`, `libgtk-3-dev`, `libwebkit2gtk-4.1-dev`, `libssl-dev`.

### Repository Structure

```text
ai-hub/
├── apps/
│   └── desktop/
│       ├── linux/               # Linux AppImage build & packaging scripts (AppRun, .desktop, build-appimage.sh)
│       ├── src/                 # React 18 + Vite frontend
│       ├── src-tauri/           # Tauri v2 + Rust backend
│       │   ├── src/
│       │   │   ├── bin/         # Executables (installer.rs, appimage_launcher.rs)
│       │   │   ├── commands/    # Strongly typed Tauri IPC handlers
│       │   │   ├── domain/      # Pure domain models and error types
│       │   │   ├── installer/   # Cross-platform provider installer & Linux AppImage bootstrap
│       │   │   ├── manager/     # AppLifecycleManager & serialization logic
│       │   │   ├── registry/    # Catalog of 6 supported AI providers
│       │   │   ├── runtime/     # OS platform adapters (Win32, Linux procfs/Snap/.desktop)
│       │   │   ├── lib.rs       # Core application library
│       │   │   └── main.rs      # Desktop GUI entrypoint
│       │   └── Cargo.toml       # Cargo dependencies and binary targets
│       ├── tests/               # Vitest frontend integration tests
│       └── package.json         # Frontend dependencies and scripts
├── docs/                        # Architectural and technical documentation
└── install.ps1                  # Windows PowerShell bootstrapper
```

### Local Setup Steps

1. **Clone the repository:**
   ```bash
   git clone https://github.com/Darkwarrior10110/ai-hub.git
   cd ai-hub
   ```

2. **Install frontend dependencies:**
   ```bash
   npm --prefix apps/desktop install
   ```

3. **Verify Rust build and check:**
   ```bash
   cargo check --manifest-path apps/desktop/src-tauri/Cargo.toml
   ```

4. **Launch development environment:**
   ```bash
   npm --prefix apps/desktop run tauri dev
   ```

---

## Testing & Quality Expectations

All contributions must pass the existing verification suites before being merged.

### Frontend Checks

Run from `apps/desktop` or using `--prefix apps/desktop`:

```bash
# Run Vitest integration test suite (42 tests)
npm --prefix apps/desktop test

# Run ESLint validation
npm --prefix apps/desktop run lint

# Run TypeScript compilation and Vite production build
npm --prefix apps/desktop run build
```

### Rust Checks

Run from the root directory or inside `apps/desktop/src-tauri`:

```bash
# Check code formatting
cargo fmt --check --manifest-path apps/desktop/src-tauri/Cargo.toml

# Compile and check all targets
cargo check --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets

# Run complete Rust test suite across library and binary targets (336 tests)
cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets

# Run Rust linter on binary targets (note: --all-targets currently reports pre-existing Windows-module warnings when compiled on Linux)
cargo clippy --manifest-path apps/desktop/src-tauri/Cargo.toml --bins
```

---

## Engineering Guidelines & Rules

1. **Process Safety is Non-Negotiable**:
   - Never implement blanket termination commands (`killall`, `pkill`, or unbounded `taskkill /IM`).
   - Always attempt a graceful close first (`WM_CLOSE` on Windows, `SIGTERM` on Linux).
   - Force termination must be strictly scoped to verified, owned, or authorized processes and disabled by default.
   - Always validate PID creation timestamps (`creation_ticks` / `/proc/PID/stat` starttime) to prevent PID reuse hazards.

2. **Zero Credential / API-Key Collection**:
   - AI-Hub manages desktop application lifecycles. It must never prompt users for AI provider API tokens, scrape browser session cookies, or intercept network traffic to third-party providers.

3. **Strict Download & Security Verification**:
   - Any new installer sources must be strictly validated over HTTPS (port 443).
   - Direct downloads must enforce Authenticode digital signature validation or require explicit, scoped user consent.
   - SSRF protection must be preserved: never allow redirect or download requests to loopback, private, or link-local addresses.

4. **Preserve User Autonomy**:
   - Pre-existing external processes running prior to AI-Hub launch are treated as unmanaged unless explicitly authorized by the user.
   - Resource Saver mode switching must always verify clean termination before launching the new provider to prevent silent data loss.

---

## Pull Request Guidelines

1. **Branch Naming**: Use descriptive prefixes:
   - `fix/` for bug fixes (e.g., `fix/gemini-launcher-companion-adoption`)
   - `feat/` for new capabilities (e.g., `feat/macos-runtime-adapter`)
   - `docs/` for documentation updates (e.g., `docs/troubleshooting-guide`)
2. **Atomic Commits**: Keep commits focused and logically structured. Write clear, imperative commit messages:
   - `fix(windows): resolve odd-byte aligned unicode in shortcut parsing`
   - `docs(readme): add verified provider capability matrix`
3. **Keep the Diff Focused**: Avoid formatting changes in unrelated files or reordering dependencies unnecessarily.
4. **Fill out the Pull Request Template**: Complete the verification checklist and describe test results.
