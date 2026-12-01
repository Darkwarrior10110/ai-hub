# Security Model & Threat Assessment

This document provides an in-depth analysis of AI-Hub's security architecture, trust boundaries, network validation rules, process safety mitigations, and user privacy guarantees.

---

## 1. System Trust Boundaries

AI-Hub operates as an unprivileged, user-space native application. It does not require administrative privileges (UAC elevation or root access) for its standard lifecycle management operations.

```text
┌──────────────────────────────────────────────────────────┐
│                   Untrusted Network / Web                │
│    Microsoft Store    Google CDN    GitHub Releases      │
└────────────────────────────┬─────────────────────────────┘
                             │ HTTPS (Port 443 Only)
                             │ SSRF Filter & Authenticode Gate
                             ▼
┌──────────────────────────────────────────────────────────┐
│                  AI-Hub Security Perimeter               │
│                                                          │
│  [SecurityValidator]        [AppLifecycleManager]        │
│  - PE Header Verification   - PID Creation Ticks         │
│  - Authenticode Trust       - Ownership State Machine    │
│  - Domain Whitelisting      - Graceful-First Shutdown    │
│  - Consent Verification     - Concurrency Serialization  │
└────────────────────────────┬─────────────────────────────┘
                             │ Local Win32 / POSIX Kernel APIs
                             ▼
┌──────────────────────────────────────────────────────────┐
│                  Host Operating System                   │
│         User Process Space & AI Client Applications      │
└──────────────────────────────────────────────────────────┘
```

---

## 2. Threat Analysis & Mitigations

### 2.1. Process Confusion & Anti-PID-Reuse (Threat: High)

- **Threat**: The operating system allocates and recycles numerical Process IDs (PIDs). If a managed AI application terminates and the OS assigns that numerical PID to an unrelated program (e.g., an IDE, database, or shell), an unverified termination signal could terminate the unrelated application.
- **Mitigation**:
  1. AI-Hub captures the 64-bit creation timestamp (`FILETIME` ticks via `GetProcessTimes` on Windows; field 22 `starttime` from `/proc/<PID>/stat` on Linux) when spawning or adopting a process.
  2. Before issuing any signal, window close message, or termination command, AI-Hub queries the candidate PID's current creation ticks from the OS kernel.
  3. If the PID exists but its creation timestamp does not match the recorded ticks, AI-Hub flags a `PID Reuse Detected` hazard, immediately disclaims ownership, and aborts the operation.

### 2.2. Indiscriminate Process Termination (Threat: High)

- **Threat**: Management utilities that rely on `killall <name>`, `pkill <name>`, or `taskkill /IM <name> /F` terminate all processes sharing an executable name. This destroys unsaved work if the user has multiple instances, background tasks, or unrelated binaries with matching names.
- **Mitigation**:
  1. AI-Hub strictly prohibits name-based blanket killing.
  2. Lifecycle operations target a single verified root PID and its verified descendant process fleet.
  3. Controlled force termination is **disabled by default** (`allow_force_termination: false`). It is only applied if the user explicitly enables it in settings and an owned process fails to exit within the graceful timeout.

### 2.3. Server-Side Request Forgery & Malicious Redirects (Threat: High)

- **Threat**: When an installer requests an application download or resolves a redirect chain, an attacker could attempt to redirect the client to an internal IP address (e.g., `http://127.0.0.1:8080/admin`, `http://169.254.169.254/metadata`) or down-grade the connection to unencrypted HTTP.
- **Mitigation**:
  1. **Strict HTTPS & Port 443**: Connections must use TLS/HTTPS on default port 443. Non-standard ports (such as `:8443` or `:8080`) are rejected.
  2. **URL Userinfo Prohibition**: URLs containing `@` (e.g., `https://attacker@gemini.google`) are blocked.
  3. **SSRF IP Address Blocking**: The validator rejects loopback addresses (`127.0.0.0/8`, `::1`), RFC 1918 private spaces (`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`), Carrier-Grade NAT (`100.64.0.0/10`), Link-Local addresses (`169.254.0.0/16`, `fe80::/10`), documentation ranges, and IPv4-mapped IPv6 equivalents (`::ffff:x.x.x.x`).
  4. **Domain Whitelisting**: Hosts must match explicit vendor domain patterns (`gemini.google`, `dl.google.com`, `objects.githubusercontent.com`).
  5. **Redirect Bound**: Redirect chains are bounded to a maximum of 5 hops; protocol downgrades (HTTPS -> HTTP) are aborted.

### 2.4. Malicious Executable Disguise & Truncation (Threat: Medium)

- **Threat**: A captive portal, proxy, or server error could return an HTML login page or truncated payload with an `.exe` file extension. Executing such a file could cause crashes or execute arbitrary script tags.
- **Mitigation**:
  1. **Minimum Size Threshold**: Files smaller than 1 MB are rejected for desktop application payloads.
  2. **PE Header Validation**: AI-Hub inspects the binary's initial 64 bytes for the DOS `MZ` magic signature, parses the `e_lfanew` offset, and validates the `PE\0\0` signature and machine architecture type (`IMAGE_FILE_MACHINE_AMD64`, `IMAGE_FILE_MACHINE_I386`, `IMAGE_FILE_MACHINE_ARM64`).
  3. Files starting with `<!DOCTYPE`, `<html>`, or JSON error payloads are detected and rejected.

### 2.5. Unverified Third-Party Code Execution (Threat: Medium)

- **Threat**: Certain community AI distributions (such as Grok Desktop by AnRkey) are distributed through GitHub Releases rather than corporate Microsoft Store or Authenticode-signed Google channels.
- **Mitigation**:
  1. AI-Hub requires **explicit, provider-scoped user consent** before executing third-party distributions (`--confirm-unverified=grok` or interactive prompt).
  2. Consent is provider-specific: granting consent for Grok does not authorize unverified downloads for other providers.

---

## 3. Privacy Guarantees

1. **Zero Credential Collection**: AI-Hub never requests, handles, or persists API keys, passwords, or session tokens for OpenAI, Anthropic, Google, xAI, Perplexity, or Moonshot.
2. **Zero Prompt Interception**: AI-Hub is a process gateway, not an LLM proxy. It never reads user chat prompts, responses, or document attachments.
3. **Zero Telemetry**: AI-Hub does not include analytics trackers, telemetry beacons, user tracking cookies, or automatic memory dump uploaders.
4. **Local Data Storage**: All configuration and authorization state resides exclusively on the user's local disk (`%LOCALAPPDATA%\ai-hub` on Windows, `~/.config/ai-hub` on Linux).
