# Windows Installation & Deployment Guide

This guide describes how to install, configure, and troubleshoot **AI-Hub** and its supported AI desktop clients on Microsoft Windows.

---

## 1. System Requirements

- **Operating System**: Windows 11 (64-bit) or Windows 10 Version 1903+ (64-bit).
- **Architecture**: `x86_64` / `AMD64` (ARM64 supported via x64 emulation).
- **PowerShell**: PowerShell 5.1 or newer (pre-installed on Windows 10/11).
- **RAM**: Minimum 4 GB; 8 GB+ recommended for running multiple heavy AI models.
- **Disk Space**: ~25 MB for AI-Hub; additional storage varies per installed AI desktop client (typically 200 MB–600 MB each).

---

## 2. Installation Options

AI-Hub provides three streamlined deployment methods on Windows:
1. **Interactive CLI Installer (`ai-hub-installer.exe`)**
2. **Automated PowerShell Bootstrapper (`install.ps1`)**
3. **Manual Source Compilation**

---

## 3. Option A: Interactive CLI Installer

The standalone Windows installer binary can be obtained from the GitHub Releases page or built from source (`cargo build --release --bin ai-hub-installer --manifest-path apps/desktop/src-tauri/Cargo.toml`) into `dist\windows\` (`dist/` is gitignored and not committed to the Git repository).

*Note:* The Linux `AI-Hub.AppImage` package is exclusively for Linux `x86_64` systems; Windows deployments continue using `install.ps1`, `ai-hub-installer.exe`, and `app.exe`.

```powershell
.\dist\windows\ai-hub-installer.exe
```

### Interactive Keyboard Controls

When launched without arguments, the installer presents a cyberpunk ANSI terminal interface:
- **Up / Down Arrows** or **j / k**: Navigate provider list.
- **Spacebar**: Toggle selection for highlighted provider.
- **A**: Select all providers.
- **N**: Clear all selections.
- **Enter**: Confirm selection and proceed with installation plan.
- **Q / ESC**: Cancel and exit.

---

## 4. Option B: Automated PowerShell Bootstrapper

The `install.ps1` script performs architecture verification, binary PE integrity validation, and argument forwarding:

```powershell
# Standard interactive launch
.\install.ps1

# Install all supported providers automatically without confirmation prompts
.\install.ps1 --all --yes

# Install specific providers
.\install.ps1 --providers chatgpt,claude,gemini

# Perform a safe dry-run simulation
.\install.ps1 --dry-run --all

# Explicitly authorize community third-party distributions (Grok)
.\install.ps1 --providers grok --confirm-unverified=grok
```

### CLI Flags Reference

| Flag | Short | Description |
|---|---|---|
| `--help` | `-h` | Display command-line help and provider catalog information. |
| `--all` | `-a` | Select and install all 6 supported desktop AI providers. |
| `--providers <LIST>` | `-p` | Comma-separated list of providers to install (`chatgpt`, `claude`, `gemini`, `grok`, `perplexity`, `kimi`). |
| `--yes` | `-y` | Run non-interactively, auto-confirming standard operations. |
| `--dry-run` | | Simulate detection, source resolution, and planning without making disk changes. |
| `--no-launch` | | Do not automatically start the AI-Hub desktop gateway after installation. |
| `--confirm-unverified[=<NAME>]` | | Explicitly authorize installation of unverified third-party distributions (e.g., Grok). |

---

## 5. Provider Distribution Catalog on Windows

| Provider | Installation Source | Distribution Channel | Publisher / Verification |
|---|---|---|---|
| **ChatGPT** | Microsoft Store | `ms-windows-store://pdp/?ProductId=9NT1R1C2HH7J` | OpenAI (Verified Store Package) |
| **Claude** | Microsoft Store | `ms-windows-store://pdp/?ProductId=9P6K58THS811` | Anthropic, PBC (Verified Store Package) |
| **Gemini** | Direct HTTPS Download | Landing: `https://gemini.google/download/windows/` | Google LLC (Authenticode Signed) |
| **Grok** | Direct HTTPS Download | GitHub Releases: `AnRkey/Grok-Desktop` | Community Distribution (Explicit Consent Required) |
| **Perplexity** | Microsoft Store | `ms-windows-store://pdp/?ProductId=9P9XG917PWCJ` | Perplexity AI (Verified Store Package / Comet) |
| **Kimi** | Microsoft Store | `ms-windows-store://pdp/?ProductId=XPDDSNJVV005GV` | Moonshot AI (Verified Store Package) |

---

## 6. Security Guarantees During Installation

1. **Authenticode Verification**:
   - Downloaded standalone installers (e.g. Gemini) are validated using Windows Authenticode APIs (`WinVerifyTrust`).
   - Binaries failing signature checks or originating from unapproved publishers are blocked.
2. **Network Security & SSRF Protection**:
   - Downloads strictly use HTTPS on default port 443.
   - Redirect targets are validated against vendor host whitelists (`gemini.google`, `dl.google.com`, `github.com` release assets).
   - Localhost, link-local, and RFC 1918 private IP destinations are blocked.
3. **PE Header Validation**:
   - Binaries are verified for genuine `MZ` DOS signatures and `PE\0\0` headers.
   - Truncated files or HTML error pages disguised as executables are detected and rejected.
4. **Third-Party Consent Gate**:
   - Community-maintained distributions without corporate enterprise certificates (Grok Desktop) require explicit, provider-scoped user consent.

---

## 7. Troubleshooting

### Microsoft Store Does Not Open
- Ensure the Microsoft Store service is enabled:
  ```powershell
  Get-Service -Name AppXSvc, ClipSVC
  ```
- If running in an enterprise or domain environment where the Store is disabled by Group Policy, download the standalone package or contact your system administrator.

### PowerShell Script Execution Policy
If PowerShell blocks script execution:
```powershell
Set-ExecutionPolicy -Scope Process -ExecutionPolicy Bypass
.\install.ps1
```

### Provider Shows "Not Installed" Even Though Installed
- Ensure the application was installed in standard system paths:
  - Microsoft Store packages: `%ProgramFiles%\WindowsApps\`
  - User installations: `%LocalAppData%\Programs\` or `%LocalAppData%\Google\Gemini\`
- Click **"Rescan"** in the AI-Hub Gateway Dashboard to refresh registry and filesystem caches.
