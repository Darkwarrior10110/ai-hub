# Linux Setup & Installation Guide

This guide covers system prerequisites, application discovery mechanisms, desktop integration, and troubleshooting for **AI-Hub** on Linux distributions.

---

## 1. Supported Linux Distributions

AI-Hub is tested and verified on:
- **Debian 12 / 13 (Bookworm / Trixie)**
- **Ubuntu 22.04 LTS / 24.04 LTS**
- **Parrot OS 6.x / 7.x**
- Compatible Debian-based and systemd distributions.

---

## 2. System Prerequisites

### Build and Runtime Dependencies

To build or run AI-Hub natively on Linux, install the required GTK, WebKit2GTK, and OpenSSL libraries:

```bash
sudo apt update

sudo apt install -y \
  build-essential \
  curl \
  wget \
  file \
  libgtk-3-dev \
  libwebkit2gtk-4.1-dev \
  libssl-dev \
  snapd
```

Ensure the Snap daemon service is running:
```bash
sudo systemctl enable --now snapd.socket
sudo ln -s /var/lib/snapd/snap /snap
```

---

## 3. Supported Providers & Packaging on Linux

All six providers are integrated end-to-end across detection, installation, launch, and lifecycle monitoring (`apps/desktop/src-tauri/src/installer/catalog.rs`, `apps/desktop/src-tauri/src/installer/platform/linux/detector.rs`, and `apps/desktop/src-tauri/src/registry/provider_registry.rs`):

| Provider | Primary Packaging & Source | Detection Behavior | Limitations & Notes |
|---|---|---|---|
| **ChatGPT** | Snap Store (`chatgpt-desktop-linux`) | Checks `snap list` (`chatgpt-desktop-linux` and legacy `chatgpt-desktop`), `/snap/bin/`, and `.desktop` entries | Installs `chatgpt-desktop-linux` for new installs while preserving pre-existing `chatgpt-desktop` hosts |
| **Claude Desktop** | Official Anthropic Signed APT Repository (`claude-desktop`) | Checks `dpkg`, verified native ELF GUI binaries (`/usr/lib/claude-desktop/claude-desktop`, `/usr/bin/claude-desktop`, etc.), and `.desktop` entries; rejects non-GUI targets | Official Anthropic beta supports Debian 12+, Ubuntu 22.04+, and APT derivatives (such as Parrot OS 7.3) on `amd64`/`arm64`; verifies GPG key fingerprint `31DDDE24DDFAB679F42D7BD2BAA929FF1A7ECACE` and requires `sudo`/`pkexec` |
| **Gemini** | Snap Store (`gemini-desktop`) | Checks `snap list` (`gemini-desktop`), `/snap/bin/gemini-desktop`, and `.desktop` entries | Requires `snapd` for automated installation |
| **Grok** | Snap Store `--edge` (`grok-desktop`, community) | Checks `snap list` (`grok-desktop`), `/snap/bin/grok-desktop`, and `.desktop` entries | Community edge channel build; requires `snapd` |
| **Perplexity** | Snap Store (`perplexity-desktop`) | Checks `snap list` (`perplexity-desktop`), `/snap/bin/perplexity-desktop`, and `.desktop` entries | Requires `snapd` |
| **Kimi** | Direct HTTPS GitHub AppImage (`bigjoe420/kimi-desktop-linux` v0.1.4 `Kimi_0.1.4_amd64.AppImage`) | Verifies executable `x86_64` ELF64 AppImage in `~/.local/share/ai-hub/apps/kimi/` and `.desktop` entry `ai-hub-kimi.desktop` (with `kimi-desktop` Snap fallback during gateway discovery) | Third-party community build requiring user selection / explicit consent (`--confirm-unverified=kimi` or dashboard prompt); `x86_64` (`amd64`) only |

Providers can be installed either from the interactive CLI/AppImage first-run installer or individually from the AI-Hub Gateway Dashboard (`install_provider` checks whether a provider is already installed before running installation to avoid unnecessary reinstalls).

### Manual Package Installation Reference

```bash
# Snap-distributed providers (requires snapd)
sudo snap install chatgpt-desktop-linux
sudo snap install gemini-desktop
sudo snap install grok-desktop --edge
sudo snap install perplexity-desktop
```

Claude Desktop (`claude-desktop`) and Kimi (`Kimi_0.1.4_amd64.AppImage`) are configured automatically by `ai-hub-installer` (or the Gateway Dashboard **Install** button) with GPG fingerprint / ELF64 validation.

---

## 4. Linux Runtime Architecture

AI-Hub's Linux runtime (`apps/desktop/src-tauri/src/runtime/linux.rs` & `snap.rs`) interacts directly with Linux kernel abstractions:

### 4.1. Snap Discovery Engine (`snap.rs`)
- Invokes `/usr/bin/snap list --color=never --unicode=never` with a deterministic 5-second execution timeout.
- Custom pure parser extracts package name, version, rev, tracking channel, and publisher notes (`canonical**`).
- Generic-naming guards prevent false positives: package names consisting only of generic words (like `ai`, `chat`, or `desktop`) are discarded.

### 4.2. Process State & Verification (`/procfs`)
- Non-intrusive process health checks inspect `/proc/<PID>/stat`.
- **Zombie Process Filter**: If a process entry exists in `/proc` but its state is `'Z'` (Zombie) or `'X'` (Dead), AI-Hub correctly treats it as terminated.
- **PID Creation Ticks**: AI-Hub extracts field 22 (`starttime`) from `/proc/<PID>/stat` to record process creation jiffies, preventing PID reuse collisions.

### 4.3. POSIX Signal Dispatch
- **Graceful Termination**: AI-Hub sends standard `SIGTERM` (signal 15) to allow applications to persist session state.
- **Controlled Force Termination**: If graceful exit times out and `allow_force_termination` is enabled by user policy, `SIGKILL` (signal 9) is dispatched to the specific verified PID. Indiscriminate `killall` or `pkill` commands are strictly forbidden.

### 4.4. Memory Reporting
- Reads system memory and swap utilization by parsing `/proc/meminfo` (`MemTotal`, `MemAvailable`, `MemFree`, `Buffers`, `Cached`, `SwapTotal`, `SwapFree`).

---

## 5. Linux AppImage Distribution (`AI-Hub.AppImage`)

AI-Hub provides a self-contained Type-2 Linux AppImage (`AI-Hub.AppImage`) for `x86_64` systems that integrates first-run setup with the existing Linux installer and launches directly on every subsequent run.

**No source repository or development toolchain required for end users:** Running the distributed `AI-Hub.AppImage` does **not** require cloning this repository or installing Rust, Cargo, Node.js, or npm.

### Bundled Components vs. External Providers

- **Bundled inside `AI-Hub.AppImage`**: `AppRun`, `usr/bin/ai-hub-appimage` (first-run bootstrapper/launcher), `usr/bin/ai-hub-installer` (Linux installer), `usr/bin/ai-hub` (Tauri GUI gateway), `.desktop` template, and application icon.
- **Installed separately on the host**: External AI provider applications (ChatGPT, Gemini, Claude Desktop, Grok, Perplexity, Kimi) are **not** bundled inside the AppImage; the installer downloads/installs selected missing providers separately via Snap, official Anthropic APT, or per-user AppImage.

### Launching `AI-Hub.AppImage`

```bash
# From terminal:
chmod +x AI-Hub.AppImage
./AI-Hub.AppImage
```

- **Graphical File Manager**: Mark `AI-Hub.AppImage` executable in file properties and double-click (or choose Execute). If your desktop environment does not have FUSE enabled (`libfuse2` / `fusermount`), run `APPIMAGE_EXTRACT_AND_RUN=1 ./AI-Hub.AppImage`.
- **Supported Bootstrapper Options**:
  - `-h`, `--help` — Print AppImage help and first-run flag forwarding usage
  - `-v`, `--version` — Print AI-Hub version
  - `--check-install` — Verify per-user installation integrity without launching
  - Initial installer flags (`-a`/`--all`, `-p`/`--providers`, `-y`/`--yes`, `--confirm-unverified`, `--dry-run`) are forwarded to `ai-hub-installer` during first-run setup.

### Building `AI-Hub.AppImage` from Source

```bash
./apps/desktop/linux/build-appimage.sh
```

Build outputs (`dist/` and `target/` are gitignored; release binaries are published separately as GitHub Release assets):
- `apps/desktop/src-tauri/target/release/bundle/appimage/AI-Hub.AppImage`
- `dist/linux/AI-Hub.AppImage`

### Runtime Requirements

- **Architecture**: Linux `x86_64` (`amd64`; `build-appimage.sh` also accepts native `aarch64` builds when compiled on ARM64 Linux)
- **C Library**: GLIBC compatible with the build host (GLIBC 2.41+ when built on Debian 13 / Parrot OS 7.3)
- **AppImage Execution**: `libfuse2` / `fusermount` (or `APPIMAGE_EXTRACT_AND_RUN=1` where FUSE is unavailable)
- **Desktop GUI Runtime Libraries**: GTK 3 (`libgtk-3-0` / `libgtk-3-0t64`), WebKit2GTK 4.1 (`libwebkit2gtk-4.1-0`), `libsoup-3.0-0`, `libjavascriptcoregtk-4.1-0` (checked on first launch and installed via APT if missing)
- **Installer & Provider Tools**: `curl`, `gnupg` (`gpg`), `sudo` or `pkexec` (for privileged APT/Snap package installs when required), and `snapd` for Snap-distributed providers (`ChatGPT`, `Gemini`, `Grok`, `Perplexity`)
- **Terminal Emulator (when launched from a graphical file manager)**: `konsole`, `gnome-terminal`, `xfce4-terminal`, `mate-terminal`, `kitty`, `alacritty`, `qterminal`, `terminator`, `tilix`, `zutty`, `xterm`, or `x-terminal-emulator`

### First Launch vs. Subsequent Launches

1. **First Launch**:
   - Refuses execution if invoked as `root` (`effective_uid == 0`) to protect user config/data ownership.
   - Verifies per-user installation integrity (`$XDG_STATE_HOME/ai-hub/installation-state.json`, `$HOME/.local/bin/ai-hub` ELF64 + SHA-256 + size, and `$XDG_DATA_HOME/applications/ai-hub.desktop`).
   - Acquires an exclusive advisory lock (`$XDG_STATE_HOME/ai-hub/install.lock`) to prevent concurrent installation attempts.
   - Opens a visible terminal window when launched from a graphical file manager (retaining the window on errors via `AI_HUB_TERMINAL_HOLD_SECS`, default `15`s).
   - Checks runtime dependencies and invokes the bundled `ai-hub-installer` (supporting all 6 providers: ChatGPT, Gemini, Claude, Grok, Perplexity, Kimi), requesting `sudo` / `pkexec` authentication **only** for operations that require elevated privileges.
   - If authentication is cancelled, dependencies fail, or installation is interrupted, metadata is not marked complete so opening the AppImage again retries cleanly.
   - Atomically installs the AI-Hub GUI executable (`~/.local/bin/ai-hub`), desktop entry (`~/.local/share/applications/ai-hub.desktop`), icon, and verified state metadata, then launches the AI-Hub GUI strictly as the regular logged-in user (never as root).
2. **Subsequent Launches**:
   - Directly launches the installed `~/.local/bin/ai-hub` GUI without opening a terminal, invoking the installer, requesting `sudo`, or reinstalling providers.

### Terminal Rendering & PTY Verification

- On Linux raw-mode PTYs (`crossterm::terminal::enable_raw_mode()`, where `OPOST` output post-processing is disabled), bare `\n` newlines do not reset the column to `0`, causing stair-stepped borders and misaligned provider rows.
- `apps/desktop/src-tauri/src/installer/ui/selection.rs` normalizes rendered selection frames to CRLF (`\r\n`) while raw mode is active (`#[cfg(not(windows))]`), while keeping `format_selection_box()` output and Windows behavior unchanged.
- `apps/desktop/src-tauri/src/installer/ui/mod.rs` provides `terminal_display_width()` (stripping ANSI CSI escapes and measuring terminal display width rather than UTF-8 byte length) so `format_security_notice_box` in `src/bin/installer.rs` aligns multi-byte symbols such as `▲ SECURITY NOTICE: THIRD-PARTY DISTRIBUTION DETECTED` correctly.
- Regression coverage (`test_linux_pty_raw_mode_crlf_redraw_and_termios_restore`) verifies raw-mode activation, CRLF line endings with zero bare LF bytes, cursor redraw behavior, and terminal-mode restoration using `libc::openpty` (automated PTY verification rather than a live desktop Konsole visual capture).

---

## 6. Troubleshooting on Linux

### WebKit2GTK DMA-BUF Graphics Issues
On certain graphics drivers (e.g., proprietary NVIDIA drivers or virtualized display environments), WebKit2GTK may display a black screen or fail to render. Run AI-Hub with DMA-BUF compositing disabled:

```bash
WEBKIT_DISABLE_DMABUF_RENDERER=1 \
WEBKIT_DISABLE_COMPOSITING_MODE=1 \
npm --prefix apps/desktop run tauri dev
```

### Snap Applications Not Found
If applications installed via Snap do not appear in the discovery list:
1. Verify `/snap/bin` is in your environment `$PATH`:
   ```bash
   echo $PATH | grep -q "/snap/bin" && echo "OK" || echo "Missing /snap/bin"
   ```
2. Log out and back in, or add to your shell profile:
   ```bash
   export PATH="/snap/bin:$PATH"
   ```
3. Restart the `snapd` service:
   ```bash
   sudo systemctl restart snapd
   ```
