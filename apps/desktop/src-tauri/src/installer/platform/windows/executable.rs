use crate::installer::{
    catalog::{InstallSource, InstallerProviderSpec},
    platform::windows::downloader::{Downloader, SafeCurlDownloader},
    report::{InstallStatus, ProviderInstallOutcome},
    security::{
        ProviderConsent, SecurityValidator, SignatureVerificationResult, SignatureVerifier,
    },
};
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

fn trim_unescaped_whitespace(s: &str) -> &str {
    let s_start = s.trim_start();
    let mut end = s_start.len();
    while end > 0 && s_start.as_bytes()[end - 1].is_ascii_whitespace() {
        let mut backslash_count = 0;
        let mut i = end - 1;
        while i > 0 && s_start.as_bytes()[i - 1] == b'\\' {
            backslash_count += 1;
            i -= 1;
        }
        if backslash_count % 2 == 1 {
            break;
        }
        end -= 1;
    }
    &s_start[..end]
}

fn parse_dn_elements(dn: &str) -> Vec<(String, String)> {
    let mut elements = Vec::new();
    let mut in_quotes = false;
    let mut escaped = false;
    let mut current = String::new();

    for ch in dn.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            current.push(ch);
            continue;
        }
        if ch == '"' {
            in_quotes = !in_quotes;
            current.push(ch);
            continue;
        }
        if (ch == ',' || ch == ';') && !in_quotes {
            let part = trim_unescaped_whitespace(&current);
            if let Some((k, v)) = part.split_once('=') {
                elements.push((k.trim().to_string(), clean_dn_value(v)));
            }
            current.clear();
            continue;
        }
        current.push(ch);
    }

    let part = trim_unescaped_whitespace(&current);
    if let Some((k, v)) = part.split_once('=') {
        elements.push((k.trim().to_string(), clean_dn_value(v)));
    }

    elements
}

fn clean_dn_value(val: &str) -> String {
    let trimmed = trim_unescaped_whitespace(val);
    let unquoted = if trimmed.starts_with('"') && trimmed.ends_with('"') && trimmed.len() >= 2 {
        &trimmed[1..trimmed.len() - 1]
    } else {
        trimmed
    };
    let mut result = String::new();
    let chars: Vec<char> = unquoted.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '\\' && i + 1 < chars.len() {
            let next_ch = chars[i + 1];
            // Check for RFC 4514 section 3 hex escape \XX (e.g. \20 = space, \2C = comma)
            if next_ch.is_ascii_hexdigit()
                && i + 2 < chars.len()
                && chars[i + 2].is_ascii_hexdigit()
            {
                let hex_str: String = [next_ch, chars[i + 2]].iter().collect();
                if let Ok(byte_val) = u8::from_str_radix(&hex_str, 16) {
                    result.push(byte_val as char);
                    i += 3;
                    continue;
                }
            }
            // Check for RFC 4514 escaped characters: " + , ; < = > \ # and space
            if matches!(
                next_ch,
                ',' | ';' | '=' | '"' | '\\' | '+' | '<' | '>' | '#' | ' '
            ) {
                result.push(next_ch);
                i += 2;
                continue;
            }
        }
        result.push(ch);
        i += 1;
    }
    result.trim().to_string()
}

/// Strictly matches digital signature publisher identity without allowing substring spoofing,
/// properly parsing X.509 Distinguished Name (DN) elements with quoted strings and escaped characters.
pub fn matches_publisher_name(actual: &str, expected: &str) -> bool {
    let actual_trimmed = trim_unescaped_whitespace(actual);
    let expected_trimmed = trim_unescaped_whitespace(expected);
    if actual_trimmed.eq_ignore_ascii_case(expected_trimmed) {
        return true;
    }

    let actual_clean = clean_dn_value(actual_trimmed);
    let expected_clean = clean_dn_value(expected_trimmed);
    if actual_clean.eq_ignore_ascii_case(&expected_clean) {
        return true;
    }

    let lower_expected = expected_clean.to_lowercase();
    for (k, v) in parse_dn_elements(actual_trimmed) {
        let k_clean = k.trim().to_uppercase();
        let v_clean = v.trim().to_lowercase();
        if (k_clean == "CN" || k_clean == "O") && v_clean == lower_expected {
            return true;
        }
    }
    false
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcessExecutionOutcome {
    Success,
    ExitCode(i32),
    ExitCodeWithDetails(i32, String),
    TimedOut(Duration),
    Cancelled(String),
}

pub trait InstallerProcessSpawner: Send + Sync + std::fmt::Debug {
    fn run_installer(
        &self,
        exe_path: &Path,
        args: &[String],
        timeout: Duration,
    ) -> Result<ProcessExecutionOutcome, String>;
}

#[derive(Debug, Clone)]
pub struct NativeInstallerProcessSpawner {
    default_timeout: Duration,
}

impl Default for NativeInstallerProcessSpawner {
    fn default() -> Self {
        Self::new()
    }
}

impl NativeInstallerProcessSpawner {
    pub fn new() -> Self {
        Self {
            default_timeout: Duration::from_secs(600),
        }
    }

    pub fn with_timeout(timeout: Duration) -> Self {
        Self {
            default_timeout: timeout,
        }
    }
}

impl InstallerProcessSpawner for NativeInstallerProcessSpawner {
    fn run_installer(
        &self,
        exe_path: &Path,
        args: &[String],
        timeout: Duration,
    ) -> Result<ProcessExecutionOutcome, String> {
        let effective_timeout = if timeout.is_zero() {
            self.default_timeout
        } else {
            timeout
        };

        let mut cmd = std::process::Command::new(exe_path);
        cmd.args(args);
        cmd.stdout(std::process::Stdio::piped());
        cmd.stderr(std::process::Stdio::piped());

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Failed to spawn installer process '{:?}': {e}", exe_path))?;

        let stdout_handle = child.stdout.take();
        let stderr_handle = child.stderr.take();

        let stdout_thread = std::thread::spawn(move || {
            let mut out = Vec::new();
            if let Some(mut stream) = stdout_handle {
                let _ = std::io::Read::read_to_end(&mut stream, &mut out);
            }
            out
        });
        let stderr_thread = std::thread::spawn(move || {
            let mut err = Vec::new();
            if let Some(mut stream) = stderr_handle {
                let _ = std::io::Read::read_to_end(&mut stream, &mut err);
            }
            err
        });

        let start = std::time::Instant::now();
        let check_interval = Duration::from_millis(100);

        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    let stdout_bytes = stdout_thread.join().unwrap_or_default();
                    let stderr_bytes = stderr_thread.join().unwrap_or_default();
                    let stdout = String::from_utf8_lossy(&stdout_bytes);
                    let stderr = String::from_utf8_lossy(&stderr_bytes);
                    let diag = format!("{} {}", stdout.trim(), stderr.trim())
                        .trim()
                        .to_string();

                    let code = status.code().unwrap_or(-1);
                    if code == 0 {
                        return Ok(ProcessExecutionOutcome::Success);
                    } else if code == 1223 || code == -1978335189 {
                        return Ok(ProcessExecutionOutcome::Cancelled(format!(
                            "Exit code {code} indicates user cancellation"
                        )));
                    } else if !diag.is_empty() {
                        return Ok(ProcessExecutionOutcome::ExitCodeWithDetails(code, diag));
                    } else {
                        return Ok(ProcessExecutionOutcome::ExitCode(code));
                    }
                }
                Ok(None) => {
                    if start.elapsed() >= effective_timeout {
                        let pid = child.id();
                        #[cfg(windows)]
                        {
                            // Terminate process tree to avoid orphaned child/grandchild processes
                            let _ = std::process::Command::new("taskkill.exe")
                                .arg("/F")
                                .arg("/T")
                                .arg("/PID")
                                .arg(pid.to_string())
                                .output();
                        }
                        let _ = child.kill();
                        let _ = child.wait();
                        let _ = stdout_thread.join();
                        let _ = stderr_thread.join();
                        return Ok(ProcessExecutionOutcome::TimedOut(effective_timeout));
                    }
                    std::thread::sleep(check_interval);
                }
                Err(e) => {
                    let pid = child.id();
                    #[cfg(windows)]
                    {
                        let _ = std::process::Command::new("taskkill.exe")
                            .arg("/F")
                            .arg("/T")
                            .arg("/PID")
                            .arg(pid.to_string())
                            .output();
                    }
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = stdout_thread.join();
                    let _ = stderr_thread.join();
                    return Err(format!("Error while waiting on installer process: {e}"));
                }
            }
        }
    }
}

pub struct WindowsExecutableInstaller {
    downloader: Box<dyn Downloader>,
    verifier: Box<dyn SignatureVerifier>,
    spawner: Box<dyn InstallerProcessSpawner>,
    timeout: Duration,
}

impl WindowsExecutableInstaller {
    pub fn new(verifier: Box<dyn SignatureVerifier>) -> Self {
        Self {
            downloader: Box::new(SafeCurlDownloader::new()),
            verifier,
            spawner: Box::new(NativeInstallerProcessSpawner::new()),
            timeout: Duration::from_secs(600),
        }
    }

    pub fn with_deps(
        downloader: Box<dyn Downloader>,
        verifier: Box<dyn SignatureVerifier>,
        spawner: Box<dyn InstallerProcessSpawner>,
    ) -> Self {
        Self {
            downloader,
            verifier,
            spawner,
            timeout: Duration::from_secs(600),
        }
    }

    pub fn with_deps_and_timeout(
        downloader: Box<dyn Downloader>,
        verifier: Box<dyn SignatureVerifier>,
        spawner: Box<dyn InstallerProcessSpawner>,
        timeout: Duration,
    ) -> Self {
        Self {
            downloader,
            verifier,
            spawner,
            timeout,
        }
    }

    fn generate_temp_path(&self, prefix: &str) -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(1);
        let pid = std::process::id();
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!("{prefix}_{pid}_{nanos}_{seq}.exe"))
    }

    pub fn install(
        &self,
        spec: &InstallerProviderSpec,
        consent: &ProviderConsent,
    ) -> ProviderInstallOutcome {
        let source = match &spec.windows_source {
            Some(s) => s,
            None => {
                return ProviderInstallOutcome {
                    provider_id: spec.id,
                    display_name: spec.display_name.clone(),
                    status: InstallStatus::Failed,
                    message: "No Windows installation source configured".to_string(),
                    installed_location: None,
                };
            }
        };

        match source {
            InstallSource::DirectDownload {
                url,
                allowed_hosts,
                publisher_name,
                is_third_party,
                ..
            } => {
                let temp_path = self.generate_temp_path(&format!("ai_hub_{}", spec.id.as_str()));

                // 1. Download with allowed host policy
                if let Err(e) = self.downloader.download(url, &temp_path, allowed_hosts) {
                    let _ = std::fs::remove_file(&temp_path);
                    return ProviderInstallOutcome {
                        provider_id: spec.id,
                        display_name: spec.display_name.clone(),
                        status: InstallStatus::Failed,
                        message: format!("Download failed: {e}"),
                        installed_location: None,
                    };
                }

                // 2. Defense-in-depth: Unconditionally validate PE executable header
                if let Err(e) = SecurityValidator::validate_downloaded_executable(&temp_path, 1024)
                {
                    let _ = std::fs::remove_file(&temp_path);
                    return ProviderInstallOutcome {
                        provider_id: spec.id,
                        display_name: spec.display_name.clone(),
                        status: InstallStatus::Failed,
                        message: format!(
                            "Security verification failed: Invalid PE executable: {e}"
                        ),
                        installed_location: None,
                    };
                }

                // 3. Authenticode signature check and publisher validation
                let sig_result = self.verifier.verify(&temp_path);

                // Reject tampered binaries (digest hash mismatch) immediately
                if let SignatureVerificationResult::UntrustedOrSelfSigned { reason, .. } =
                    &sig_result
                {
                    let r_lower = reason.to_lowercase();
                    if r_lower.contains("hash mismatch") || r_lower.contains("tampered") {
                        let _ = std::fs::remove_file(&temp_path);
                        return ProviderInstallOutcome {
                            provider_id: spec.id,
                            display_name: spec.display_name.clone(),
                            status: InstallStatus::Failed,
                            message: format!(
                                "Security verification failed: Binary integrity check failed ({reason}). Executable has been tampered with or corrupted. Execution blocked."
                            ),
                            installed_location: None,
                        };
                    }
                }

                if let Some(expected_pub) = publisher_name {
                    if let Some(actual_publisher) = sig_result.publisher() {
                        if !matches_publisher_name(actual_publisher, expected_pub) {
                            let _ = std::fs::remove_file(&temp_path);
                            return ProviderInstallOutcome {
                                provider_id: spec.id,
                                display_name: spec.display_name.clone(),
                                status: InstallStatus::Failed,
                                message: format!(
                                    "Security verification failed: Signature publisher '{actual_publisher}' does not match mandatory expected publisher '{expected_pub}'. Execution blocked."
                                ),
                                installed_location: None,
                            };
                        }
                    }
                }

                let requires_consent = *is_third_party || !sig_result.is_trusted();

                if requires_consent && !consent.has_consent(spec.id) {
                    let _ = std::fs::remove_file(&temp_path);
                    let reason = match &sig_result {
                        SignatureVerificationResult::Valid { publisher, .. } => {
                            format!("Third-party distribution by {publisher}")
                        }
                        SignatureVerificationResult::UntrustedOrSelfSigned { reason, .. } => {
                            format!("Untrusted or self-signed signature: {reason}")
                        }
                        SignatureVerificationResult::NotSigned => {
                            "Executable is not digitally signed".to_string()
                        }
                        SignatureVerificationResult::Unavailable(u) => {
                            format!("Signature verification unavailable: {u}")
                        }
                    };

                    return ProviderInstallOutcome {
                        provider_id: spec.id,
                        display_name: spec.display_name.clone(),
                        status: InstallStatus::SkippedByUser,
                        message: format!(
                            "Execution skipped: unverified publisher/third-party package for provider {} ({reason}). Provider-scoped user consent was not granted.",
                            spec.display_name
                        ),
                        installed_location: None,
                    };
                }

                // 3. Safe bounded process spawn
                let outcome = self.spawner.run_installer(&temp_path, &[], self.timeout);
                let _ = std::fs::remove_file(&temp_path);

                match outcome {
                    Ok(ProcessExecutionOutcome::Success) => ProviderInstallOutcome {
                        provider_id: spec.id,
                        display_name: spec.display_name.clone(),
                        status: InstallStatus::Success,
                        message: "Installer executed successfully".to_string(),
                        installed_location: None,
                    },
                    Ok(ProcessExecutionOutcome::Cancelled(reason)) => ProviderInstallOutcome {
                        provider_id: spec.id,
                        display_name: spec.display_name.clone(),
                        status: InstallStatus::SkippedByUser,
                        message: format!("Installer cancelled by user: {reason}"),
                        installed_location: None,
                    },
                    Ok(ProcessExecutionOutcome::TimedOut(dur)) => ProviderInstallOutcome {
                        provider_id: spec.id,
                        display_name: spec.display_name.clone(),
                        status: InstallStatus::Failed,
                        message: format!("Installer process execution timed out after {dur:?}"),
                        installed_location: None,
                    },
                    Ok(ProcessExecutionOutcome::ExitCode(code)) => ProviderInstallOutcome {
                        provider_id: spec.id,
                        display_name: spec.display_name.clone(),
                        status: InstallStatus::Failed,
                        message: format!("Installer completed with non-zero exit code: {code}"),
                        installed_location: None,
                    },
                    Ok(ProcessExecutionOutcome::ExitCodeWithDetails(code, details)) => {
                        ProviderInstallOutcome {
                            provider_id: spec.id,
                            display_name: spec.display_name.clone(),
                            status: InstallStatus::Failed,
                            message: format!(
                                "Installer completed with non-zero exit code: {code} ({details})"
                            ),
                            installed_location: None,
                        }
                    }
                    Err(e) => ProviderInstallOutcome {
                        provider_id: spec.id,
                        display_name: spec.display_name.clone(),
                        status: InstallStatus::Failed,
                        message: format!("Failed to execute installer process: {e}"),
                        installed_location: None,
                    },
                }
            }
            InstallSource::PageResolvedDownload {
                page_url,
                allowed_hosts,
                publisher_name,
            } => {
                // 1. Resolve redirect safely against allowed hosts
                let download_url = match self.downloader.resolve_redirect(page_url, allowed_hosts) {
                    Ok(u) => u,
                    Err(e) => {
                        return ProviderInstallOutcome {
                            provider_id: spec.id,
                            display_name: spec.display_name.clone(),
                            status: InstallStatus::Failed,
                            message: format!(
                                "Failed to resolve installer download URL from {page_url}: {e}"
                            ),
                            installed_location: None,
                        };
                    }
                };

                let temp_path = self.generate_temp_path(&format!("ai_hub_{}", spec.id.as_str()));

                // 2. Download from resolved destination
                if let Err(e) = self
                    .downloader
                    .download(&download_url, &temp_path, allowed_hosts)
                {
                    let _ = std::fs::remove_file(&temp_path);
                    return ProviderInstallOutcome {
                        provider_id: spec.id,
                        display_name: spec.display_name.clone(),
                        status: InstallStatus::Failed,
                        message: format!("Download failed from {download_url}: {e}"),
                        installed_location: None,
                    };
                }

                // 3. Defense-in-depth: Unconditionally validate PE executable header
                if let Err(e) = SecurityValidator::validate_downloaded_executable(&temp_path, 1024)
                {
                    let _ = std::fs::remove_file(&temp_path);
                    return ProviderInstallOutcome {
                        provider_id: spec.id,
                        display_name: spec.display_name.clone(),
                        status: InstallStatus::Failed,
                        message: format!(
                            "Security verification failed: Invalid PE executable: {e}"
                        ),
                        installed_location: None,
                    };
                }

                // 4. Mandatory publisher verification:
                // Providers requiring a specific publisher (e.g. Gemini requiring Google LLC)
                // must ALWAYS match. A mismatched or untrusted Google signature must NEVER pass.
                let sig_result = self.verifier.verify(&temp_path);
                let matches_publisher = match &sig_result {
                    SignatureVerificationResult::Valid { publisher, .. } => {
                        matches_publisher_name(publisher, publisher_name)
                    }
                    _ => false,
                };

                if !matches_publisher {
                    let _ = std::fs::remove_file(&temp_path);
                    let actual_publisher = sig_result.publisher().unwrap_or("unverified/unsigned");
                    return ProviderInstallOutcome {
                        provider_id: spec.id,
                        display_name: spec.display_name.clone(),
                        status: InstallStatus::Failed,
                        message: format!(
                            "Security verification failed: Signature publisher '{actual_publisher}' does not match mandatory expected publisher '{publisher_name}'. Execution blocked."
                        ),
                        installed_location: None,
                    };
                }

                // 4. Safe bounded process spawn
                let outcome = self.spawner.run_installer(&temp_path, &[], self.timeout);
                let _ = std::fs::remove_file(&temp_path);

                match outcome {
                    Ok(ProcessExecutionOutcome::Success) => ProviderInstallOutcome {
                        provider_id: spec.id,
                        display_name: spec.display_name.clone(),
                        status: InstallStatus::Success,
                        message: format!(
                            "Installer executed successfully (source: {download_url})"
                        ),
                        installed_location: None,
                    },
                    Ok(ProcessExecutionOutcome::Cancelled(reason)) => ProviderInstallOutcome {
                        provider_id: spec.id,
                        display_name: spec.display_name.clone(),
                        status: InstallStatus::SkippedByUser,
                        message: format!("Installer cancelled by user: {reason}"),
                        installed_location: None,
                    },
                    Ok(ProcessExecutionOutcome::TimedOut(dur)) => ProviderInstallOutcome {
                        provider_id: spec.id,
                        display_name: spec.display_name.clone(),
                        status: InstallStatus::Failed,
                        message: format!("Installer process execution timed out after {dur:?}"),
                        installed_location: None,
                    },
                    Ok(ProcessExecutionOutcome::ExitCode(code)) => ProviderInstallOutcome {
                        provider_id: spec.id,
                        display_name: spec.display_name.clone(),
                        status: InstallStatus::Failed,
                        message: format!("Installer exited with non-zero exit code: {code}"),
                        installed_location: None,
                    },
                    Ok(ProcessExecutionOutcome::ExitCodeWithDetails(code, details)) => {
                        ProviderInstallOutcome {
                            provider_id: spec.id,
                            display_name: spec.display_name.clone(),
                            status: InstallStatus::Failed,
                            message: format!(
                                "Installer completed with non-zero exit code: {code} ({details})"
                            ),
                            installed_location: None,
                        }
                    }
                    Err(e) => ProviderInstallOutcome {
                        provider_id: spec.id,
                        display_name: spec.display_name.clone(),
                        status: InstallStatus::Failed,
                        message: format!("Failed to spawn installer process: {e}"),
                        installed_location: None,
                    },
                }
            }
            _ => ProviderInstallOutcome {
                provider_id: spec.id,
                display_name: spec.display_name.clone(),
                status: InstallStatus::Failed,
                message: "Unsupported install source for executable backend".to_string(),
                installed_location: None,
            },
        }
    }
}
