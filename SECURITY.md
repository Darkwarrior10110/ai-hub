# Security & Privacy Policy

The AI-Hub team takes application security, operating system boundary integrity, and user privacy seriously.

This document describes our security architecture, privacy commitments, supported versions, and the process for reporting vulnerabilities.

---

## Supported Versions

Only the latest release and the current `main` development branch receive active security updates.

| Version | Supported |
|---|---|
| `v0.1.x` | :white_check_mark: Active |
| `< 0.1.0` | :x: End of Life |

---

## Architectural Security Model

AI-Hub operates as a native desktop application lifecycle manager and system resource monitor. Its security guarantees rest on five architectural pillars:

### 1. Process Isolation & Ownership Boundaries

To eliminate the risk of accidental or malicious interference with unrelated software on the host machine:
- **No Blanket Process Termination**: Commands such as `killall`, `pkill`, or broad wildcard process killing are strictly prohibited in the codebase.
- **Process Ownership States**: AI-Hub classifies every process into one of five discrete states:
  - `StartedByAIHub`: Explicitly spawned by AI-Hub; managed according to user policy.
  - `PreExistingUserManaged`: Running prior to AI-Hub launch, but explicitly authorized by the user for lifecycle supervision.
  - `DiscoveredUnmanaged`: Running externally; observed for resource accounting, but destructive actions are disallowed.
  - `OwnershipUnknown`: Disclaimed process; destructive actions strictly rejected.
- **Anti-PID Reuse Verification**: Modern operating systems recycle Process IDs (PIDs) rapidly. To eliminate PID reuse vulnerabilities, AI-Hub records the 64-bit creation timestamp (`FILETIME` ticks via `GetProcessTimes` on Windows; field 22 `starttime` in `/proc/<PID>/stat` on Linux). Before sending any signal or termination call, AI-Hub validates that the candidate process's current creation ticks exactly match the recorded ticks.

### 2. Network Security & SSRF Protection

The AI-Hub CLI Installer downloads desktop client installers directly from verified vendor sources:
- **Strict HTTPS Enforcement**: All download requests must use TLS/HTTPS on port 443. Plain HTTP and non-standard ports are rejected.
- **SSRF (Server-Side Request Forgery) Mitigation**: The download validator actively checks resolved destination addresses and strictly rejects:
  - Loopback destinations (`127.0.0.0/8`, `::1`, `localhost`)
  - RFC 1918 private IPv4 spaces (`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`)
  - Carrier-grade NAT (`100.64.0.0/10`)
  - Link-local and documentation ranges (`169.254.0.0/16`, `fe80::/10`, `192.0.2.0/24`, `198.51.100.0/24`, `203.0.113.0/24`, `2001:db8::/32`)
  - IPv4-mapped IPv6 equivalents (`::ffff:x.x.x.x`)
- **Host Whitelisting**: Downloads are bound to explicit vendor domains (e.g., `gemini.google`, `dl.google.com`, `github.com` release assets). Lookalike or spoofed domains are blocked.
- **Bounded Redirect Chains**: HTTP redirect loops and cross-origin protocol downgrades (e.g., HTTPS to HTTP) are blocked.

### 3. Binary Integrity, GPG Pinning & Signature Verification

Downloaded payloads undergo platform-appropriate integrity checks before execution:
- **Windows PE & Authenticode Validation**: Binaries must contain genuine MS-DOS `MZ` signatures, a valid `PE\0\0` header offset, and recognized architecture flags (`IMAGE_FILE_MACHINE_AMD64`, `IMAGE_FILE_MACHINE_I386`, `IMAGE_FILE_MACHINE_ARM64`), plus Windows Authenticode (`WinVerifyTrust`) checks where configured. HTML error pages disguised as executables are rejected.
- **Linux GPG & AppImage ELF64 Validation**: Official Anthropic Claude Desktop APT setup verifies the signing key against fingerprint `31DDDE24DDFAB679F42D7BD2BAA929FF1A7ECACE`; AppImage downloads (Kimi) verify ELF64 architecture (`x86_64`), Type-2 `AI\x02` header markers, and minimum size (`>= 10 MB`); `ai-hub-appimage` verifies SHA-256 checksums of the installed `~/.local/bin/ai-hub` binary and refuses to run the GUI or AppImage bootstrap as `root` (delegating only system package commands via `sudo`/`pkexec`).
- **Scoped User Consent for Community Builds**: For third-party or community-maintained distributions without corporate signatures (e.g., Windows Grok Desktop by AnRkey, Linux Kimi AppImage by `bigjoe420`), AI-Hub requires explicit, provider-scoped user consent. Unverified binaries are never installed silently without consent.

### 4. Zero Credential & API-Key Collection

- **No Intermediary Prompt Interception**: AI-Hub does not act as an LLM proxy. It manages the operating system desktop window and process lifecycle of official external desktop clients.
- **No Token Storage**: AI-Hub never requests, stores, or logs OpenAI, Anthropic, Google, or xAI API keys.
- **No Browser Cookie / Session Scraping**: AI-Hub never accesses local web browser storage, authentication caches, or credential vaults.

### 5. Telemetry & Privacy

- **Zero Tracking**: AI-Hub does not contain third-party analytics trackers, telemetry beacons, crash reporters that upload memory dumps, or remote surveillance code.
- **Local-First Architecture**: All process state tracking and resource monitoring take place entirely on the local machine.

---

## Reporting a Vulnerability

If you discover a security vulnerability in AI-Hub, please report it responsibly:

1. **Do NOT open a public GitHub issue.** Public disclosures put other users at risk before a patch is prepared.
2. Email your findings directly to the repository maintainer:
   - **Primary Contact**: `bhavesh@ai-hub.dev` or via GitHub Private Vulnerability Reporting at [AI-Hub Security Advisories](https://github.com/Darkwarrior10110/ai-hub/security/advisories).
3. Include detailed information:
   - Vulnerability category (e.g., PID reuse race condition, SSRF bypass, path traversal).
   - Affected component(s) and operating system.
   - Proof-of-concept steps or exploit code.
   - Any suggested mitigations or patches.

### Disclosure Timeline

- **Initial Acknowledgment**: Within 48 hours of report receipt.
- **Vulnerability Assessment**: Within 5 business days, including confirmation and severity rating.
- **Patch Development & Release**: Within 14-30 days depending on complexity.
- **Public Advisory**: Coordinated public disclosure after users have had reasonable opportunity to update.
