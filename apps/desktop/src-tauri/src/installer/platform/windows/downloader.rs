use crate::installer::security::SecurityValidator;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RedirectStep {
    Reached(String),
    NextHop(String),
}

/// Evaluates and validates an individual HTTP redirect hop against security policy
pub fn process_redirect_step(
    current_url: &str,
    status_code: u16,
    redirect_target: &str,
    allowed_hosts: &[String],
) -> Result<RedirectStep, String> {
    // 1. Validate current URL
    let parsed = SecurityValidator::validate_url_against_hosts(current_url, allowed_hosts)
        .map_err(|e| format!("{e}"))?;

    if (200..=299).contains(&status_code) {
        return Ok(RedirectStep::Reached(current_url.to_string()));
    } else if (300..=399).contains(&status_code) {
        let clean_target = redirect_target.trim();
        if clean_target.is_empty() {
            return Err(format!(
                "HTTP redirect status {status_code} returned empty redirect destination from '{current_url}'"
            ));
        }

        // If redirect_target is relative, resolve against current_url
        let next_url = parsed
            .join(clean_target)
            .map_err(|e| format!("Failed to resolve redirect target '{clean_target}': {e}"))?
            .to_string();

        // Reject HTTPS to HTTP downgrade
        if !next_url.starts_with("https://") {
            return Err(format!(
                "Security violation: HTTPS to HTTP downgrade blocked on redirect: '{next_url}'"
            ));
        }

        // Pre-validate next hop against allowed host policy immediately
        let _ = SecurityValidator::validate_url_against_hosts(&next_url, allowed_hosts)
            .map_err(|e| format!("Next redirect destination validation failed: {e}"))?;

        Ok(RedirectStep::NextHop(next_url))
    } else {
        Err(format!(
            "HTTP server returned error status {status_code} for download URL '{current_url}'"
        ))
    }
}

pub trait Downloader: Send + Sync {
    fn download(
        &self,
        url: &str,
        destination: &Path,
        allowed_hosts: &[String],
    ) -> Result<u64, String>;
    fn resolve_redirect(&self, url: &str, allowed_hosts: &[String]) -> Result<String, String>;
}

#[derive(Debug, Default)]
pub struct SafeCurlDownloader;

impl SafeCurlDownloader {
    pub fn new() -> Self {
        Self
    }
}

impl Downloader for SafeCurlDownloader {
    fn download(
        &self,
        url: &str,
        destination: &Path,
        allowed_hosts: &[String],
    ) -> Result<u64, String> {
        // 1. Resolve redirects safely and validate effective URL against allowed hosts
        let effective_url = self.resolve_redirect(url, allowed_hosts)?;

        // 2. Prepare atomic temporary download target (.part)
        let part_file = destination.with_extension("part");
        if part_file.exists() {
            let _ = std::fs::remove_file(&part_file);
        }

        // 3. Execute curl safely with argument vector (no shell injection)
        let output = std::process::Command::new("curl.exe")
            .arg("-f") // Fail on HTTP 4xx/5xx
            .arg("-sS") // Silent with errors
            .arg("--proto")
            .arg("=https") // Enforce HTTPS only at curl level
            .arg("--connect-timeout")
            .arg("20")
            .arg("--max-time")
            .arg("600")
            .arg("-o")
            .arg(&part_file)
            .arg(&effective_url)
            .output()
            .map_err(|e| format!("Failed to launch curl.exe: {e}"))?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let _ = std::fs::remove_file(&part_file);
            return Err(format!(
                "Download failed (exit code {}): {}",
                output.status.code().unwrap_or(-1),
                stderr.trim()
            ));
        }

        // 4. Validate executable content: check threshold size and valid Windows PE MZ header
        let len =
            SecurityValidator::validate_downloaded_executable(&part_file, 1024).map_err(|e| {
                let _ = std::fs::remove_file(&part_file);
                format!("Downloaded file verification failed: {e}")
            })?;

        // 5. Atomic rename to destination
        if destination.exists() {
            let _ = std::fs::remove_file(destination);
        }
        std::fs::rename(&part_file, destination)
            .map_err(|e| format!("Failed to finalize downloaded file: {e}"))?;

        Ok(len)
    }

    fn resolve_redirect(&self, url: &str, allowed_hosts: &[String]) -> Result<String, String> {
        const MAX_REDIRECTS: usize = 10;
        let mut current_url = url.to_string();

        for hop in 0..MAX_REDIRECTS {
            SecurityValidator::validate_redirect_hops(hop, MAX_REDIRECTS)
                .map_err(|e| e.to_string())?;

            // Validate current URL against explicit allowed-host policy, HTTPS scheme, and reject userinfo
            let _ = SecurityValidator::validate_url_against_hosts(&current_url, allowed_hosts)
                .map_err(|e| format!("Redirect validation failed at hop {hop}: {e}"))?;

            // Query HTTP response headers and redirect target
            let output = std::process::Command::new("curl.exe")
                .arg("-sS")
                .arg("-I") // HEAD request
                .arg("--proto")
                .arg("=https")
                .arg("--max-time")
                .arg("15")
                .arg("--connect-timeout")
                .arg("10")
                .arg("-o")
                .arg("NUL")
                .arg("-w")
                .arg("%{http_code}\n%{redirect_url}")
                .arg(&current_url)
                .output()
                .map_err(|e| format!("Failed to execute curl redirect query: {e}"))?;

            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                return Err(format!(
                    "Curl query error on '{current_url}': {}",
                    stderr.trim()
                ));
            }

            let stdout = String::from_utf8_lossy(&output.stdout);
            let mut lines = stdout.lines();
            let code_str = lines.next().unwrap_or("").trim();
            let redirect_target = lines.next().unwrap_or("").trim();

            let status_code: u16 = code_str.parse().unwrap_or(0);

            match process_redirect_step(&current_url, status_code, redirect_target, allowed_hosts) {
                Ok(RedirectStep::Reached(final_url)) => return Ok(final_url),
                Ok(RedirectStep::NextHop(next_url)) => current_url = next_url,
                Err(err) => return Err(format!("Redirect validation failed at hop {hop}: {err}")),
            }
        }

        Err(
            SecurityValidator::validate_redirect_hops(MAX_REDIRECTS, MAX_REDIRECTS)
                .unwrap_err()
                .to_string(),
        )
    }
}
