## Description

Please include a summary of the change, the problem being resolved, and any relevant motivation or context.

Fixes #(issue)

---

## Type of Change

- [ ] Bug fix (non-breaking change which fixes an issue)
- [ ] New capability (non-breaking change adding provider discovery or lifecycle feature)
- [ ] Breaking change (fix or feature that alters existing IPC contracts or settings schemas)
- [ ] Documentation update (improving guides, README, or technical specifications)
- [ ] Refactoring / Performance optimization (no functional changes)

---

## Architectural & Safety Checklist

- [ ] **No API keys or credentials**: Change does not collect, log, or prompt for external AI provider API tokens.
- [ ] **Targeted process safety**: Does not introduce blanket termination (`killall`, `pkill`, broad taskkill).
- [ ] **PID reuse prevention**: Any process validation incorporates PID creation time checks (`creation_ticks`).
- [ ] **Platform isolation**: Platform-specific logic is cleanly isolated behind the `RuntimePlatform` trait.
- [ ] **Ownership bounds preserved**: External unmanaged processes are not terminated without explicit user authorization.

---

## Verification & Testing

Please describe the checks and tests you ran:

- [ ] `npm --prefix apps/desktop test` (Vitest frontend tests pass)
- [ ] `npm --prefix apps/desktop run lint` (ESLint checks pass)
- [ ] `cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets` (Rust unit & integration tests pass)
- [ ] `cargo fmt --check --manifest-path apps/desktop/src-tauri/Cargo.toml` (Rust formatting passes)
- [ ] Manual testing on host OS (describe below):

### Manual Verification Details:
<!-- Details of OS, provider state, and test steps performed -->
