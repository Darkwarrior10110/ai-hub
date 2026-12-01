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

| Provider | Primary Packaging | Discovery Method | Binary Execution Path |
|---|---|---|---|
| **ChatGPT** | Snap Package (`chatgpt-desktop`) | `snap list` & `/snap/bin/` | `/snap/bin/chatgpt-desktop` |
| **Claude** | Snap Package (`claude-desktop`) | `snap list` & `/snap/bin/` | `/snap/bin/claude-desktop` |
| **Gemini** | Snap Package (`gemini-desktop`) | `snap list` & `/snap/bin/` | `/snap/bin/gemini-desktop` |
| **Grok** | Debian Package / AppImage (`grok-desktop`) | `/usr/bin/` & `$PATH` | `grok-desktop` |
| **Perplexity** | Snap Package (`perplexity-desktop`) | `snap list` & `/snap/bin/` | `/snap/bin/perplexity-desktop` |
| **Kimi** | Snap Package (`kimi-desktop`) | `snap list` & `/snap/bin/` | `/snap/bin/kimi-desktop` |

### Installing Providers via Snap

```bash
# Install available AI desktop clients from the Snap Store
sudo snap install chatgpt-desktop
sudo snap install claude-desktop
sudo snap install gemini-desktop
sudo snap install perplexity-desktop
sudo snap install kimi-desktop
```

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

## 5. Troubleshooting on Linux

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
