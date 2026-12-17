# Testing & Verification Records

This document catalogs the test suites, verification frameworks, historical test benchmarks, and live test execution records for **AI-Hub**.

---

## 1. Test Architecture Overview

AI-Hub's test coverage spans three primary tiers:
1. **Frontend Vitest Suite** (`apps/desktop/tests/`): Tests TypeScript domain contracts, UI eligibility logic, resource parsing, Tauri IPC wrappers, state reconciliation, and error propagation.
2. **Rust Backend Core Suite** (`apps/desktop/src-tauri/src/tests.rs`): Tests state machine transitions, concurrent switching serialization, Win32 and Linux runtime mocks, PID reuse detection, companion process adoption, and shutdown diagnostics.
3. **Rust Installer Engine Suite** (`apps/desktop/src-tauri/src/installer/tests.rs`): Tests SSRF filters, Authenticode validation, PE header parsing, HTML response rejection, redirect limits, store app detection, and CLI orchestrator planning.

---

## 2. Verification Record

### 2.1. Newly Executed Checks (Current Linux Host & AppImage Verification)

The following verification commands were executed directly against the current repository state on Parrot OS 7.3 (`x86_64`):

| Check | Tool / Framework | Command Executed | Result | Scope / Notes |
|---|---|---|---|---|
| **Frontend Tests** | Vitest v4.1.11 | `npm --prefix apps/desktop test` | **42 passed** (1 file, `1.40s`) | Domain contracts, switching, reconciliation, Phase 3 fixes, in-app `install_provider` |
| **Frontend Lint** | ESLint | `npm --prefix apps/desktop run lint` | **Passed** (`exit 0`) | TypeScript & React hooks/lint rules |
| **Rust Core (`app_lib`)** | Cargo test | `cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets -j 1` | **335 passed** (0 failed, 0 ignored, `24.03s`) | Win32/Linux mocks & runtime, Snap/APT/AppImage tests, `libc::openpty` TUI CRLF & termios checks |
| **Rust Installer (`ai_hub_installer`)** | Cargo test | `cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets -j 1` | **1 passed** (0 failed) | `test_security_notice_box_aligns_multibyte_header_by_display_width` |
| **Rust Formatting & Bin Clippy** | `rustfmt` / `clippy` | `cargo fmt --check` & `cargo clippy --bins -j 1` | **Passed** (`0` errors) | `--bins` clean (`app_lib` retains 16 pre-existing warnings) |
| **Linux AppImage Build** | `build-appimage.sh` | `CARGO_BUILD_JOBS=1 ./apps/desktop/linux/build-appimage.sh` | **Passed** (`4m 48s`) | Built `dist/linux/AI-Hub.AppImage` (Type-2 ELF64, offset `944632`, payload SHA-256 parity verified) |
| **Packaged AppImage PTY Check** | Python `pty.openpty()` (`30x113`) | Extracted `usr/bin/ai-hub-installer` in isolated `$HOME` PTY | **Passed** (`exit 130` on `'q'`) | Verified `OPOST == 0`, `15` CRLF endings / `0` bare LF on draw & `'j'` redraw, termios restored |

*Verification Scope Note:* All interactive Linux TUI rendering checks were executed through automated PTY harnesses (`libc::openpty` and Python `pty.openpty()`); live visual inspection inside a desktop Konsole window was not performed during these automated runs. No fresh native Windows host build or runtime execution was run in this Linux cycle.

### 2.2. Historical Windows Integration Benchmarks (`v0.1.0` Baseline)

The following verification results were previously captured on a Windows 11 (`x86_64`) host at the `v0.1.0` release baseline:

- **v0.1.0 Windows Baseline Suites**: `305 passed` (`cargo test --lib`), `39 passed` (`vitest`), `.\dist\windows\ai-hub-installer.exe --dry-run -a` (`6/6` Windows providers detected), `.\dist\windows\ai-hub-installer.exe --help`.
- **Live Sequential Switching Test**: Validated sequential switching on Windows across Kimi -> ChatGPT -> Claude with verified companion process termination and zero PID reuse collisions.
- **Live Six-Provider Windows Lifecycle Test**: Validated full discovery, launch, tracking, and shutdown across all 6 desktop providers (ChatGPT, Claude, Kimi, Gemini, Perplexity Comet, Grok Desktop).

---

## 3. Detailed Test Catalog

### 3.1. Frontend Vitest Tests (`tests/GatewayLaunch.test.ts` — 42 Tests)

- **Domain Structure & Contract Validation**:
  - `should validate LaunchResult contract structure`
  - `should reject launch in mock/web environment without native Tauri runtime`
  - `should list all 6 provider definitions with candidate launch executables`
  - `should safely represent all valid launch status variants`
- **IPC Dispatch & Eligibility**:
  - `should dispatch individual provider launch requests with exact provider IDs to backend`
  - `should evaluate individual Launch button eligibility states accurately`
  - `should fetch real system resources and detect memory pressure in frontend service`
  - `should dispatch stopProvider with verified provider ID`
  - `should return default states for reconcileProviderStates in non-Tauri environment`
  - `should call reconcile_provider_states and return reconciled map in Tauri environment`
  - `should reflect external application exit after reconciliation`
  - `should propagate stopProvider error so UI layer can synchronize with backend state`
- **Milestone 5 Provider Switching & Resource Saver Integration**:
  - `should reject switchProvider in mock/web environment without native Tauri runtime`
  - `should dispatch switch_provider IPC command with target providerId and return updated state`
  - `should propagate backend concurrency lock OperationInProgress error to frontend`
  - `should propagate old provider shutdown timeout abort error`
  - `should receive and reconcile correct states for both providers after successful switch`
  - `should handle target launch failure with truthful state and recoverable feedback`
  - `should ignore delayed stale reconciliation responses and not overwrite newer verified state`
- **Windows Discovery & Provider Adoption**:
  - `should correctly handle Windows discovery results and metadata`
  - `should validate Windows candidate executables in provider catalog`
  - `should launch ChatGPT and adopt child process transitioning state to running`
  - `should launch Gemini delegating to GeminiAppLauncher and retain running state across discovery`
- **Phase 3 Lifecycle Remediation**:
  - `Bug D: should preserve ChatGPT running state across repeated focus queries and transient observation misses`
  - `Bug E: should maintain Claude running state with persistent worker identity`
  - `Bug F: should cleanly report Installed and clear process when Kimi stop succeeds`
  - `Bug F: should reject stop and preserve running UI truth when Kimi termination fails or times out`

- **Provider Catalog & In-App Installation (`42` total Vitest tests)**:
  - `should return all six providers in non-Tauri fallback catalog metadata and discovery`
  - `should reject installProvider when Tauri native runtime is unavailable`
  - `should invoke install_provider and propagate AlreadyInstalled, Success, and Failed outcomes`

### 3.2. Rust Backend & Linux AppImage / TUI Tests (`src-tauri/src/tests.rs` & `installer/platform/linux/tests.rs` — 335 `app_lib` + 1 `ai_hub_installer`)

- **State Machine & Lifecycle**:
  - `test_state_transitions_installed_starting_running_stopping_installed`
  - `test_state_transitions_error_recovery`
  - `test_concurrency_lock_prevents_simultaneous_launches`
  - `test_serialized_switch_aborts_when_active_app_uncooperative`
- **Process Identity & PID Reuse Prevention**:
  - `test_windows_runtime_pid_reuse_detected_by_creation_ticks`
  - `test_linux_runtime_pid_reuse_detected_by_stat_starttime`
  - `test_process_identity_verification_rejects_recycled_pid`
- **Fleet & Companion Management**:
  - `test_phase3_3_claude_main_pid_retained_instead_of_crashpad_child`
  - `test_phase3_4_gemini_find_associated_process_adopts_valid_launcher_companion`
  - `test_phase3_4_gemini_launch_application_delegates_to_main_gemini_process`
  - `test_phase3_4_gemini_stop_process_terminates_owned_launcher`
  - `test_windows_runtime_stop_process_fleet_persists_when_main_exits_immediately`
  - `test_phase3_4_graceful_wm_close_insufficient_when_fleet_persists_controlled_force_kill`
- **Shutdown & Diagnostics**:
  - `test_two_phase_graceful_stop_sigterm_then_sigquit`
  - `test_uncooperative_process_times_out_truthfully_without_sigkill`
  - `test_windows_runtime_stop_force_termination_when_allowed`
  - `test_windows_runtime_stop_uncooperative_times_out_when_force_disabled`
  - `test_live_switch_kimi_chatgpt_claude`

### 3.3. Installer Engine & Linux TUI Regression Tests (`src-tauri/src/installer/` & `src/bin/installer.rs`)

- **Security & Network Filters**:
  - `test_priority_1_gemini_google_accepted`
  - `test_priority_1_gemini_google_attacker_rejected`
  - `test_priority_1_evilgoogle_rejected`
  - `test_priority_1_google_com_accepted_only_where_configured`
  - `test_priority_1_unrelated_domains_rejected`
  - `test_priority_5_excessive_redirects`
  - `test_priority_5_http_downgrade`
  - `test_priority_5_lookalike_host`
  - `test_priority_5_userinfo_bypass`
  - `test_priority_5_redirect_to_attacker_domain`
- **Binary & PE Header Validation**:
  - `test_priority_5_html_response_disguised_as_exe`
  - `test_priority_5_invalid_pe_header`
  - `test_detector_odd_byte_aligned_shortcut_extraction`
- **Scoped User Consent**:
  - `test_priority_2_1_grok_consent_followed_by_gemini_publisher_mismatch`
  - `test_priority_2_5_grok_without_explicit_consent`
  - `test_priority_2_6_grok_with_explicit_provider_scoped_consent`
- **Store & Execution Planning**:
  - `test_bug_a_store_installer_default_timeout_120s`
  - `test_bug_a_planner_deduplicates_duplicate_provider_selections`
  - `test_orchestrator_end_to_end_skips_installed_and_installs_missing`
  - **Linux TUI Raw-Mode & Display-Width Regressions**:
  - `installer::ui::tests::test_terminal_display_width_handles_symbols_ansi_and_cjk`
  - `installer::ui::selection::tests::test_format_raw_mode_frame_normalizes_lf_to_crlf_idempotently`
  - `installer::ui::selection::tests::test_linux_pty_raw_mode_crlf_redraw_and_termios_restore` (`libc::openpty` end-to-end raw-mode CRLF, redraw, error fallback, and termios restoration)
  - `tests::test_security_notice_box_aligns_multibyte_header_by_display_width` (`ai_hub_installer` bin target)
