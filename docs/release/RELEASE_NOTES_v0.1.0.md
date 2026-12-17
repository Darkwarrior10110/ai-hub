# AI-Hub v0.1.0 Release Notes

> [!NOTE]
> These are the historical release notes for **v0.1.0** (`2026-11-26`). For subsequent Linux AppImage packaging (`AI-Hub.AppImage`), updated Linux provider packaging (Anthropic APT for Claude Desktop, Snap `--edge` for Grok, AppImage for Kimi), in-app GUI installation, and TUI rendering fixes on `main`, see [CHANGELOG.md](../../CHANGELOG.md) (`[Unreleased]`) and [Linux Setup Guide](../installation/LINUX_SETUP.md).

**Release Date:** November 26, 2026
**Primary Target Platform:** Windows 11 / Windows 10 (x86_64)
**Secondary Platform:** Linux (Debian / Ubuntu / Parrot x86_64)
**Binary Artifacts:** `ai-hub-installer.exe`, `app.exe`, `install.ps1`

---

## Overview

We are pleased to announce the initial open-source release of **AI-Hub (v0.1.0)** — a native desktop AI application lifecycle manager, resource monitor, and multi-provider switcher.

AI-Hub provides a centralized native control center for managing official external desktop AI applications (ChatGPT, Claude, Gemini, Grok, Perplexity, and Kimi). By combining explicit process lifecycle control, two-stage shutdown verification, and single-instance Resource Saver switching, AI-Hub eliminates the memory bloat and background process sprawl associated with running multiple Electron-based AI applications simultaneously.

---

## Key Highlights

### 1. Six Supported AI Desktop Integrations
- **ChatGPT**: OpenAI desktop client (Microsoft Store package and Linux Snap).
- **Claude**: Anthropic Claude desktop client (Microsoft Store package and Linux Snap).
- **Gemini**: Google Gemini desktop client (verified Google Windows installer and Linux Snap).
- **Grok**: xAI Grok desktop client (community distribution by AnRkey and Debian package).
- **Perplexity**: Perplexity AI client (Microsoft Store package / Comet application and Linux Snap).
- **Kimi**: Moonshot AI Kimi desktop client (Microsoft Store package and Linux Snap).

### 2. High-Assurance Process Lifecycle Engineering
- **Anti-PID-Reuse Protection**: Every tracked process is paired with its 64-bit creation timestamp (`FILETIME` ticks on Windows, `/proc/<PID>/stat` jiffies on Linux) to eliminate accidental signaling of recycled PIDs.
- **Two-Stage Verified Shutdown**: Combines graceful window messaging (`WM_CLOSE` / `SIGTERM`) with independent verification and strictly bounded, policy-controlled force termination.
- **Companion Fleet Management**: Traverses process trees to track and clean up auxiliary Electron processes (crashpad handlers, GPU helpers, utility renderers).

### 3. Resource Saver Mode
- **Enforced Single-Instance Mode**: Serializes provider usage by cleanly stopping the active provider before launching a new one. Switch requests are safely aborted if the active provider has unsaved user drafts.
- **Advisory Mode**: Delivers live physical memory gauges, swap statistics, and high-pressure alerts without blocking concurrent launches.

### 4. Cyberpunk CLI Installer (`ai-hub-installer.exe`)
- Interactive keyboard-driven provider installer with TrueColor ANSI rendering.
- Automated unattended flags (`--all`, `--providers`, `--dry-run`, `--confirm-unverified`, `--no-launch`).
- Microsoft Store integration, Authenticode signature verification, and SSRF-hardened network downloads.

---

## Verification Summary

- **305 Rust unit and integration tests passing** (0 failures, 1 ignored).
- **39 Vitest frontend tests passing** (0 failures).
- **Live sequential switching verified** across Kimi, ChatGPT, Claude, and Gemini on Windows 11 x86_64.
- **Zero API keys collected**: Operates completely local-first without acting as an LLM proxy.
