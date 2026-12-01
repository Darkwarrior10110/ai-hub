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

### 2.1. Newly Executed Checks (Current Session)

The following verification commands were executed directly against the current repository state:

| Check | Tool / Framework | Command Executed | Result | Duration |
|---|---|---|---|---|
| **Frontend Tests** | Vitest v4.1.11 | `npm --prefix apps/desktop test` | **39 passed** (1 file, 39 tests) | 0.96s |
| **Rust Unit & Integration Tests** | Cargo test / `app_lib` | `cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml --lib` | **305 passed** (0 failed, 1 ignored) | 11.24s |
| **Installer Dry-Run Verification** | Windows CLI Binary | `.\dist\windows\ai-hub-installer.exe --dry-run -a` | **Success** (detected all 6 providers on host) | 1.12s |
| **Installer Help & CLI Flags** | Windows CLI Binary | `.\dist\windows\ai-hub-installer.exe --help` | **Success** (clean usage output and provider list) | 0.85s |

### 2.2. Historical Test Benchmarks (Prior Milestones)

- **Live Sequential Switching Test**: Validated sequential switching on Windows across Kimi -> ChatGPT -> Claude with verified companion process termination and zero PID reuse collisions.
- **Live Six-Provider Windows Lifecycle Test**: Validated full discovery, launch, tracking, and shutdown across all 6 desktop providers (ChatGPT, Claude, Kimi, Gemini, Perplexity Comet, Grok Desktop).

---

## 3. Detailed Test Catalog

### 3.1. Frontend Vitest Tests (`tests/GatewayLaunch.test.ts` — 39 Tests)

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

### 3.2. Rust Backend Tests (`src-tauri/src/tests.rs` — 225+ Tests)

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

### 3.3. Installer Engine Tests (`src-tauri/src/installer/tests.rs` — 80+ Tests)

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
  - `test_planner_skips_installed_installs_missing_prompts_uncertain`
