use crate::domain::provider::ProviderId;
use crate::installer::platform::linux::desktop_entry::{
    default_search_paths, is_executable_file, parse_desktop_file, validate_gateway_desktop_entry,
    write_atomic_desktop_entry,
};
use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions};
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const INSTALLATION_STATE_SCHEMA_VERSION: u32 = 1;
pub const DEFAULT_MIN_GUI_BINARY_BYTES: u64 = 1_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum InstallationPhase {
    InProgress,
    Completed,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallationStateMetadata {
    pub schema_version: u32,
    pub status: InstallationPhase,
    pub app_version: String,
    pub arch: String,
    pub executable_path: String,
    pub executable_sha256: String,
    pub executable_size: u64,
    pub desktop_entry_path: String,
    pub installed_providers: Vec<String>,
    pub completed_at_epoch_secs: u64,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallationVerifyStatus {
    Valid(InstallationStateMetadata),
    NeedsInstall {
        reason: String,
        has_existing_valid_binary: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinuxAppImagePaths {
    pub state_dir: PathBuf,
    pub state_file: PathBuf,
    pub lock_file: PathBuf,
    pub bin_path: PathBuf,
    pub data_home: PathBuf,
    pub desktop_path: PathBuf,
    pub icon_path: PathBuf,
}

impl LinuxAppImagePaths {
    pub fn from_env() -> Result<Self, String> {
        let home = std::env::var("HOME")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && Path::new(s).is_absolute())
            .ok_or_else(|| {
                "HOME environment variable is missing or invalid; cannot resolve per-user AI-Hub directories"
                    .to_string()
            })?;
        let home_path = PathBuf::from(&home);

        let state_base = std::env::var("XDG_STATE_HOME")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && Path::new(s).is_absolute())
            .map(PathBuf::from)
            .unwrap_or_else(|| home_path.join(".local/state"));

        let data_home = std::env::var("XDG_DATA_HOME")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && Path::new(s).is_absolute())
            .map(PathBuf::from)
            .unwrap_or_else(|| home_path.join(".local/share"));

        let state_dir = state_base.join("ai-hub");
        let bin_path = home_path.join(".local/bin/ai-hub");
        let desktop_path = data_home.join("applications/ai-hub.desktop");
        let icon_path = data_home.join("icons/hicolor/128x128/apps/ai-hub.png");

        Ok(Self {
            state_file: state_dir.join("installation-state.json"),
            lock_file: state_dir.join("install.lock"),
            state_dir,
            bin_path,
            data_home,
            desktop_path,
            icon_path,
        })
    }

    pub fn from_root(root: &Path) -> Self {
        let state_dir = root.join(".local/state/ai-hub");
        let data_home = root.join(".local/share");
        Self {
            state_file: state_dir.join("installation-state.json"),
            lock_file: state_dir.join("install.lock"),
            state_dir,
            bin_path: root.join(".local/bin/ai-hub"),
            desktop_path: data_home.join("applications/ai-hub.desktop"),
            icon_path: data_home.join("icons/hicolor/128x128/apps/ai-hub.png"),
            data_home,
        }
    }
}

pub fn normalize_arch_token(arch: &str) -> &'static str {
    match arch.trim().to_lowercase().as_str() {
        "x86_64" | "amd64" => "x86_64",
        "aarch64" | "arm64" => "aarch64",
        _ => "unsupported",
    }
}

/// Pure-Rust FIPS 180-4 SHA-256 implementation (no external crate required).
pub fn sha256_bytes(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hasher.finalize_hex()
}

pub fn sha256_file(path: &Path) -> Result<(u64, String), String> {
    let file = File::open(path)
        .map_err(|e| format!("Failed to open '{}' for SHA-256: {e}", path.display()))?;
    let mut reader = BufReader::new(file);
    let mut hasher = Sha256::new();
    let mut total: u64 = 0;
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|e| format!("Failed reading '{}' for SHA-256: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        total += n as u64;
        hasher.update(&buf[..n]);
    }
    Ok((total, hasher.finalize_hex()))
}

struct Sha256 {
    state: [u32; 8],
    bit_len: u64,
    buffer: [u8; 64],
    buffer_len: usize,
}

impl Sha256 {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
                0x5be0cd19,
            ],
            bit_len: 0,
            buffer: [0u8; 64],
            buffer_len: 0,
        }
    }

    fn update(&mut self, mut data: &[u8]) {
        self.bit_len = self.bit_len.wrapping_add((data.len() as u64) * 8);
        if self.buffer_len > 0 {
            let take = (64 - self.buffer_len).min(data.len());
            self.buffer[self.buffer_len..self.buffer_len + take].copy_from_slice(&data[..take]);
            self.buffer_len += take;
            data = &data[take..];
            if self.buffer_len == 64 {
                let block = self.buffer;
                self.compress(&block);
                self.buffer_len = 0;
            }
        }
        while data.len() >= 64 {
            let mut block = [0u8; 64];
            block.copy_from_slice(&data[..64]);
            self.compress(&block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buffer[..data.len()].copy_from_slice(data);
            self.buffer_len = data.len();
        }
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
        for (i, &w_i) in w.iter().enumerate() {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(Self::K[i])
                .wrapping_add(w_i);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        self.state[0] = self.state[0].wrapping_add(a);
        self.state[1] = self.state[1].wrapping_add(b);
        self.state[2] = self.state[2].wrapping_add(c);
        self.state[3] = self.state[3].wrapping_add(d);
        self.state[4] = self.state[4].wrapping_add(e);
        self.state[5] = self.state[5].wrapping_add(f);
        self.state[6] = self.state[6].wrapping_add(g);
        self.state[7] = self.state[7].wrapping_add(h);
    }

    fn finalize_hex(mut self) -> String {
        self.buffer[self.buffer_len] = 0x80;
        self.buffer_len += 1;
        if self.buffer_len > 56 {
            for b in &mut self.buffer[self.buffer_len..64] {
                *b = 0;
            }
            let block = self.buffer;
            self.compress(&block);
            self.buffer_len = 0;
        }
        for b in &mut self.buffer[self.buffer_len..56] {
            *b = 0;
        }
        self.buffer[56..64].copy_from_slice(&self.bit_len.to_be_bytes());
        let block = self.buffer;
        self.compress(&block);

        let mut out = String::with_capacity(64);
        for word in self.state {
            out.push_str(&format!("{word:08x}"));
        }
        out
    }
}

/// Validates that `path` is an executable 64-bit little-endian ELF binary matching `expected_arch`.
pub fn validate_native_elf64_executable(
    path: &Path,
    expected_arch: &str,
    min_bytes: u64,
) -> Result<u64, String> {
    let meta = std::fs::metadata(path)
        .map_err(|e| format!("Installed executable '{}' not found: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!(
            "Installed executable '{}' is not a regular file",
            path.display()
        ));
    }
    let len = meta.len();
    if len < min_bytes.max(64) {
        return Err(format!(
            "Installed executable '{}' is truncated ({len} bytes < minimum {} bytes)",
            path.display(),
            min_bytes.max(64)
        ));
    }
    if !is_executable_file(path) {
        return Err(format!(
            "Installed executable '{}' lacks executable permissions",
            path.display()
        ));
    }

    let mut file = File::open(path)
        .map_err(|e| format!("Cannot open executable '{}': {e}", path.display()))?;
    let mut hdr = [0u8; 64];
    file.read_exact(&mut hdr)
        .map_err(|e| format!("Cannot read ELF header of '{}': {e}", path.display()))?;

    if &hdr[0..4] != b"\x7fELF" {
        return Err(format!(
            "Invalid executable '{}': missing ELF magic bytes",
            path.display()
        ));
    }
    if hdr[4] != 2 || hdr[5] != 1 {
        return Err(format!(
            "Unsupported ELF format in '{}' (class={}, data={})",
            path.display(),
            hdr[4],
            hdr[5]
        ));
    }
    let e_type = u16::from_le_bytes([hdr[16], hdr[17]]);
    if e_type != 2 && e_type != 3 {
        return Err(format!(
            "ELF '{}' is not an executable/PIE binary (e_type=0x{e_type:04x})",
            path.display()
        ));
    }

    let e_machine = u16::from_le_bytes([hdr[18], hdr[19]]);
    let norm_arch = normalize_arch_token(expected_arch);
    let arch_ok = match norm_arch {
        "x86_64" => e_machine == 0x003E,
        "aarch64" => e_machine == 0x00B7,
        _ => false,
    };
    if !arch_ok {
        return Err(format!(
            "ELF architecture mismatch in '{}': e_machine=0x{e_machine:04x}, expected '{expected_arch}'",
            path.display()
        ));
    }

    Ok(len)
}

fn paths_match(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
}

/// Verifies complete installation integrity (not merely marker file presence):
/// 1. State metadata exists, parses cleanly, schema_version == 1, status == Completed, arch matches
/// 2. At least one valid provider recorded (all entries valid `ProviderId`s)
/// 3. Expected AI-Hub binary exists, is executable ELF64 for host arch, matches recorded size & SHA-256
/// 4. Expected `.desktop` entry exists, parses cleanly, and resolves to the installed AI-Hub binary
pub fn verify_installation(
    paths: &LinuxAppImagePaths,
    expected_arch: &str,
    min_binary_bytes: u64,
) -> InstallationVerifyStatus {
    let has_existing_valid_binary =
        validate_native_elf64_executable(&paths.bin_path, expected_arch, min_binary_bytes).is_ok();

    if !paths.state_file.is_file() {
        return InstallationVerifyStatus::NeedsInstall {
            reason: format!(
                "Installation state file '{}' does not exist",
                paths.state_file.display()
            ),
            has_existing_valid_binary,
        };
    }

    let raw = match std::fs::read_to_string(&paths.state_file) {
        Ok(s) => s,
        Err(e) => {
            return InstallationVerifyStatus::NeedsInstall {
                reason: format!(
                    "Failed to read installation state '{}': {e}",
                    paths.state_file.display()
                ),
                has_existing_valid_binary,
            };
        }
    };

    let meta: InstallationStateMetadata = match serde_json::from_str(&raw) {
        Ok(m) => m,
        Err(e) => {
            return InstallationVerifyStatus::NeedsInstall {
                reason: format!(
                    "Installation state metadata '{}' is corrupted or invalid JSON: {e}",
                    paths.state_file.display()
                ),
                has_existing_valid_binary,
            };
        }
    };

    if meta.schema_version != INSTALLATION_STATE_SCHEMA_VERSION {
        return InstallationVerifyStatus::NeedsInstall {
            reason: format!(
                "Unsupported installation state schema_version {} (expected {})",
                meta.schema_version, INSTALLATION_STATE_SCHEMA_VERSION
            ),
            has_existing_valid_binary,
        };
    }

    if meta.status != InstallationPhase::Completed {
        let err_detail = meta
            .last_error
            .as_deref()
            .map(|e| format!(": {e}"))
            .unwrap_or_default();
        return InstallationVerifyStatus::NeedsInstall {
            reason: format!(
                "Previous installation did not complete successfully (status={:?}{err_detail})",
                meta.status
            ),
            has_existing_valid_binary,
        };
    }

    if normalize_arch_token(&meta.arch) != normalize_arch_token(expected_arch) {
        return InstallationVerifyStatus::NeedsInstall {
            reason: format!(
                "Installation state architecture '{}' does not match host '{expected_arch}'",
                meta.arch
            ),
            has_existing_valid_binary,
        };
    }

    if meta.app_version.trim().is_empty() || meta.completed_at_epoch_secs == 0 {
        return InstallationVerifyStatus::NeedsInstall {
            reason: "Installation state metadata is missing version or completion timestamp"
                .to_string(),
            has_existing_valid_binary,
        };
    }

    if meta.installed_providers.is_empty()
        || meta
            .installed_providers
            .iter()
            .any(|p| p.parse::<ProviderId>().is_err())
    {
        return InstallationVerifyStatus::NeedsInstall {
            reason: "Installation state metadata contains missing or invalid provider entries"
                .to_string(),
            has_existing_valid_binary,
        };
    }

    if !paths_match(Path::new(&meta.executable_path), &paths.bin_path) {
        return InstallationVerifyStatus::NeedsInstall {
            reason: format!(
                "Installation state executable_path '{}' does not match expected '{}'",
                meta.executable_path,
                paths.bin_path.display()
            ),
            has_existing_valid_binary,
        };
    }

    if let Err(e) =
        validate_native_elf64_executable(&paths.bin_path, expected_arch, min_binary_bytes)
    {
        return InstallationVerifyStatus::NeedsInstall {
            reason: e,
            has_existing_valid_binary,
        };
    }

    let (actual_size, actual_sha256) = match sha256_file(&paths.bin_path) {
        Ok(res) => res,
        Err(e) => {
            return InstallationVerifyStatus::NeedsInstall {
                reason: e,
                has_existing_valid_binary,
            };
        }
    };

    if actual_size != meta.executable_size {
        return InstallationVerifyStatus::NeedsInstall {
            reason: format!(
                "Installed AI-Hub binary size ({actual_size} bytes) does not match recorded size ({} bytes)",
                meta.executable_size
            ),
            has_existing_valid_binary,
        };
    }

    if !actual_sha256.eq_ignore_ascii_case(&meta.executable_sha256) {
        return InstallationVerifyStatus::NeedsInstall {
            reason: "Installed AI-Hub binary SHA-256 digest mismatch".to_string(),
            has_existing_valid_binary,
        };
    }

    if !paths_match(Path::new(&meta.desktop_entry_path), &paths.desktop_path) {
        return InstallationVerifyStatus::NeedsInstall {
            reason: format!(
                "Installation state desktop_entry_path '{}' does not match expected '{}'",
                meta.desktop_entry_path,
                paths.desktop_path.display()
            ),
            has_existing_valid_binary,
        };
    }

    if !paths.desktop_path.is_file() {
        return InstallationVerifyStatus::NeedsInstall {
            reason: format!(
                "AI-Hub desktop entry '{}' is missing",
                paths.desktop_path.display()
            ),
            has_existing_valid_binary,
        };
    }

    let mut search_paths = default_search_paths();
    if let Some(bin_dir) = paths.bin_path.parent() {
        search_paths.insert(0, bin_dir.to_path_buf());
    }
    match parse_desktop_file(&paths.desktop_path)
        .and_then(|info| validate_gateway_desktop_entry(&info, &search_paths))
    {
        Ok(resolved_exec) => {
            if !paths_match(&resolved_exec, &paths.bin_path) {
                return InstallationVerifyStatus::NeedsInstall {
                    reason: format!(
                        "AI-Hub desktop entry '{}' points to '{}' instead of '{}'",
                        paths.desktop_path.display(),
                        resolved_exec.display(),
                        paths.bin_path.display()
                    ),
                    has_existing_valid_binary,
                };
            }
        }
        Err(e) => {
            return InstallationVerifyStatus::NeedsInstall {
                reason: format!("AI-Hub desktop entry validation failed: {e}"),
                has_existing_valid_binary,
            };
        }
    }

    InstallationVerifyStatus::Valid(meta)
}

pub fn write_state_atomically(
    state_file: &Path,
    metadata: &InstallationStateMetadata,
) -> Result<(), String> {
    if let Some(parent) = state_file.parent() {
        std::fs::create_dir_all(parent).map_err(|e| {
            format!(
                "Failed to create state directory '{}': {e}",
                parent.display()
            )
        })?;
    }

    let json = serde_json::to_string_pretty(metadata)
        .map_err(|e| format!("Failed to serialize installation state metadata: {e}"))?;

    let file_name = state_file
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("installation-state.json");
    let tmp_path = state_file.with_file_name(format!(".{file_name}.tmp.{}", std::process::id()));

    {
        let mut f = OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .open(&tmp_path)
            .map_err(|e| {
                format!(
                    "Failed to create staging state file '{}': {e}",
                    tmp_path.display()
                )
            })?;
        f.write_all(json.as_bytes()).map_err(|e| {
            format!(
                "Failed to write staging state file '{}': {e}",
                tmp_path.display()
            )
        })?;
        f.write_all(b"\n").map_err(|e| {
            format!(
                "Failed to write newline to staging state file '{}': {e}",
                tmp_path.display()
            )
        })?;
        f.sync_all().map_err(|e| {
            format!(
                "Failed to fsync staging state file '{}': {e}",
                tmp_path.display()
            )
        })?;
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp_path, std::fs::Permissions::from_mode(0o644)).map_err(
            |e| {
                let _ = std::fs::remove_file(&tmp_path);
                format!("Failed to set permissions on '{}': {e}", tmp_path.display())
            },
        )?;
    }

    std::fs::rename(&tmp_path, state_file).map_err(|e| {
        let _ = std::fs::remove_file(&tmp_path);
        format!(
            "Failed to atomically commit state file '{}': {e}",
            state_file.display()
        )
    })?;

    Ok(())
}

/// Copies and verifies the bundled AI-Hub GUI binary atomically into `dest_bin`.
/// Never truncates or overwrites an existing installation until staging & ELF64 validation succeed.
pub fn install_gui_binary_atomically(
    source_bin: &Path,
    dest_bin: &Path,
    expected_arch: &str,
    min_bytes: u64,
) -> Result<(u64, String), String> {
    validate_native_elf64_executable(source_bin, expected_arch, min_bytes)?;

    if let Some(parent) = dest_bin.parent() {
        std::fs::create_dir_all(parent).map_err(|e| {
            format!(
                "Failed to create installation bin directory '{}': {e}",
                parent.display()
            )
        })?;
    }

    let file_name = dest_bin
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("ai-hub");
    let staging = dest_bin.with_file_name(format!(".{file_name}.staging.{}", std::process::id()));

    {
        let mut src_f = File::open(source_bin).map_err(|e| {
            format!(
                "Failed to open source AI-Hub binary '{}': {e}",
                source_bin.display()
            )
        })?;
        let mut dst_f = OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .open(&staging)
            .map_err(|e| {
                format!(
                    "Failed to create staging binary '{}': {e}",
                    staging.display()
                )
            })?;

        if let Err(e) = std::io::copy(&mut src_f, &mut dst_f) {
            let _ = std::fs::remove_file(&staging);
            return Err(format!(
                "Failed copying AI-Hub binary to '{}': {e}",
                staging.display()
            ));
        }

        if let Err(e) = dst_f.sync_all() {
            let _ = std::fs::remove_file(&staging);
            return Err(format!(
                "Failed syncing staging binary '{}': {e}",
                staging.display()
            ));
        }
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(e) = std::fs::set_permissions(&staging, std::fs::Permissions::from_mode(0o755)) {
            let _ = std::fs::remove_file(&staging);
            return Err(format!(
                "Failed setting executable permissions on '{}': {e}",
                staging.display()
            ));
        }
    }

    if let Err(e) = validate_native_elf64_executable(&staging, expected_arch, min_bytes) {
        let _ = std::fs::remove_file(&staging);
        return Err(format!("Staged AI-Hub binary failed validation: {e}"));
    }

    let (size, sha256) = match sha256_file(&staging) {
        Ok(res) => res,
        Err(e) => {
            let _ = std::fs::remove_file(&staging);
            return Err(e);
        }
    };

    if let Err(e) = std::fs::rename(&staging, dest_bin) {
        let _ = std::fs::remove_file(&staging);
        return Err(format!(
            "Failed to atomically install AI-Hub binary to '{}': {e}",
            dest_bin.display()
        ));
    }

    Ok((size, sha256))
}

pub fn build_ai_hub_desktop_entry(bin_path: &Path, icon_value: &str, version: &str) -> String {
    let raw_bin = bin_path.to_string_lossy();
    let exec_val = if raw_bin.chars().any(char::is_whitespace) {
        format!("\"{}\"", raw_bin.replace('"', "\\\""))
    } else {
        raw_bin.to_string()
    };
    let try_exec_val = raw_bin.replace(' ', "\\ ");
    format!(
        "[Desktop Entry]\n\
Type=Application\n\
Version=1.0\n\
Name=AI-Hub\n\
GenericName=AI Desktop Gateway\n\
Comment=Unified AI Desktop Gateway & Process Lifecycle Manager\n\
Exec={exec_val}\n\
TryExec={try_exec_val}\n\
Icon={icon_value}\n\
Terminal=false\n\
Categories=Utility;\n\
StartupNotify=true\n\
StartupWMClass=ai-hub\n\
X-AI-Hub-Version={version}\n"
    )
}

pub fn install_desktop_integration(
    paths: &LinuxAppImagePaths,
    source_icon: Option<&Path>,
    version: &str,
) -> Result<(), String> {
    let icon_value = if let Some(src) = source_icon.filter(|p| p.is_file()) {
        if let Some(icon_parent) = paths.icon_path.parent() {
            std::fs::create_dir_all(icon_parent).map_err(|e| {
                format!(
                    "Failed to create icon directory '{}': {e}",
                    icon_parent.display()
                )
            })?;
        }
        let tmp_icon = paths
            .icon_path
            .with_file_name(format!(".ai-hub.png.tmp.{}", std::process::id()));
        std::fs::copy(src, &tmp_icon).map_err(|e| {
            let _ = std::fs::remove_file(&tmp_icon);
            format!(
                "Failed to copy AI-Hub icon to '{}': {e}",
                tmp_icon.display()
            )
        })?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&tmp_icon, std::fs::Permissions::from_mode(0o644));
        }
        std::fs::rename(&tmp_icon, &paths.icon_path).map_err(|e| {
            let _ = std::fs::remove_file(&tmp_icon);
            format!(
                "Failed to finalize AI-Hub icon '{}': {e}",
                paths.icon_path.display()
            )
        })?;
        paths.icon_path.to_string_lossy().to_string()
    } else {
        "ai-hub".to_string()
    };

    let content = build_ai_hub_desktop_entry(&paths.bin_path, &icon_value, version);
    write_atomic_desktop_entry(&paths.desktop_path, &content)?;

    let mut search_paths = default_search_paths();
    if let Some(bin_dir) = paths.bin_path.parent() {
        search_paths.insert(0, bin_dir.to_path_buf());
    }
    let parsed = parse_desktop_file(&paths.desktop_path)?;
    validate_gateway_desktop_entry(&parsed, &search_paths)?;

    Ok(())
}

pub fn current_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallLockError {
    AlreadyLocked(PathBuf),
    Io(String),
}

impl std::fmt::Display for InstallLockError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AlreadyLocked(p) => write!(
                f,
                "Another AI-Hub installation is already in progress (lock held at '{}')",
                p.display()
            ),
            Self::Io(msg) => write!(f, "{msg}"),
        }
    }
}

/// Exclusive non-blocking advisory lock (`flock(LOCK_EX | LOCK_NB)`) to prevent concurrent
/// first-run installation attempts while auto-releasing on crash or termination.
pub struct InstallLockGuard {
    file: File,
    lock_path: PathBuf,
    token: Option<String>,
}

impl InstallLockGuard {
    pub fn try_acquire(lock_path: &Path) -> Result<Self, InstallLockError> {
        Self::try_acquire_with_token(lock_path, None)
    }

    pub fn try_acquire_with_token(
        lock_path: &Path,
        token: Option<&str>,
    ) -> Result<Self, InstallLockError> {
        if let Some(parent) = lock_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                InstallLockError::Io(format!(
                    "Failed to create lock directory '{}': {e}",
                    parent.display()
                ))
            })?;
        }

        let mut file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(lock_path)
            .map_err(|e| {
                InstallLockError::Io(format!(
                    "Failed to open installation lock file '{}': {e}",
                    lock_path.display()
                ))
            })?;

        #[cfg(unix)]
        {
            use std::os::unix::io::AsRawFd;
            let fd = file.as_raw_fd();
            let rc = unsafe { libc::flock(fd, libc::LOCK_EX | libc::LOCK_NB) };
            if rc != 0 {
                let err = std::io::Error::last_os_error();
                if err.raw_os_error() == Some(libc::EWOULDBLOCK)
                    || err.raw_os_error() == Some(libc::EAGAIN)
                {
                    return Err(InstallLockError::AlreadyLocked(lock_path.to_path_buf()));
                }
                return Err(InstallLockError::Io(format!(
                    "Failed to acquire flock on '{}': {err}",
                    lock_path.display()
                )));
            }
        }

        let clean_token = token
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty());

        let _ = file.set_len(0);
        let _ = writeln!(file, "PID={}", std::process::id());
        if let Some(ref tok) = clean_token {
            let _ = writeln!(file, "TOKEN={tok}");
        }
        let _ = file.flush();

        Ok(Self {
            file,
            lock_path: lock_path.to_path_buf(),
            token: clean_token,
        })
    }

    pub fn lock_path(&self) -> &Path {
        &self.lock_path
    }

    pub fn token(&self) -> Option<&str> {
        self.token.as_deref()
    }
}

pub fn lock_file_matches(
    lock_path: &Path,
    expected_pid: u32,
    expected_token: Option<&str>,
) -> bool {
    let Ok(raw) = std::fs::read_to_string(lock_path) else {
        return false;
    };
    let mut pid_ok = false;
    let mut file_token: Option<&str> = None;
    for line in raw.lines() {
        if let Some(pid_val) = line.strip_prefix("PID=") {
            if pid_val.trim().parse::<u32>().ok() == Some(expected_pid) {
                pid_ok = true;
            }
        } else if let Some(tok_val) = line.strip_prefix("TOKEN=") {
            file_token = Some(tok_val.trim());
        }
    }
    if !pid_ok {
        return false;
    }
    match (expected_token, file_token) {
        (Some(exp), Some(actual)) => !exp.is_empty() && exp == actual,
        (Some(_), None) => false,
        (None, _) => true,
    }
}

impl Drop for InstallLockGuard {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            use std::os::unix::io::AsRawFd;
            let _ = unsafe { libc::flock(self.file.as_raw_fd(), libc::LOCK_UN) };
        }
    }
}
