use crate::installer::security::SecurityValidator;
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;
use std::process::Command;

const MAX_REDIRECT_HOPS: usize = 8;

/// Abstraction for safe HTTPS downloads on Linux (injectable for unit testing).
pub trait LinuxDownloader: Send + Sync + std::fmt::Debug {
    fn resolve_redirect(&self, url: &str, allowed_hosts: &[String]) -> Result<String, String>;
    fn download(
        &self,
        url: &str,
        destination: &Path,
        allowed_hosts: &[String],
    ) -> Result<u64, String>;
}

/// Validates and advances one HTTP redirect hop using HTTPS-only & host allowlist rules.
pub fn evaluate_redirect_hop(
    current_url: &str,
    status_code: u16,
    location_header: &str,
    allowed_hosts: &[String],
) -> Result<Option<String>, String> {
    let parsed = SecurityValidator::validate_url_against_hosts(current_url, allowed_hosts)
        .map_err(|e| format!("{e}"))?;

    if (200..=299).contains(&status_code) {
        return Ok(None);
    }

    if (300..=399).contains(&status_code) {
        let target = location_header.trim();
        if target.is_empty() {
            return Err(format!(
                "HTTP redirect status {status_code} returned empty Location header for '{current_url}'"
            ));
        }

        let next_url = parsed
            .join(target)
            .map_err(|e| format!("Failed to resolve redirect target '{target}': {e}"))?
            .to_string();

        if !next_url.starts_with("https://") {
            return Err(format!(
                "Security violation: HTTPS to HTTP downgrade blocked on redirect: '{next_url}'"
            ));
        }

        SecurityValidator::validate_url_against_hosts(&next_url, allowed_hosts)
            .map_err(|e| format!("Redirect target host validation failed: {e}"))?;

        return Ok(Some(next_url));
    }

    Err(format!(
        "HTTP server returned error status {status_code} for URL '{current_url}'"
    ))
}

#[derive(Debug, Default)]
pub struct SafeLinuxCurlDownloader;

impl SafeLinuxCurlDownloader {
    pub fn new() -> Self {
        Self
    }

    fn probe_hop(&self, url: &str) -> Result<(u16, String), String> {
        let output = Command::new("curl")
            .arg("-I")
            .arg("-sS")
            .arg("--proto")
            .arg("=https")
            .arg("--connect-timeout")
            .arg("15")
            .arg("--max-time")
            .arg("30")
            .arg("-w")
            .arg("\n__AIHUB_STATUS__:%{http_code}\n__AIHUB_LOC__:%{redirect_url}")
            .arg(url)
            .output()
            .map_err(|e| format!("Failed to execute 'curl' to verify '{url}': {e}"))?;

        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr);
            return Err(format!(
                "HTTPS probe via curl failed for '{url}': {}",
                err.trim()
            ));
        }

        let stdout = String::from_utf8_lossy(&output.stdout);
        let mut status_code: Option<u16> = None;
        let mut location = String::new();

        for line in stdout.lines() {
            if let Some(val) = line.strip_prefix("__AIHUB_STATUS__:") {
                status_code = val.trim().parse::<u16>().ok();
            } else if let Some(val) = line.strip_prefix("__AIHUB_LOC__:") {
                location = val.trim().to_string();
            }
        }

        let code = status_code
            .ok_or_else(|| format!("Failed to parse HTTP status code while probing '{url}'"))?;

        Ok((code, location))
    }
}

impl LinuxDownloader for SafeLinuxCurlDownloader {
    fn resolve_redirect(&self, url: &str, allowed_hosts: &[String]) -> Result<String, String> {
        let mut current = url.to_string();
        for hop in 0..=MAX_REDIRECT_HOPS {
            SecurityValidator::validate_redirect_hops(hop, MAX_REDIRECT_HOPS + 1)
                .map_err(|e| format!("{e}"))?;
            let (status, loc) = self.probe_hop(&current)?;
            match evaluate_redirect_hop(&current, status, &loc, allowed_hosts)? {
                None => return Ok(current),
                Some(next) => current = next,
            }
        }

        Err(format!("Too many HTTPS redirects resolving '{url}'"))
    }

    fn download(
        &self,
        url: &str,
        destination: &Path,
        allowed_hosts: &[String],
    ) -> Result<u64, String> {
        let effective_url = self.resolve_redirect(url, allowed_hosts)?;

        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                format!(
                    "Failed to create download directory '{}': {e}",
                    parent.display()
                )
            })?;
        }

        let file_name = destination
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("download.bin");
        let part_path = destination.with_file_name(format!(".{file_name}.part"));
        if part_path.exists() {
            let _ = std::fs::remove_file(&part_path);
        }

        let part_str = part_path.to_str().ok_or_else(|| {
            format!(
                "Download temporary path '{}' contains invalid UTF-8",
                part_path.display()
            )
        })?;

        let output = Command::new("curl")
            .arg("-f")
            .arg("-sS")
            .arg("--proto")
            .arg("=https")
            .arg("--connect-timeout")
            .arg("20")
            .arg("--max-time")
            .arg("600")
            .arg("-o")
            .arg(part_str)
            .arg(&effective_url)
            .output()
            .map_err(|e| {
                let _ = std::fs::remove_file(&part_path);
                format!("Failed to execute curl for download: {e}")
            })?;

        if !output.status.success() {
            let _ = std::fs::remove_file(&part_path);
            let err = String::from_utf8_lossy(&output.stderr);
            return Err(format!(
                "Download failed from '{effective_url}': {}",
                err.trim()
            ));
        }

        let meta = std::fs::metadata(&part_path).map_err(|e| {
            let _ = std::fs::remove_file(&part_path);
            format!("Cannot inspect downloaded file: {e}")
        })?;
        let bytes = meta.len();

        std::fs::rename(&part_path, destination).map_err(|e| {
            let _ = std::fs::remove_file(&part_path);
            format!(
                "Failed to move verified download to '{}': {e}",
                destination.display()
            )
        })?;

        Ok(bytes)
    }
}

/// Writes small HTTPS-downloaded text payload cleanly via LinuxDownloader to destination.
pub fn write_bytes_atomically(dest: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create directory '{}': {e}", parent.display()))?;
    }
    let tmp = dest.with_extension("tmp");
    {
        let mut f = File::create(&tmp)
            .map_err(|e| format!("Failed to create temporary file '{}': {e}", tmp.display()))?;
        f.write_all(bytes)
            .map_err(|e| format!("Failed to write temporary file '{}': {e}", tmp.display()))?;
    }
    std::fs::rename(&tmp, dest).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("Failed to finalize '{}': {e}", dest.display())
    })
}

/// Validates minimum size, rejects HTML/XML/JSON error responses, checks 64-bit ELF architecture,
/// and verifies Type-2 AppImage magic bytes (`AI\x02` at offset 8).
pub fn validate_elf64_appimage(
    path: &Path,
    expected_arch: &str,
    min_bytes: u64,
) -> Result<u64, String> {
    let size =
        SecurityValidator::validate_downloaded_file(path, min_bytes).map_err(|e| format!("{e}"))?;

    let mut file =
        File::open(path).map_err(|e| format!("Cannot open AppImage '{}': {e}", path.display()))?;

    let mut hdr = [0u8; 64];
    file.read_exact(&mut hdr).map_err(|e| {
        format!(
            "Failed to read ELF/AppImage header from '{}': {e}",
            path.display()
        )
    })?;

    let lower = String::from_utf8_lossy(&hdr).to_lowercase();
    if lower.contains("<html")
        || lower.contains("<!doctype")
        || lower.contains("<?xml")
        || lower.contains("<error")
        || lower.contains("{\"error\"")
        || lower.contains("{\"message\"")
    {
        return Err(
            "Downloaded file appears to be an HTML/XML/JSON error page rather than an AppImage binary"
                .to_string(),
        );
    }

    if &hdr[0..4] != b"\x7fELF" {
        return Err(format!(
            "Invalid AppImage header: missing ELF magic bytes in '{}'",
            path.display()
        ));
    }

    if hdr[4] != 2 || hdr[5] != 1 {
        return Err(format!(
            "Unsupported ELF format in '{}': expected 64-bit little-endian ELF (got class={}, data={})",
            path.display(),
            hdr[4],
            hdr[5]
        ));
    }

    let e_machine = u16::from_le_bytes([hdr[18], hdr[19]]);
    let arch_matches = match expected_arch {
        "x86_64" | "amd64" => e_machine == 0x003E,
        "aarch64" | "arm64" => e_machine == 0x00B7,
        _ => false,
    };

    if !arch_matches {
        return Err(format!(
            "AppImage architecture mismatch in '{}': ELF e_machine=0x{e_machine:04x}, host expects '{expected_arch}'",
            path.display()
        ));
    }

    // Type-2 AppImage runtime puts ASCII 'AI' + version 0x02 at e_ident[8..11].
    if &hdr[8..11] != b"AI\x02" {
        return Err(format!(
            "Invalid AppImage signature in '{}': missing Type-2 AppImage magic bytes ('AI\\x02')",
            path.display()
        ));
    }

    Ok(size)
}
