# Process Lifecycle Engineering Specification

This document provides a detailed technical reference for AI-Hub's process management, lifecycle reconciliation, shutdown mechanics, and anti-PID reuse architecture.

---

## 1. The Core Lifecycle Challenge

Modern desktop operating systems (Windows and Linux) handle application lifecycles with differing levels of abstraction:
- On Windows, a single desktop application may involve a launcher shim (e.g., Windows Store `AppExecutionAlias` executable), an intermediate updater, and a multi-process Electron application tree.
- A user clicking the application's "X" close button frequently minimizes the window to the system tray rather than terminating the underlying process fleet.
- Electron companion processes (GPU processes, crashpad handlers, utility renderers) often outlive the main window or remain active as zombie processes.
- Most critically, operating system Process IDs (PIDs) are cyclically recycled. Relying on raw PIDs without cryptographic or temporal identity checks can cause lifecycle managers to terminate unrelated software.

AI-Hub implements a deterministic, multi-phase lifecycle engineering model that resolves each of these hazards.

---

## 2. Process Identity & Anti-PID-Reuse Architecture

### 2.1. The PID Reuse Hazard

When a process terminates, its numerical PID returns to the operating system's allocation pool. On a busy developer workstation running compiles, language servers, and web browsers, PIDs can be reassigned within fractions of a second.

If an application management tool records that "Process 4120 is Kimi" and later attempts to terminate PID 4120 after Kimi has closed, it may inadvertently kill an unrelated text editor, compiler, or critical system process.

### 2.2. Temporal Anchoring via Creation Ticks

AI-Hub eliminates PID reuse errors by pairing every numerical PID with its **64-bit creation timestamp**:

```rust
pub struct ProcessIdentity {
    pub pid: u32,
    pub process_name: String,
    pub start_time_ms: Option<u64>,
    pub start_time_ticks: Option<u64>,
    pub executable_path: Option<String>,
    pub ownership: ProcessOwnership,
}
```

#### Windows Implementation:
```rust
// Captured via Win32 GetProcessTimes
let mut creation = FILETIME::default();
let mut exit = FILETIME::default();
let mut kernel = FILETIME::default();
let mut user = FILETIME::default();

if unsafe { GetProcessTimes(h_process, &mut creation, &mut exit, &mut kernel, &mut user) } != 0 {
    let ticks = ((creation.dwHighDateTime as u64) << 32) | (creation.dwLowDateTime as u64);
    // ticks represents 100-nanosecond intervals since January 1, 1601 (UTC)
}
```

#### Linux Implementation:
```rust
// Captured by parsing field 22 (starttime) of /proc/<PID>/stat
pub fn parse_stat_starttime(stat_content: &str) -> Option<u64> {
    let rparen_idx = stat_content.rfind(')')?;
    let remainder = stat_content.get(rparen_idx + 1..)?.trim_start();
    let tokens: Vec<&str> = remainder.split_whitespace().collect();
    if tokens.len() > 19 {
        tokens[19].parse::<u64>().ok()
    } else {
        None
    }
}
```

### 2.3. Verification Gate Before Destructive Actions

Before AI-Hub executes any shutdown, signal dispatch, or force termination, it queries the target PID's current creation ticks from the OS kernel:
1. If the PID does not exist: the process is confirmed dead.
2. If the PID exists and `current_ticks == recorded_ticks`: the identity is verified.
3. If the PID exists but `current_ticks != recorded_ticks`: **PID reuse is detected**. AI-Hub immediately logs a security diagnostic, detaches from the process, and refuses to issue termination signals.

---

## 3. Process Ownership Boundaries

To respect user autonomy and prevent unintended side effects, AI-Hub categorizes every observed process into strict ownership tiers:

| Ownership Class | Source | Permitted Actions |
|---|---|---|
| `StartedByAIHub` | Explicitly spawned by AI-Hub via `launch_provider` | Monitored, Graceful Stop, Force Stop (if policy allows), Serialized Switch |
| `PreExistingUserManaged` | Discovered running, but explicitly authorized by user in UI | Monitored, Graceful Stop, Force Stop (if policy allows), Serialized Switch |
| `DiscoveredUnmanaged` | Ambient discovery detected running externally | Read-only resource monitoring; destructive actions rejected |
| `OwnershipUnknown` | Disclaimed or unresolved process | Read-only; all lifecycle modifications prohibited |

### Authorization Persistence

When a user clicks **"Authorize"** on a pre-existing external process in the Gateway Dashboard, AI-Hub writes an authorization record to disk:
- Windows: `%LOCALAPPDATA%\ai-hub\managed_authorizations.json`
- Linux: `~/.config/ai-hub/managed_authorizations.json`

This record stores `(provider_id, pid, start_time_ticks, executable_path, authorized_at_ms)`. When AI-Hub restarts, it validates whether that exact process is still running with identical creation ticks before restoring managed authority.

---

## 4. Multi-Process Electron Fleet Discovery

AI desktop clients (ChatGPT, Claude, Gemini, Grok, Perplexity, Kimi) run multi-process Electron or Chromium architectures. A single launch can generate 4 to 8 processes:
- Main browser process (window host)
- Crashpad handler (`crashpad_handler.exe`, `chrome_crashpad_handler.exe`)
- GPU process (`--type=gpu-process`)
- Utility processes (`--type=utility`)
- Renderer processes (`--type=renderer`)

### 4.1. Helper Process Filtering

AI-Hub inspects process command lines and executable names to ensure auxiliary helpers are never mistakenly designated as the main process:

```rust
pub fn is_helper_process(&self, pid: u32) -> bool {
    // 1. Image path check (e.g. crashpad_handler.exe, elevated_helper.exe)
    // 2. Command line flag check (--type=renderer, --type=gpu-process, etc.)
}
```

### 4.2. Companion Fleet Traversal

Using Windows `CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)`, AI-Hub traverses the complete process tree to discover child processes whose parent PID matches the main process. When the main process exits or is stopped, AI-Hub ensures that orphaned companion processes do not remain lingering in memory.

### 4.3. External Launcher Delegation (Gemini & MS Store)

Certain applications decouple their initial executable from the main UI window:
- Google Gemini launches via `GeminiAppLauncher.exe`, which spawns `Gemini.exe` inside an application subdirectory (e.g., `app-1.19.0\Gemini.exe`) and then terminates.
- AI-Hub's `find_associated_process` pattern detects this launcher delegation, transfers tracking to the active main child process, and persists the adopted PID.

---

## 5. Two-Stage Verified Shutdown Sequence

```text
Sequence of Execution:
1. Concurrency Lock: Guard against duplicate requests.
2. Ownership Check: Verify process is StartedByAIHub or PreExistingUserManaged.
3. Anti-PID-Reuse Check: Verify creation ticks match OS kernel records.
4. Stage 1 (Graceful Window Close):
   - Windows: EnumWindows walks top-level windows; PostMessageW(hwnd, WM_CLOSE, 0, 0)
   - Linux: kill(pid, SIGTERM)
5. Non-Blocking Verification Loop:
   - Poll process status every 200ms up to graceful_shutdown_timeout_secs.
   - If process exits: enumerate and verify fleet cleanup.
   - If clean exit verified: update state to Installed, clear PID, return success.
6. Stage 2 (Controlled Force Termination, if enabled):
   - If timeout expires and allow_force_termination is TRUE:
     - Issue TerminateProcess(h_process, 1) or kill(pid, SIGKILL).
     - Terminate remaining companion fleet PIDs.
     - Verify exit.
7. Stage 3 (Diagnostics & Error Reporting):
   - If allow_force_termination is FALSE and process did not exit:
     - Transition state to Error.
     - Record ShutdownDiagnostics (main_pid, remaining_pids, graceful_result: "timed_out", force_result: None).
     - Preserve process tracking so UI reflects uncooperative state truthfully.
```

---

## 6. Serialized Switching Policy

When Resource Saver mode is enabled (`resource_saver_mode: true`), launching Provider B while Provider A is running triggers the serialized switcher:

1. Target Provider B is verified as installed and valid.
2. Active Provider A enters `stopping`.
3. Provider A is sent a graceful close message and monitored.
4. **Safety Verification**: If Provider A terminates within timeout, Provider B is launched immediately.
5. **Abort Safeguard**: If Provider A fails to terminate (for instance, if an unsaved prompt prevents window closure and force termination is disabled), the switch is aborted, Provider A remains marked running/error, and Provider B is not spawned. This prevents concurrent resource exhaustion and protects unsaved work.
