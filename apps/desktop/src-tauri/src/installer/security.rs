use crate::domain::provider::ProviderId;
use std::{
    collections::HashSet,
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};
use url::Url;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignatureVerificationResult {
    Valid {
        publisher: String,
        details: String,
    },
    UntrustedOrSelfSigned {
        publisher: Option<String>,
        reason: String,
    },
    NotSigned,
    Unavailable(String),
}

impl SignatureVerificationResult {
    pub fn is_trusted(&self) -> bool {
        matches!(self, Self::Valid { .. })
    }

    pub fn publisher(&self) -> Option<&str> {
        match self {
            Self::Valid { publisher, .. } => Some(publisher.as_str()),
            Self::UntrustedOrSelfSigned { publisher, .. } => publisher.as_deref(),
            _ => None,
        }
    }
}

pub trait SignatureVerifier: Send + Sync {
    fn verify(&self, path: &Path) -> SignatureVerificationResult;
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProviderConsent {
    approved: HashSet<ProviderId>,
}

impl ProviderConsent {
    pub fn new() -> Self {
        Self {
            approved: HashSet::new(),
        }
    }

    pub fn from_providers(ids: impl IntoIterator<Item = ProviderId>) -> Self {
        Self {
            approved: ids.into_iter().collect(),
        }
    }

    pub fn grant(&mut self, provider_id: ProviderId) {
        self.approved.insert(provider_id);
    }

    pub fn has_consent(&self, provider_id: ProviderId) -> bool {
        self.approved.contains(&provider_id)
    }

    pub fn is_empty(&self) -> bool {
        self.approved.is_empty()
    }

    pub fn len(&self) -> usize {
        self.approved.len()
    }

    pub fn approved_list(&self) -> Vec<ProviderId> {
        self.approved.iter().copied().collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecurityValidationError {
    InsecureProtocol(String),
    UnexpectedHost {
        actual_host: String,
        expected: String,
    },
    InvalidUrl(String),
    FileTooSmall {
        bytes: u64,
        minimum_required: u64,
    },
    InvalidExecutableHeader(String),
    TooManyRedirects(usize),
    HttpDowngrade(String),
    HttpStatusError(u16),
    UnverifiedPublisherRequiringConsent {
        details: String,
    },
}

impl std::fmt::Display for SecurityValidationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InsecureProtocol(url) => {
                write!(
                    f,
                    "Security violation: Insecure non-HTTPS URL rejected: '{url}'"
                )
            }
            Self::UnexpectedHost {
                actual_host,
                expected,
            } => {
                write!(
                    f,
                    "Security violation: Source host '{actual_host}' does not match expected host policy '{expected}'"
                )
            }
            Self::InvalidUrl(url) => write!(f, "Invalid URL format: '{url}'"),
            Self::FileTooSmall {
                bytes,
                minimum_required,
            } => {
                write!(
                    f,
                    "Download verification failed: file size ({bytes} bytes) is below minimum threshold ({minimum_required} bytes)"
                )
            }
            Self::InvalidExecutableHeader(msg) => {
                write!(
                    f,
                    "Executable verification failed: invalid Windows PE header ({msg})"
                )
            }
            Self::TooManyRedirects(count) => {
                write!(
                    f,
                    "Download aborted: redirect limit exceeded ({count} redirects)"
                )
            }
            Self::HttpDowngrade(url) => {
                write!(
                    f,
                    "Security violation: HTTPS to HTTP downgrade detected and blocked: '{url}'"
                )
            }
            Self::HttpStatusError(code) => {
                write!(f, "Download failed: HTTP status code {code}")
            }
            Self::UnverifiedPublisherRequiringConsent { details } => {
                write!(
                    f,
                    "Untrusted publisher warning: Executable digital signature cannot be verified. Explicit user consent is mandatory. ({details})"
                )
            }
        }
    }
}

impl std::error::Error for SecurityValidationError {}

/// Helper to strictly match hostnames against approved patterns
pub fn host_matches_pattern(actual_host: &str, pattern: &str) -> bool {
    let host_lower = actual_host.to_lowercase();
    let host_clean = host_lower.trim_end_matches('.');
    let pattern_lower = pattern.to_lowercase();
    let pattern_clean = pattern_lower.trim_end_matches('.');

    let root = if let Some(stripped) = pattern_clean.strip_prefix("*.") {
        stripped
    } else {
        pattern_clean
    };

    if root.is_empty() {
        return false;
    }

    // Exact match or legitimate subdomain of root (e.g. dl.google.com matches google.com)
    // Strictly prevents lookalike domains like evilgoogle.com or gemini.google.attacker.com
    host_clean == root || host_clean.ends_with(&format!(".{root}"))
}

/// Helper to verify if a host is an explicitly approved GitHub release asset host
pub fn is_approved_github_release_host(host: &str) -> bool {
    const APPROVED_GITHUB_HOSTS: &[&str] = &[
        "github.com",
        "objects.githubusercontent.com",
        "github-releases.githubusercontent.com",
        "release-assets.githubusercontent.com",
    ];
    let host_lower = host.to_lowercase();
    APPROVED_GITHUB_HOSTS
        .iter()
        .any(|&approved| host_lower == approved)
}

pub struct SecurityValidator;

impl SecurityValidator {
    /// Standards-compliant URL and host validation against a list of approved host patterns
    pub fn validate_url_against_hosts(
        url_str: &str,
        allowed_hosts: &[impl AsRef<str>],
    ) -> Result<Url, SecurityValidationError> {
        let parsed = Url::parse(url_str).map_err(|e| {
            SecurityValidationError::InvalidUrl(format!("Failed to parse URL '{url_str}': {e}"))
        })?;

        // Strictly enforce HTTPS
        if parsed.scheme() != "https" {
            return Err(SecurityValidationError::InsecureProtocol(
                url_str.to_string(),
            ));
        }

        // Strictly reject URL userinfo (e.g. https://user:pass@domain.com, https://:@host, or https://evil@gemini.google)
        let authority_part = url_str.split(&['?', '#'][..]).next().unwrap_or(url_str);
        if !parsed.username().is_empty()
            || parsed.password().is_some()
            || parsed.authority().contains('@')
            || authority_part.contains('@')
        {
            return Err(SecurityValidationError::InvalidUrl(
                "Security violation: URL userinfo (username/password) is forbidden in download sources"
                    .to_string(),
            ));
        }

        // Strictly enforce default HTTPS port (443); reject non-standard ports (e.g. :8443, :4433)
        if let Some(port) = parsed.port() {
            if port != 443 {
                return Err(SecurityValidationError::InvalidUrl(format!(
                    "Security violation: Non-standard HTTPS port '{port}' rejected; only default port (443) is allowed"
                )));
            }
        }

        // Strictly reject loopback, private, and link-local destinations (SSRF protection)
        if let Some(host_parsed) = parsed.host() {
            match host_parsed {
                url::Host::Domain(d) => {
                    let d_lower = d.to_lowercase();
                    if d_lower == "localhost" || d_lower.ends_with(".localhost") {
                        return Err(SecurityValidationError::InvalidUrl(
                            "Security violation: Localhost destinations are strictly prohibited"
                                .to_string(),
                        ));
                    }
                }
                url::Host::Ipv4(ip) => {
                    let octets = ip.octets();
                    let is_cgnat = octets[0] == 100 && (octets[1] & 0xC0) == 64;
                    let is_doc = (octets[0] == 192 && octets[1] == 0 && octets[2] == 2)
                        || (octets[0] == 198 && octets[1] == 51 && octets[2] == 100)
                        || (octets[0] == 203 && octets[1] == 0 && octets[2] == 113);
                    let is_multicast = ip.is_multicast();
                    let is_reserved = octets[0] >= 240;
                    if ip.is_loopback()
                        || ip.is_private()
                        || ip.is_link_local()
                        || ip.is_unspecified()
                        || ip.is_broadcast()
                        || is_cgnat
                        || is_doc
                        || is_multicast
                        || is_reserved
                    {
                        return Err(SecurityValidationError::InvalidUrl(format!(
                            "Security violation: Private or loopback IP destination '{ip}' is strictly prohibited"
                        )));
                    }
                }
                url::Host::Ipv6(ip) => {
                    let segments = ip.segments();
                    // Check IPv4-mapped IPv6 (::ffff:x.x.x.x)
                    if segments[0] == 0
                        && segments[1] == 0
                        && segments[2] == 0
                        && segments[3] == 0
                        && segments[4] == 0
                        && segments[5] == 0xffff
                    {
                        let v4 = std::net::Ipv4Addr::new(
                            (segments[6] >> 8) as u8,
                            (segments[6] & 0xff) as u8,
                            (segments[7] >> 8) as u8,
                            (segments[7] & 0xff) as u8,
                        );
                        let octets = v4.octets();
                        let is_cgnat = octets[0] == 100 && (octets[1] & 0xC0) == 64;
                        let is_doc = (octets[0] == 192 && octets[1] == 0 && octets[2] == 2)
                            || (octets[0] == 198 && octets[1] == 51 && octets[2] == 100)
                            || (octets[0] == 203 && octets[1] == 0 && octets[2] == 113);
                        let is_multicast = v4.is_multicast();
                        let is_reserved = octets[0] >= 240;
                        if v4.is_loopback()
                            || v4.is_private()
                            || v4.is_link_local()
                            || v4.is_unspecified()
                            || v4.is_broadcast()
                            || is_cgnat
                            || is_doc
                            || is_multicast
                            || is_reserved
                        {
                            return Err(SecurityValidationError::InvalidUrl(format!(
                                "Security violation: IPv4-mapped private or loopback destination '{ip}' is strictly prohibited"
                            )));
                        }
                    }

                    let is_unique_local = (segments[0] & 0xfe00) == 0xfc00;
                    let is_link_local = (segments[0] & 0xffc0) == 0xfe80;
                    let is_multicast = ip.is_multicast();
                    let is_doc = segments[0] == 0x2001 && segments[1] == 0x0db8;
                    if ip.is_loopback()
                        || ip.is_unspecified()
                        || is_unique_local
                        || is_link_local
                        || is_multicast
                        || is_doc
                    {
                        return Err(SecurityValidationError::InvalidUrl(format!(
                            "Security violation: Private or loopback IPv6 destination '{ip}' is strictly prohibited"
                        )));
                    }
                }
            }
        }

        let host = parsed.host_str().ok_or_else(|| {
            SecurityValidationError::InvalidUrl(format!("URL '{url_str}' is missing host"))
        })?;

        let matches = allowed_hosts
            .iter()
            .any(|pattern| host_matches_pattern(host, pattern.as_ref()));

        if !matches {
            let expected_list = allowed_hosts
                .iter()
                .map(|h| h.as_ref().to_string())
                .collect::<Vec<_>>()
                .join(", ");
            return Err(SecurityValidationError::UnexpectedHost {
                actual_host: host.to_string(),
                expected: expected_list,
            });
        }

        Ok(parsed)
    }

    /// Enforces redirect bounds and rejects redirect chains exceeding the maximum allowed hops
    pub fn validate_redirect_hops(
        hop_count: usize,
        max_allowed: usize,
    ) -> Result<(), SecurityValidationError> {
        if hop_count >= max_allowed {
            Err(SecurityValidationError::TooManyRedirects(hop_count))
        } else {
            Ok(())
        }
    }

    /// Validates that a download source URL strictly uses HTTPS and originates from an allowed host pattern
    pub fn validate_download_source(
        url: &str,
        expected_host_pattern: &str,
    ) -> Result<(), SecurityValidationError> {
        Self::validate_url_against_hosts(url, &[expected_host_pattern]).map(|_| ())
    }

    /// Verifies that a downloaded file is non-empty and exceeds basic threshold size
    pub fn validate_downloaded_file(
        path: &Path,
        min_bytes: u64,
    ) -> Result<u64, SecurityValidationError> {
        let meta = std::fs::metadata(path).map_err(|e| {
            SecurityValidationError::InvalidUrl(format!("Cannot read downloaded file: {e}"))
        })?;

        let len = meta.len();
        if len < min_bytes {
            return Err(SecurityValidationError::FileTooSmall {
                bytes: len,
                minimum_required: min_bytes,
            });
        }

        Ok(len)
    }

    /// Validates that the downloaded file contains a genuine Windows PE header (MZ magic + PE signature)
    /// and rejects HTML error pages, truncated files, or non-executables.
    pub fn validate_pe_header(path: &Path) -> Result<(), SecurityValidationError> {
        let mut file = File::open(path).map_err(|e| {
            SecurityValidationError::InvalidExecutableHeader(format!(
                "Cannot open file for PE verification: {e}"
            ))
        })?;

        let file_len = file
            .metadata()
            .map_err(|e| {
                SecurityValidationError::InvalidExecutableHeader(format!(
                    "Cannot query file metadata: {e}"
                ))
            })?
            .len();

        // Minimum MS-DOS header size is 64 bytes
        if file_len < 64 {
            let mut prefix = vec![0u8; file_len as usize];
            if file.read_exact(&mut prefix).is_ok() {
                let header_str = String::from_utf8_lossy(&prefix).to_lowercase();
                if header_str.contains("<html")
                    || header_str.contains("<!doctype")
                    || header_str.contains("<?xml")
                    || header_str.contains("<error")
                    || header_str.contains("{\"error\"")
                    || header_str.contains("{\"message\"")
                {
                    return Err(SecurityValidationError::InvalidExecutableHeader(
                        "File appears to be an HTML error page rather than a Windows executable binary"
                            .to_string(),
                    ));
                }
            }
            return Err(SecurityValidationError::InvalidExecutableHeader(
                "File size is smaller than minimum 64-byte DOS header".to_string(),
            ));
        }

        let mut dos_header = [0u8; 64];
        file.read_exact(&mut dos_header).map_err(|e| {
            SecurityValidationError::InvalidExecutableHeader(format!(
                "Failed to read DOS header: {e}"
            ))
        })?;

        // 1. Verify DOS MZ signature
        if &dos_header[0..2] != b"MZ" {
            // Check if file starts with HTML/XML/plain text/JSON error
            let header_str = String::from_utf8_lossy(&dos_header[..64]).to_lowercase();
            if header_str.contains("<html")
                || header_str.contains("<!doctype")
                || header_str.contains("<?xml")
                || header_str.contains("<error")
                || header_str.contains("{\"error\"")
                || header_str.contains("{\"message\"")
            {
                return Err(SecurityValidationError::InvalidExecutableHeader(
                    "File appears to be an HTML error page rather than a Windows executable binary"
                        .to_string(),
                ));
            }
            return Err(SecurityValidationError::InvalidExecutableHeader(
                "Missing DOS MZ magic signature (0x4D, 0x5A)".to_string(),
            ));
        }

        // 2. Read e_lfanew at offset 0x3C (points to PE signature)
        let pe_offset = u32::from_le_bytes([
            dos_header[0x3C],
            dos_header[0x3D],
            dos_header[0x3E],
            dos_header[0x3F],
        ]) as usize;

        if pe_offset < 64
            || pe_offset
                .checked_add(6)
                .map_or(true, |end| end > file_len as usize)
        {
            return Err(SecurityValidationError::InvalidExecutableHeader(format!(
                "Invalid PE header offset: {pe_offset} (< 64 or exceeds file bounds {file_len} bytes)"
            )));
        }

        file.seek(SeekFrom::Start(pe_offset as u64)).map_err(|e| {
            SecurityValidationError::InvalidExecutableHeader(format!(
                "Failed to seek to PE header offset: {e}"
            ))
        })?;

        let mut pe_buf = [0u8; 6];
        file.read_exact(&mut pe_buf).map_err(|e| {
            SecurityValidationError::InvalidExecutableHeader(format!(
                "Failed to read PE signature: {e}"
            ))
        })?;

        // 3. Verify PE\0\0 signature
        if &pe_buf[0..4] != b"PE\0\0" {
            return Err(SecurityValidationError::InvalidExecutableHeader(format!(
                "Invalid PE signature bytes: {:?} (expected 'PE\\0\\0')",
                &pe_buf[0..4]
            )));
        }

        // 4. Verify machine type (AMD64 0x8664, i386 0x014c, ARM64 0xaa64)
        let machine = u16::from_le_bytes([pe_buf[4], pe_buf[5]]);
        const IMAGE_FILE_MACHINE_I386: u16 = 0x014c;
        const IMAGE_FILE_MACHINE_AMD64: u16 = 0x8664;
        const IMAGE_FILE_MACHINE_ARM64: u16 = 0xaa64;
        if machine != IMAGE_FILE_MACHINE_AMD64
            && machine != IMAGE_FILE_MACHINE_I386
            && machine != IMAGE_FILE_MACHINE_ARM64
        {
            return Err(SecurityValidationError::InvalidExecutableHeader(format!(
                "Unrecognized PE machine type: 0x{machine:04x}"
            )));
        }

        Ok(())
    }

    /// Verifies both threshold size and PE header validity for a downloaded Windows executable
    pub fn validate_downloaded_executable(
        path: &Path,
        min_bytes: u64,
    ) -> Result<u64, SecurityValidationError> {
        let len = Self::validate_downloaded_file(path, min_bytes)?;
        Self::validate_pe_header(path)?;
        Ok(len)
    }
}
