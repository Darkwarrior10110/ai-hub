use std::path::{Path, PathBuf};

/// Normalizes a Windows path string by trimming whitespace, normalizing slashes to backslashes,
/// stripping extended-length path prefixes (`\\?\` and `\\?\UNC\`), and converting to lowercase.
pub fn normalize_win_path_str(p: &str) -> String {
    let s = p.trim().replace('/', "\\");
    let without_prefix = if let Some(stripped) = s.strip_prefix("\\\\?\\UNC\\") {
        format!("\\\\{stripped}")
    } else if let Some(stripped) = s.strip_prefix("\\\\?\\") {
        stripped.to_string()
    } else {
        s
    };
    without_prefix.to_lowercase()
}

/// Compares two filesystem paths to determine if they refer to the exact same binary,
/// accounting for canonicalization, case-insensitivity on Windows, slash differences, relative paths, and `\\?\` prefixes.
pub fn paths_refer_to_same_binary(p1: &Path, p2: &Path) -> bool {
    let abs1 = if p1.is_relative() {
        std::env::current_dir()
            .map(|c| c.join(p1))
            .unwrap_or_else(|_| p1.to_path_buf())
    } else {
        p1.to_path_buf()
    };
    let abs2 = if p2.is_relative() {
        std::env::current_dir()
            .map(|c| c.join(p2))
            .unwrap_or_else(|_| p2.to_path_buf())
    } else {
        p2.to_path_buf()
    };

    if let (Ok(c1), Ok(c2)) = (abs1.canonicalize(), abs2.canonicalize()) {
        if normalize_win_path_str(&c1.to_string_lossy())
            == normalize_win_path_str(&c2.to_string_lossy())
        {
            return true;
        }
    }

    if let (Ok(c1), Ok(c2)) = (p1.canonicalize(), p2.canonicalize()) {
        if normalize_win_path_str(&c1.to_string_lossy())
            == normalize_win_path_str(&c2.to_string_lossy())
        {
            return true;
        }
    }

    normalize_win_path_str(&abs1.to_string_lossy())
        == normalize_win_path_str(&abs2.to_string_lossy())
        || normalize_win_path_str(&p1.to_string_lossy())
            == normalize_win_path_str(&p2.to_string_lossy())
}

pub trait WindowsProcessChecker: Send + Sync + std::fmt::Debug {
    fn is_ai_hub_running(&self, expected_path: Option<&Path>) -> bool;
    fn spawn_detached(&self, exe_path: &Path) -> Result<u32, String>;
}

#[derive(Debug, Default)]
pub struct NativeWindowsProcessChecker;

impl NativeWindowsProcessChecker {
    pub fn new() -> Self {
        Self
    }
}

impl WindowsProcessChecker for NativeWindowsProcessChecker {
    fn is_ai_hub_running(&self, expected_path: Option<&Path>) -> bool {
        let Some(target_path) = expected_path else {
            // Cannot reliably identify AI-Hub without expected binary path; fail closed against false positives
            return false;
        };

        #[cfg(windows)]
        {
            use windows_sys::Win32::{
                Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
                System::{
                    Diagnostics::ToolHelp::{
                        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
                        TH32CS_SNAPPROCESS,
                    },
                    Threading::{
                        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
                    },
                },
            };

            let mut candidate_names: Vec<String> =
                vec!["app.exe".to_string(), "ai-hub.exe".to_string()];
            if let Some(fname) = target_path.file_name().and_then(|f| f.to_str()) {
                let lower_fname = fname.to_lowercase();
                if !candidate_names
                    .iter()
                    .any(|c| c.to_lowercase() == lower_fname)
                {
                    candidate_names.push(fname.to_string());
                }
            }

            // 1. First attempt: fast, native Toolhelp32 process snapshot (localization-independent)
            let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
            if snapshot != INVALID_HANDLE_VALUE {
                let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
                entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;

                if unsafe { Process32FirstW(snapshot, &mut entry) } != 0 {
                    loop {
                        let null_pos = entry
                            .szExeFile
                            .iter()
                            .position(|&c| c == 0)
                            .unwrap_or(entry.szExeFile.len());
                        let exe_name = String::from_utf16_lossy(&entry.szExeFile[..null_pos]);
                        let lower_name = exe_name.to_lowercase();

                        if candidate_names
                            .iter()
                            .any(|c| c.to_lowercase() == lower_name)
                        {
                            let pid = entry.th32ProcessID;
                            if pid != 0 {
                                let handle = unsafe {
                                    OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid)
                                };
                                if !handle.is_null() {
                                    let mut buf = [0u16; 1024];
                                    let mut size = buf.len() as u32;
                                    let ok = unsafe {
                                        QueryFullProcessImageNameW(
                                            handle,
                                            0,
                                            buf.as_mut_ptr(),
                                            &mut size,
                                        )
                                    };
                                    unsafe { CloseHandle(handle) };

                                    if ok != 0 && size > 0 {
                                        let proc_image =
                                            String::from_utf16_lossy(&buf[..size as usize]);
                                        let proc_path = Path::new(&proc_image);

                                        if paths_refer_to_same_binary(proc_path, target_path) {
                                            unsafe { CloseHandle(snapshot) };
                                            return true;
                                        }
                                    }
                                }
                            }
                        }

                        if unsafe { Process32NextW(snapshot, &mut entry) } == 0 {
                            break;
                        }
                    }
                }
                unsafe { CloseHandle(snapshot) };
            }

            // 2. Fallback: tasklist.exe query
            for img in &candidate_names {
                let output = std::process::Command::new("tasklist.exe")
                    .arg("/FI")
                    .arg(format!("IMAGENAME eq {img}"))
                    .arg("/FO")
                    .arg("CSV")
                    .arg("/NH")
                    .output();

                if let Ok(out) = output {
                    let stdout = String::from_utf8_lossy(&out.stdout);
                    for line in stdout.lines() {
                        let trimmed = line.trim();
                        if trimmed.is_empty() || trimmed.starts_with("INFO:") {
                            continue;
                        }

                        // CSV format: "Image Name","PID","Session Name","Session#","Mem Usage"
                        let parts: Vec<&str> = trimmed
                            .split(',')
                            .map(|s| s.trim_matches('"').trim())
                            .collect();

                        if parts.len() >= 2 {
                            if let Ok(pid) = parts[1].parse::<u32>() {
                                if pid == 0 {
                                    continue;
                                }

                                let handle = unsafe {
                                    OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid)
                                };
                                if !handle.is_null() {
                                    let mut buf = [0u16; 1024];
                                    let mut size = buf.len() as u32;
                                    let ok = unsafe {
                                        QueryFullProcessImageNameW(
                                            handle,
                                            0,
                                            buf.as_mut_ptr(),
                                            &mut size,
                                        )
                                    };
                                    unsafe { CloseHandle(handle) };

                                    if ok != 0 && size > 0 {
                                        let proc_image =
                                            String::from_utf16_lossy(&buf[..size as usize]);
                                        let proc_path = Path::new(&proc_image);

                                        let matches =
                                            paths_refer_to_same_binary(proc_path, target_path);

                                        if matches {
                                            return true;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        #[cfg(not(windows))]
        {
            let _ = target_path;
        }

        false
    }

    fn spawn_detached(&self, exe_path: &Path) -> Result<u32, String> {
        let mut cmd = std::process::Command::new(exe_path);
        cmd.stdin(std::process::Stdio::null());
        cmd.stdout(std::process::Stdio::null());
        cmd.stderr(std::process::Stdio::null());

        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const DETACHED_PROCESS: u32 = 0x00000008;
            const CREATE_NEW_PROCESS_GROUP: u32 = 0x00000200;
            cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
        }

        let child = cmd
            .spawn()
            .map_err(|e| format!("Failed to spawn detached process '{:?}': {e}", exe_path))?;

        Ok(child.id())
    }
}

/// Validates whether a file on disk is a genuine Windows PE executable targeting AMD64 (x86_64).
pub fn validate_amd64_pe_file(path: &Path) -> Result<(), String> {
    let metadata =
        std::fs::metadata(path).map_err(|e| format!("Cannot read file metadata: {e}"))?;
    if !metadata.is_file() {
        return Err("Target path is not a regular file".to_string());
    }
    if metadata.len() < 70 {
        return Err(format!(
            "File size too small ({} bytes, min 70 required for PE)",
            metadata.len()
        ));
    }

    let mut file =
        std::fs::File::open(path).map_err(|e| format!("Cannot open binary for inspection: {e}"))?;
    use std::io::{Read, Seek, SeekFrom};

    let mut dos_header = [0u8; 64];
    file.read_exact(&mut dos_header)
        .map_err(|e| format!("Failed to read DOS header: {e}"))?;

    // Validate DOS MZ signature
    if dos_header[0] != b'M' || dos_header[1] != b'Z' {
        return Err("Missing DOS MZ magic header (0x4D, 0x5A)".to_string());
    }

    // Read e_lfanew at offset 0x3C (4 bytes little-endian)
    let e_lfanew = u32::from_le_bytes([
        dos_header[0x3C],
        dos_header[0x3D],
        dos_header[0x3E],
        dos_header[0x3F],
    ]) as u64;

    // Bounds check: e_lfanew must be at least 64 bytes and leave room for PE signature (4) + Machine (2)
    if e_lfanew < 64 {
        return Err(format!("Invalid e_lfanew offset {e_lfanew} (< 64)"));
    }
    if e_lfanew
        .checked_add(6)
        .map_or(true, |end| end > metadata.len())
    {
        return Err(format!(
            "e_lfanew offset {e_lfanew} points past file boundary ({})",
            metadata.len()
        ));
    }

    file.seek(SeekFrom::Start(e_lfanew))
        .map_err(|e| format!("Failed to seek to PE header: {e}"))?;

    let mut pe_header = [0u8; 6];
    file.read_exact(&mut pe_header)
        .map_err(|e| format!("Failed to read PE signature: {e}"))?;

    // Check PE\0\0 signature
    if pe_header[0] != b'P' || pe_header[1] != b'E' || pe_header[2] != 0 || pe_header[3] != 0 {
        return Err("Missing PE\\0\\0 signature at e_lfanew".to_string());
    }

    // Check Machine == IMAGE_FILE_MACHINE_AMD64 (0x8664)
    let machine = u16::from_le_bytes([pe_header[4], pe_header[5]]);
    const IMAGE_FILE_MACHINE_AMD64: u16 = 0x8664;
    if machine != IMAGE_FILE_MACHINE_AMD64 {
        return Err(format!(
            "Non-AMD64 architecture (machine type 0x{:04x}, expected 0x8664)",
            machine
        ));
    }

    Ok(())
}

pub fn is_valid_amd64_pe_binary(path: &Path) -> bool {
    validate_amd64_pe_file(path).is_ok()
}

/// Validates raw in-memory bytes for AMD64 PE headers.
pub fn validate_amd64_pe_bytes(bytes: &[u8]) -> Result<(), String> {
    if bytes.len() < 70 {
        return Err(format!(
            "File size too small ({} bytes, min 70 required)",
            bytes.len()
        ));
    }
    if bytes[0] != b'M' || bytes[1] != b'Z' {
        return Err("Missing DOS MZ magic header".to_string());
    }
    let e_lfanew =
        u32::from_le_bytes([bytes[0x3C], bytes[0x3D], bytes[0x3E], bytes[0x3F]]) as usize;
    if e_lfanew < 64 {
        return Err(format!("Invalid e_lfanew offset {e_lfanew} (< 64)"));
    }
    if e_lfanew
        .checked_add(6)
        .map_or(true, |end| end > bytes.len())
    {
        return Err(format!(
            "e_lfanew offset {e_lfanew} points past file boundary ({})",
            bytes.len()
        ));
    }
    if bytes[e_lfanew..e_lfanew + 4] != [b'P', b'E', 0, 0] {
        return Err("Missing PE\\0\\0 signature at e_lfanew".to_string());
    }
    let machine = u16::from_le_bytes([bytes[e_lfanew + 4], bytes[e_lfanew + 5]]);
    const IMAGE_FILE_MACHINE_AMD64: u16 = 0x8664;
    if machine != IMAGE_FILE_MACHINE_AMD64 {
        return Err(format!(
            "Non-AMD64 architecture (machine type 0x{:04x}, expected 0x8664)",
            machine
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BinaryDiscoveryOutcome {
    Found(PathBuf),
    InvalidExecutable { path: PathBuf, reason: String },
    NotFound { checked_locations: Vec<PathBuf> },
}

pub struct WindowsAppLauncher {
    checker: Box<dyn WindowsProcessChecker>,
    custom_search_dirs: Vec<PathBuf>,
}

impl Default for WindowsAppLauncher {
    fn default() -> Self {
        Self::new()
    }
}

impl WindowsAppLauncher {
    pub fn new() -> Self {
        Self {
            checker: Box::new(NativeWindowsProcessChecker::new()),
            custom_search_dirs: Vec::new(),
        }
    }

    pub fn with_checker(checker: Box<dyn WindowsProcessChecker>) -> Self {
        Self {
            checker,
            custom_search_dirs: Vec::new(),
        }
    }

    pub fn with_checker_and_search_dirs(
        checker: Box<dyn WindowsProcessChecker>,
        custom_search_dirs: Vec<PathBuf>,
    ) -> Self {
        Self {
            checker,
            custom_search_dirs,
        }
    }

    fn is_excluded_installer_candidate(path: &Path) -> bool {
        if let Some(file_name) = path.file_name().and_then(|n| n.to_str()) {
            let name_lower = file_name.to_lowercase();
            if name_lower.contains("installer") {
                return true;
            }
        }
        if let Ok(current_exe) = std::env::current_exe() {
            if let (Ok(c1), Ok(c2)) = (path.canonicalize(), current_exe.canonicalize()) {
                if c1 == c2 {
                    return true;
                }
            }
        }
        false
    }

    pub fn discover_ai_hub_binary(&self) -> BinaryDiscoveryOutcome {
        let mut candidates = Vec::new();

        if !self.custom_search_dirs.is_empty() {
            // When custom search directories are explicitly configured (e.g. for isolated test suites),
            // strictly confine the search to those directories to avoid interference from real host builds.
            for dir in &self.custom_search_dirs {
                for name in &["app.exe", "ai-hub.exe"] {
                    candidates.push(dir.join(name));
                }
            }
        } else {
            // Default discovery hierarchy:
            // 1. Distribution release folder (dist/windows)
            for name in &["app.exe", "ai-hub.exe"] {
                candidates.push(PathBuf::from("dist").join("windows").join(name));
            }

            // 2. Current executable folder
            if let Ok(current_exe) = std::env::current_exe() {
                if let Some(parent) = current_exe.parent() {
                    for name in &["app.exe", "ai-hub.exe"] {
                        let cand = parent.join(name);
                        if !candidates.contains(&cand) {
                            candidates.push(cand);
                        }
                    }
                }
            }

            // 3. Project build directories — PREFER RELEASE OVER DEBUG
            let build_candidates = [
                PathBuf::from("apps")
                    .join("desktop")
                    .join("src-tauri")
                    .join("target")
                    .join("release")
                    .join("app.exe"),
                PathBuf::from("apps")
                    .join("desktop")
                    .join("src-tauri")
                    .join("target")
                    .join("release")
                    .join("ai-hub.exe"),
                PathBuf::from("target").join("release").join("app.exe"),
                PathBuf::from("target").join("release").join("ai-hub.exe"),
                PathBuf::from("apps")
                    .join("desktop")
                    .join("src-tauri")
                    .join("target")
                    .join("debug")
                    .join("app.exe"),
                PathBuf::from("apps")
                    .join("desktop")
                    .join("src-tauri")
                    .join("target")
                    .join("debug")
                    .join("ai-hub.exe"),
                PathBuf::from("target").join("debug").join("app.exe"),
                PathBuf::from("target").join("debug").join("ai-hub.exe"),
            ];

            for cand in build_candidates {
                if !candidates.contains(&cand) {
                    candidates.push(cand);
                }
            }

            // 4. System installed directories
            let mut system_dirs = Vec::new();
            if let Ok(local) = std::env::var("LOCALAPPDATA") {
                let p = PathBuf::from(local);
                system_dirs.push(p.join("Programs").join("AI-Hub"));
                system_dirs.push(p.join("Programs").join("ai-hub"));
                system_dirs.push(p.join("AI-Hub"));
            }
            if let Ok(pf) = std::env::var("ProgramFiles") {
                let p = PathBuf::from(pf);
                system_dirs.push(p.join("AI-Hub"));
                system_dirs.push(p.join("ai-hub"));
            }

            for dir in system_dirs {
                for name in &["app.exe", "ai-hub.exe"] {
                    let cand = dir.join(name);
                    if !candidates.contains(&cand) {
                        candidates.push(cand);
                    }
                }
            }
        }

        let mut first_invalid = None;
        let mut checked_locations = Vec::new();

        for cand in candidates {
            if Self::is_excluded_installer_candidate(&cand) {
                continue;
            }

            checked_locations.push(cand.clone());

            if cand.is_file() {
                match validate_amd64_pe_file(&cand) {
                    Ok(()) => return BinaryDiscoveryOutcome::Found(cand),
                    Err(reason) => {
                        if first_invalid.is_none() {
                            first_invalid = Some((cand, reason));
                        }
                    }
                }
            }
        }

        if let Some((path, reason)) = first_invalid {
            BinaryDiscoveryOutcome::InvalidExecutable { path, reason }
        } else {
            BinaryDiscoveryOutcome::NotFound { checked_locations }
        }
    }

    pub fn find_ai_hub_binary(&self) -> Option<PathBuf> {
        match self.discover_ai_hub_binary() {
            BinaryDiscoveryOutcome::Found(p) => Some(p),
            _ => None,
        }
    }

    pub fn is_ai_hub_running(&self) -> bool {
        let binary_path = self.find_ai_hub_binary();
        self.checker.is_ai_hub_running(binary_path.as_deref())
    }

    pub fn launch(&self) -> Result<String, String> {
        let outcome = self.discover_ai_hub_binary();

        match outcome {
            BinaryDiscoveryOutcome::Found(binary_path) => {
                if self.checker.is_ai_hub_running(Some(&binary_path)) {
                    return Ok(
                        "AI-Hub is already running (duplicate instance suppressed)".to_string()
                    );
                }
                let pid = self.checker.spawn_detached(&binary_path)?;
                Ok(format!(
                    "Launched AI-Hub process PID {pid} from '{}'",
                    binary_path.display()
                ))
            }
            BinaryDiscoveryOutcome::InvalidExecutable { path, reason } => Err(format!(
                "AI-Hub application executable at '{}' failed AMD64 PE validation: {reason}",
                path.display()
            )),
            BinaryDiscoveryOutcome::NotFound { checked_locations } => {
                let locations_list = checked_locations
                    .iter()
                    .take(8)
                    .map(|p| format!("  - {}", p.display()))
                    .collect::<Vec<_>>()
                    .join("\n");
                Err(format!(
                    "AI-Hub application executable was not found. Checked prioritized locations:\n{}\n\nHint: AI-Hub requires a genuine application build. Run 'cargo build --release --bin app' to build the desktop application.",
                    locations_list
                ))
            }
        }
    }
}
