use super::traits::RuntimePlatform;
use crate::domain::{
    discovery::{
        ApplicationSource, DiscoverySnapshot, DiscoveryStatus, InstalledApplication,
        MatchConfidence, ProviderDiscoveryResult,
    },
    error::RuntimeError,
    launch::{LaunchResult, LaunchStatus},
    lifecycle::{ProcessIdentity, ProcessInventoryItem, ProcessOwnership},
    provider::{LaunchType, ProviderDefinition, ProviderId},
    resource::{ResourceSnapshot, SystemMemory},
};
use std::{
    borrow::Cow,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// Abstraction for low-level Windows process and operating system operations.
/// This allows full unit testing with mocks on any platform while executing
/// genuine native Win32 APIs when compiled on Windows.
pub trait WindowsProcessLauncher: Send + Sync + std::fmt::Debug {
    fn spawn(&self, executable: &str, args: &[String]) -> Result<u32, RuntimeError>;
    fn get_process_creation_time(&self, pid: u32) -> Result<u64, RuntimeError>;
    fn is_running(&self, pid: u32, recorded_creation_time: Option<u64>) -> bool;
    fn get_process_image_path(&self, pid: u32) -> Result<String, RuntimeError>;
    fn get_process_command_line(&self, _pid: u32) -> Result<String, RuntimeError> {
        Ok(String::new())
    }
    fn send_close_message(&self, pid: u32) -> Result<bool, RuntimeError>;
    fn terminate_process(&self, pid: u32) -> Result<(), RuntimeError>;
    fn query_memory(&self) -> Result<SystemMemory, RuntimeError>;
    fn scan_installed_applications(
        &self,
        providers: &[ProviderDefinition],
    ) -> Vec<ProviderDiscoveryResult>;
    fn find_child_process(
        &self,
        _parent_pid: u32,
        _candidate_names: &[String],
    ) -> Result<Option<u32>, RuntimeError> {
        Ok(None)
    }
    fn find_main_process(&self, _candidate_names: &[String]) -> Result<Option<u32>, RuntimeError> {
        Ok(None)
    }
    fn find_candidate_processes(
        &self,
        candidate_names: &[String],
    ) -> Result<Vec<u32>, RuntimeError> {
        if let Some(pid) = self.find_main_process(candidate_names)? {
            Ok(vec![pid])
        } else {
            Ok(Vec::new())
        }
    }
    fn cache_process_image_path(&self, _pid: u32, _path: &str) {}
    fn find_process_fleet(
        &self,
        _main_pid: u32,
        _main_creation_ticks: Option<u64>,
    ) -> Result<Vec<u32>, RuntimeError> {
        Ok(Vec::new())
    }
    fn is_window_visible(&self, _pid: u32) -> bool {
        true
    }
    fn is_helper_process(&self, pid: u32) -> bool {
        if let Ok(path) = self.get_process_image_path(pid) {
            let clean = path.strip_prefix(r"\\?\").unwrap_or(&path);
            let file_name = WindowsRuntime::windows_file_name(clean)
                .map(|s| s.to_lowercase())
                .unwrap_or_default();
            if file_name.contains("crashpad")
                || file_name.contains("helper")
                || file_name.contains("renderer")
                || file_name.contains("gpu")
                || file_name == "crashpad_handler.exe"
                || file_name == "chrome_crashpad_handler.exe"
                || file_name == "elevated_helper.exe"
            {
                return true;
            }
        }

        if let Ok(cmdline) = self.get_process_command_line(pid) {
            let cmd_lower = cmdline.to_lowercase();
            if cmd_lower.contains("--type=")
                || cmd_lower.contains("-type=")
                || cmd_lower.contains("/type=")
                || cmd_lower.contains("--crashpad")
                || cmd_lower.contains("-crashpad")
                || cmd_lower.contains("/crashpad")
                || cmd_lower.contains("--crashpad-handler")
                || cmd_lower.contains("--crash-reporter")
                || cmd_lower.contains("--gpu-preferences")
                || cmd_lower.contains("--service-sandbox-type")
                || cmd_lower.contains("--utility-sub-type")
                || cmd_lower.contains("--renderer-client-id")
                || cmd_lower.contains("--enable-crashpad")
            {
                return true;
            }
        }

        false
    }
}

/// Generic words that must never trigger ambiguous or confirmed matches on Windows.
pub fn is_generic_windows_keyword(name: &str) -> bool {
    const GENERIC_WORDS: &[&str] = &[
        "ai",
        "chat",
        "bot",
        "assistant",
        "desktop",
        "hub",
        "client",
        "tool",
        "core",
        "base",
        "app",
        "windows",
        "microsoft",
        "installer",
        "setup",
    ];
    let lower = name.to_lowercase();
    GENERIC_WORDS.contains(&lower.as_str())
}

/// Native implementation of `WindowsProcessLauncher` utilizing Windows APIs.
#[derive(Debug, Default)]
pub struct OsWindowsLauncher {
    path_cache: std::sync::Mutex<std::collections::HashMap<u32, String>>,
}

impl OsWindowsLauncher {
    pub fn new() -> Self {
        Self {
            path_cache: std::sync::Mutex::new(std::collections::HashMap::new()),
        }
    }

    /// Resolve well-known Windows directories from environment variables
    fn get_well_known_directories() -> Vec<PathBuf> {
        let mut dirs = Vec::new();

        if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
            let p = PathBuf::from(local_app_data);
            dirs.push(p.join("Programs"));
            dirs.push(p.join("Microsoft").join("WindowsApps"));
            dirs.push(p);
        }

        if let Ok(app_data) = std::env::var("APPDATA") {
            let p = PathBuf::from(app_data);
            dirs.push(p.join("Programs"));
            dirs.push(p);
        }

        if let Ok(program_files) = std::env::var("ProgramFiles") {
            dirs.push(PathBuf::from(program_files));
        }

        if let Ok(program_files_x86) = std::env::var("ProgramFiles(x86)") {
            dirs.push(PathBuf::from(program_files_x86));
        }

        if let Ok(program_w6432) = std::env::var("ProgramW6432") {
            dirs.push(PathBuf::from(program_w6432));
        }

        if let Ok(program_data) = std::env::var("ProgramData") {
            dirs.push(PathBuf::from(program_data));
        }

        dirs
    }

    /// Scan Windows registry uninstall keys (HKCU and HKLM) for an application
    #[cfg(windows)]
    fn scan_registry_uninstall_keys(
        providers: &[ProviderDefinition],
    ) -> Vec<ProviderDiscoveryResult> {
        use windows_sys::Win32::System::Registry::{
            RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE,
            KEY_READ,
        };

        let mut results = Vec::new();
        let roots = [(HKEY_CURRENT_USER, "HKCU"), (HKEY_LOCAL_MACHINE, "HKLM")];
        let uninstall_subkeys = [
            "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
            "Software\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
        ];

        for &(root, _root_name) in &roots {
            for &subkey_path in &uninstall_subkeys {
                let wide_path: Vec<u16> = subkey_path
                    .encode_utf16()
                    .chain(std::iter::once(0))
                    .collect();

                let mut hkey: HKEY = std::ptr::null_mut();
                let status =
                    unsafe { RegOpenKeyExW(root, wide_path.as_ptr(), 0, KEY_READ, &mut hkey) };

                if status != 0 || hkey.is_null() {
                    continue;
                }

                let mut index = 0u32;
                let mut key_name_buf = [0u16; 256];

                loop {
                    let mut key_name_len = key_name_buf.len() as u32;
                    let enum_status = unsafe {
                        RegEnumKeyExW(
                            hkey,
                            index,
                            key_name_buf.as_mut_ptr(),
                            &mut key_name_len,
                            std::ptr::null_mut(),
                            std::ptr::null_mut(),
                            std::ptr::null_mut(),
                            std::ptr::null_mut(),
                        )
                    };

                    if enum_status != 0 {
                        break;
                    }

                    index += 1;
                    let subkey_name =
                        String::from_utf16_lossy(&key_name_buf[..key_name_len as usize]);

                    // Open app subkey
                    let wide_app_subkey: Vec<u16> = format!("{subkey_path}\\{subkey_name}")
                        .encode_utf16()
                        .chain(std::iter::once(0))
                        .collect();

                    let mut app_hkey: HKEY = std::ptr::null_mut();
                    if unsafe {
                        RegOpenKeyExW(root, wide_app_subkey.as_ptr(), 0, KEY_READ, &mut app_hkey)
                    } != 0
                        || app_hkey.is_null()
                    {
                        continue;
                    }

                    // Read DisplayName
                    let display_name = Self::read_registry_string(app_hkey, "DisplayName");
                    let display_version = Self::read_registry_string(app_hkey, "DisplayVersion");
                    let install_location = Self::read_registry_string(app_hkey, "InstallLocation");
                    let display_icon = Self::read_registry_string(app_hkey, "DisplayIcon");

                    unsafe { RegCloseKey(app_hkey) };

                    let search_haystack =
                        format!("{} {}", display_name.as_deref().unwrap_or(""), subkey_name)
                            .to_lowercase();

                    for provider in providers {
                        if results.iter().any(|r: &ProviderDiscoveryResult| {
                            r.provider_id == provider.id && r.status == DiscoveryStatus::Confirmed
                        }) {
                            continue;
                        }

                        let provider_slug = provider.id.as_str().to_lowercase();
                        let matches_registry_key = provider
                            .candidate_windows_registry_keys
                            .iter()
                            .any(|k| search_haystack.contains(&k.to_lowercase()));

                        let matches_slug = search_haystack.contains(&provider_slug)
                            && !is_generic_windows_keyword(&provider_slug);

                        if matches_registry_key || matches_slug {
                            // Check if we can locate an actual executable on disk
                            let mut resolved_exe = None;

                            // 1. Try DisplayIcon if it points to an existing .exe
                            if let Some(icon) = &display_icon {
                                let clean_icon = icon
                                    .split(',')
                                    .next()
                                    .unwrap_or(icon)
                                    .trim()
                                    .trim_matches('"')
                                    .trim();
                                if clean_icon.to_lowercase().ends_with(".exe") {
                                    let p = Path::new(clean_icon);
                                    if p.is_file() {
                                        resolved_exe = Some(p.to_string_lossy().to_string());
                                    }
                                }
                            }

                            // 2. Try InstallLocation + candidate executables (direct, bin, and app subfolders)
                            if resolved_exe.is_none() {
                                if let Some(loc) = &install_location {
                                    let clean_loc = loc.trim().trim_matches('"').trim();
                                    let loc_path = Path::new(clean_loc);
                                    for cand in &provider.candidate_windows_executables {
                                        for p in [
                                            loc_path.join(cand),
                                            loc_path.join("bin").join(cand),
                                            loc_path.join("app").join(cand),
                                        ] {
                                            if p.is_file() {
                                                resolved_exe =
                                                    Some(p.to_string_lossy().to_string());
                                                break;
                                            }
                                        }
                                        if resolved_exe.is_some() {
                                            break;
                                        }
                                    }
                                }
                            }

                            if let Some(exe_path) = resolved_exe {
                                if WindowsRuntime::is_path_matching_provider(
                                    Path::new(&exe_path),
                                    provider,
                                ) {
                                    results.push(ProviderDiscoveryResult {
                                        provider_id: provider.id,
                                        status: DiscoveryStatus::Confirmed,
                                        match_confidence: MatchConfidence::Confirmed,
                                        source: Some(ApplicationSource::WindowsApp),
                                        matched_package: Some(subkey_name.clone()),
                                        version: display_version.clone(),
                                        executable_path: Some(exe_path),
                                        details: Some(format!(
                                            "Discovered installed Windows application via registry '{}'",
                                            display_name.as_deref().unwrap_or(&subkey_name)
                                        )),
                                    });
                                }
                            }
                        }
                    }
                }

                unsafe { RegCloseKey(hkey) };
            }
        }

        results
    }

    #[cfg(windows)]
    fn read_registry_string(
        hkey: windows_sys::Win32::System::Registry::HKEY,
        value_name: &str,
    ) -> Option<String> {
        use windows_sys::Win32::System::Registry::RegQueryValueExW;

        let wide_val: Vec<u16> = value_name
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();

        let mut data_type = 0u32;
        let mut data_len = 0u32;

        let status = unsafe {
            RegQueryValueExW(
                hkey,
                wide_val.as_ptr(),
                std::ptr::null_mut(),
                &mut data_type,
                std::ptr::null_mut(),
                &mut data_len,
            )
        };

        if status != 0 || data_len == 0 {
            return None;
        }

        let mut buffer = vec![0u16; (data_len as usize / 2) + 1];
        let status = unsafe {
            RegQueryValueExW(
                hkey,
                wide_val.as_ptr(),
                std::ptr::null_mut(),
                &mut data_type,
                buffer.as_mut_ptr() as *mut u8,
                &mut data_len,
            )
        };

        if status == 0 {
            let actual_len = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
            Some(
                String::from_utf16_lossy(&buffer[..actual_len])
                    .trim()
                    .to_string(),
            )
        } else {
            None
        }
    }

    /// Scan Windows App Paths registry keys (HKCU and HKLM) for candidate executables
    #[cfg(windows)]
    fn scan_registry_app_paths(providers: &[ProviderDefinition]) -> Vec<ProviderDiscoveryResult> {
        use windows_sys::Win32::System::Registry::{
            RegCloseKey, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ,
        };

        let mut results = Vec::new();
        let roots = [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE];

        for &root in &roots {
            for provider in providers {
                if results.iter().any(|r: &ProviderDiscoveryResult| {
                    r.provider_id == provider.id && r.status == DiscoveryStatus::Confirmed
                }) {
                    continue;
                }

                for candidate in &provider.candidate_windows_executables {
                    let subkeys = [
                        format!("Software\\Microsoft\\Windows\\CurrentVersion\\App Paths\\{candidate}"),
                        format!("Software\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\App Paths\\{candidate}"),
                    ];

                    for subkey in &subkeys {
                        let wide_subkey: Vec<u16> =
                            subkey.encode_utf16().chain(std::iter::once(0)).collect();

                        let mut app_hkey: HKEY = std::ptr::null_mut();
                        if unsafe {
                            RegOpenKeyExW(root, wide_subkey.as_ptr(), 0, KEY_READ, &mut app_hkey)
                        } == 0
                            && !app_hkey.is_null()
                        {
                            let exe_raw = Self::read_registry_string(app_hkey, "");
                            unsafe { RegCloseKey(app_hkey) };

                            if let Some(raw_path) = exe_raw {
                                let clean_path = raw_path.trim().trim_matches('"').trim();
                                if !clean_path.is_empty() {
                                    let p = Path::new(clean_path);
                                    if p.is_file() {
                                        results.push(ProviderDiscoveryResult {
                                            provider_id: provider.id,
                                            status: DiscoveryStatus::Confirmed,
                                            match_confidence: MatchConfidence::Confirmed,
                                            source: Some(ApplicationSource::WindowsApp),
                                            matched_package: Some(candidate.clone()),
                                            version: None,
                                            executable_path: Some(clean_path.to_string()),
                                            details: Some(format!(
                                                "Discovered installed Windows application via App Paths registry for '{candidate}'"
                                            )),
                                        });
                                        break;
                                    }
                                }
                            }
                        }
                    }

                    if results.iter().any(|r: &ProviderDiscoveryResult| {
                        r.provider_id == provider.id && r.status == DiscoveryStatus::Confirmed
                    }) {
                        break;
                    }
                }
            }
        }

        results
    }

    /// Recursively collect .lnk files from a directory up to max_depth
    fn collect_lnk_files(
        dir: &Path,
        current_depth: usize,
        max_depth: usize,
        files: &mut Vec<PathBuf>,
    ) {
        if current_depth > max_depth {
            return;
        }
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_file() {
                    if let Some(ext) = path.extension() {
                        if ext.eq_ignore_ascii_case("lnk") {
                            files.push(path);
                        }
                    }
                } else if path.is_dir() {
                    Self::collect_lnk_files(&path, current_depth + 1, max_depth, files);
                }
            }
        }
    }

    /// Scan Start Menu directories for shortcuts (.lnk) pointing to candidate executables
    fn scan_start_menu_shortcuts(providers: &[ProviderDefinition]) -> Vec<ProviderDiscoveryResult> {
        let mut start_menu_dirs = Vec::new();

        if let Ok(app_data) = std::env::var("APPDATA") {
            let user_start = PathBuf::from(app_data)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs");
            if user_start.is_dir() {
                start_menu_dirs.push(user_start);
            }
        }

        if let Ok(program_data) = std::env::var("ProgramData") {
            let common_start = PathBuf::from(program_data)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs");
            if common_start.is_dir() {
                start_menu_dirs.push(common_start);
            }
        }

        Self::scan_start_menu_directories(&start_menu_dirs, providers)
    }

    /// Scan provided Start Menu directories for shortcuts (.lnk) pointing to candidate executables
    pub fn scan_start_menu_directories(
        start_menu_dirs: &[PathBuf],
        providers: &[ProviderDefinition],
    ) -> Vec<ProviderDiscoveryResult> {
        let mut results = Vec::new();
        let mut all_lnk_files = Vec::new();
        for sm_dir in start_menu_dirs {
            if sm_dir.is_dir() {
                Self::collect_lnk_files(sm_dir, 0, 3, &mut all_lnk_files);
            }
        }

        for provider in providers {
            if results.iter().any(|r: &ProviderDiscoveryResult| {
                r.provider_id == provider.id && r.status == DiscoveryStatus::Confirmed
            }) {
                continue;
            }

            let mut match_stems = Vec::new();
            for cand in &provider.candidate_windows_executables {
                if let Some(stem) = cand
                    .strip_suffix(".exe")
                    .or_else(|| cand.strip_suffix(".EXE"))
                {
                    match_stems.push(stem.to_lowercase());
                }
            }
            let provider_name_lower = provider.name.to_lowercase();
            let provider_id_lower = provider.id.as_str().to_lowercase();
            let vendor_lower = provider.vendor.to_lowercase();

            for lnk_path in &all_lnk_files {
                let file_stem = lnk_path
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_lowercase())
                    .unwrap_or_default();

                let is_match_name = match_stems.iter().any(|s| file_stem.contains(s))
                    || file_stem.contains(&provider_name_lower)
                    || file_stem.contains(&provider_id_lower)
                    || file_stem.contains(&vendor_lower);

                if is_match_name {
                    if let Ok(bytes) = std::fs::read(lnk_path) {
                        if let Some(target_exe) = Self::extract_executable_from_lnk(
                            &bytes,
                            &provider.candidate_windows_executables,
                        ) {
                            results.push(ProviderDiscoveryResult {
                                provider_id: provider.id,
                                status: DiscoveryStatus::Confirmed,
                                match_confidence: MatchConfidence::Confirmed,
                                source: Some(ApplicationSource::WindowsApp),
                                matched_package: Some(
                                    lnk_path
                                        .file_name()
                                        .map(|n| n.to_string_lossy().to_string())
                                        .unwrap_or_else(|| format!("{}.lnk", provider.name)),
                                ),
                                version: None,
                                executable_path: Some(target_exe.clone()),
                                details: Some(format!(
                                    "Discovered installed Windows application via Start Menu shortcut '{}'",
                                    lnk_path.display()
                                )),
                            });
                            break;
                        }
                    }
                }
            }
        }

        results
    }

    /// Extract an absolute .exe target path from raw .lnk shortcut bytes
    pub fn extract_executable_from_lnk(bytes: &[u8], candidate_names: &[String]) -> Option<String> {
        // Try UTF-8 / ASCII first
        if let Some(path) =
            Self::find_exe_path_in_str(&String::from_utf8_lossy(bytes), candidate_names)
        {
            return Some(path);
        }

        // Try UTF-16 LE at even byte alignment
        if bytes.len() >= 2 {
            let u16_vec: Vec<u16> = bytes
                .chunks_exact(2)
                .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
                .collect();
            let utf16_str = String::from_utf16_lossy(&u16_vec);
            if let Some(path) = Self::find_exe_path_in_str(&utf16_str, candidate_names) {
                return Some(path);
            }
        }

        // Try UTF-16 LE at odd byte alignment
        if bytes.len() >= 3 {
            let u16_vec: Vec<u16> = bytes[1..]
                .chunks_exact(2)
                .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
                .collect();
            let utf16_str = String::from_utf16_lossy(&u16_vec);
            if let Some(path) = Self::find_exe_path_in_str(&utf16_str, candidate_names) {
                return Some(path);
            }
        }

        None
    }

    fn find_exe_path_in_str(haystack: &str, candidate_names: &[String]) -> Option<String> {
        let lower_haystack = haystack.to_lowercase();
        for candidate in candidate_names {
            let lower_cand = candidate.to_lowercase();
            let mut search_idx = 0;
            while let Some(rel_pos) = lower_haystack[search_idx..].find(&lower_cand) {
                let match_end = search_idx + rel_pos + lower_cand.len();
                let slice = &haystack[..match_end];
                if let Some(colon_idx) = slice.rfind(":\\") {
                    if colon_idx > 0 {
                        let drive_char = slice.as_bytes()[colon_idx - 1];
                        if (drive_char as char).is_ascii_alphabetic() {
                            let potential_path = &slice[colon_idx - 1..match_end];
                            let p = Path::new(potential_path);
                            if p.is_file() {
                                return Some(p.to_string_lossy().to_string());
                            }
                        }
                    }
                }
                search_idx = match_end;
            }
        }
        None
    }

    pub fn scan_directories(
        providers: &[ProviderDefinition],
        search_dirs: &[PathBuf],
        start_menu_dirs: &[PathBuf],
        include_system_registry_and_path: bool,
    ) -> Vec<ProviderDiscoveryResult> {
        let mut results = Vec::new();

        // 1. Scan Registry uninstall entries & App Paths (when scanning live host)
        if include_system_registry_and_path {
            #[cfg(windows)]
            {
                results.extend(Self::scan_registry_uninstall_keys(providers));
                results.extend(Self::scan_registry_app_paths(providers));
            }
            // 2. Scan Start Menu shortcuts from host locations
            results.extend(Self::scan_start_menu_shortcuts(providers));
        }

        if !start_menu_dirs.is_empty() {
            results.extend(Self::scan_start_menu_directories(
                start_menu_dirs,
                providers,
            ));
        }

        // 3. Scan well-known Windows directories for each provider
        for provider in providers {
            // If already discovered via registry or shortcuts, skip filesystem scan
            if results.iter().any(|r: &ProviderDiscoveryResult| {
                r.provider_id == provider.id && r.status == DiscoveryStatus::Confirmed
            }) {
                continue;
            }

            let mut matched_exe_path: Option<String> = None;
            let mut matched_exe_name: Option<String> = None;

            // Check candidate executables in well-known directories
            for dir in search_dirs {
                for candidate in &provider.candidate_windows_executables {
                    // Check direct path: dir / candidate
                    let direct = dir.join(candidate);
                    if direct.is_file() {
                        matched_exe_path = Some(direct.to_string_lossy().to_string());
                        matched_exe_name = Some(candidate.clone());
                        break;
                    }

                    // Check subfolder path: dir / vendor / candidate
                    let vendor_sub = dir.join(&provider.vendor).join(candidate);
                    if vendor_sub.is_file() {
                        matched_exe_path = Some(vendor_sub.to_string_lossy().to_string());
                        matched_exe_name = Some(candidate.clone());
                        break;
                    }

                    // Check subfolder path: dir / vendor / provider_name / candidate
                    let vendor_app_sub = dir
                        .join(&provider.vendor)
                        .join(&provider.name)
                        .join(candidate);
                    if vendor_app_sub.is_file() {
                        matched_exe_path = Some(vendor_app_sub.to_string_lossy().to_string());
                        matched_exe_name = Some(candidate.clone());
                        break;
                    }

                    // Check subfolder path: dir / provider_name / candidate
                    let subfolder = dir.join(&provider.name).join(candidate);
                    if subfolder.is_file() {
                        matched_exe_path = Some(subfolder.to_string_lossy().to_string());
                        matched_exe_name = Some(candidate.clone());
                        break;
                    }

                    // Check subfolder path: dir / provider_id / candidate
                    let subfolder_id = dir.join(provider.id.as_str()).join(candidate);
                    if subfolder_id.is_file() {
                        matched_exe_path = Some(subfolder_id.to_string_lossy().to_string());
                        matched_exe_name = Some(candidate.clone());
                        break;
                    }
                }
                if matched_exe_path.is_some() {
                    break;
                }
            }

            // Check system PATH
            if include_system_registry_and_path && matched_exe_path.is_none() {
                if let Ok(path_var) = std::env::var("PATH") {
                    for path_dir in path_var.split(';') {
                        let trimmed = path_dir.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        for candidate in &provider.candidate_windows_executables {
                            if provider.id == ProviderId::Perplexity
                                && candidate.to_lowercase().contains("comet")
                            {
                                continue;
                            }
                            let candidate_path = Path::new(trimmed).join(candidate);
                            if candidate_path.is_file() {
                                if !WindowsRuntime::is_path_matching_provider(
                                    &candidate_path,
                                    provider,
                                ) {
                                    continue;
                                }
                                matched_exe_path =
                                    Some(candidate_path.to_string_lossy().to_string());
                                matched_exe_name = Some(candidate.clone());
                                break;
                            }
                        }
                        if matched_exe_path.is_some() {
                            break;
                        }
                    }
                }
            }

            if let Some(exe_path) = matched_exe_path {
                results.push(ProviderDiscoveryResult {
                    provider_id: provider.id,
                    status: DiscoveryStatus::Confirmed,
                    match_confidence: MatchConfidence::Confirmed,
                    source: Some(ApplicationSource::WindowsApp),
                    matched_package: matched_exe_name,
                    version: None,
                    executable_path: Some(exe_path.clone()),
                    details: Some(format!(
                        "Discovered installed Windows executable at '{exe_path}'"
                    )),
                });
            } else {
                results.push(ProviderDiscoveryResult {
                    provider_id: provider.id,
                    status: DiscoveryStatus::NotInstalled,
                    match_confidence: MatchConfidence::None,
                    source: None,
                    matched_package: None,
                    version: None,
                    executable_path: None,
                    details: Some(format!(
                        "No native Windows desktop application found matching {}",
                        provider.name
                    )),
                });
            }
        }

        results
    }
}

impl WindowsProcessLauncher for OsWindowsLauncher {
    fn spawn(&self, executable: &str, args: &[String]) -> Result<u32, RuntimeError> {
        let mut cmd = std::process::Command::new(executable);
        cmd.args(args);
        cmd.stdin(std::process::Stdio::null());
        cmd.stdout(std::process::Stdio::null());
        cmd.stderr(std::process::Stdio::null());

        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NEW_PROCESS_GROUP: u32 = 0x00000200;
            cmd.creation_flags(CREATE_NEW_PROCESS_GROUP);
        }

        let child = cmd.spawn().map_err(|e| {
            RuntimeError::LaunchFailed(format!(
                "Failed to spawn Windows process '{executable}': {e}"
            ))
        })?;

        let pid = child.id();
        if let Ok(mut cache) = self.path_cache.lock() {
            cache.insert(pid, executable.to_string());
        }

        Ok(pid)
    }

    fn cache_process_image_path(&self, pid: u32, path: &str) {
        if let Ok(mut cache) = self.path_cache.lock() {
            cache.insert(pid, path.to_string());
        }
    }

    fn get_process_creation_time(&self, pid: u32) -> Result<u64, RuntimeError> {
        if pid == 0 || pid > 4_194_304 {
            return Err(RuntimeError::Internal(format!("Invalid process PID {pid}")));
        }

        #[cfg(windows)]
        {
            use windows_sys::Win32::{
                Foundation::CloseHandle,
                System::Threading::{
                    GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
                },
            };

            let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
            if handle.is_null() {
                return Err(RuntimeError::ProcessVerificationFailed(format!(
                    "Unable to open process PID {pid} to query creation time"
                )));
            }

            let mut creation = unsafe { std::mem::zeroed() };
            let mut exit = unsafe { std::mem::zeroed() };
            let mut kernel = unsafe { std::mem::zeroed() };
            let mut user = unsafe { std::mem::zeroed() };

            let ok = unsafe {
                GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user)
            };
            unsafe { CloseHandle(handle) };

            if ok != 0 {
                let ticks =
                    ((creation.dwHighDateTime as u64) << 32) | (creation.dwLowDateTime as u64);
                Ok(ticks)
            } else {
                Err(RuntimeError::ProcessVerificationFailed(format!(
                    "GetProcessTimes failed for PID {pid}"
                )))
            }
        }
        #[cfg(not(windows))]
        {
            let now_ms = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            Ok(now_ms)
        }
    }

    fn is_running(&self, pid: u32, recorded_creation_time: Option<u64>) -> bool {
        if pid == 0 || pid > 4_194_304 {
            return false;
        }

        #[cfg(windows)]
        {
            use windows_sys::Win32::{
                Foundation::CloseHandle,
                System::Threading::{
                    GetExitCodeProcess, GetProcessTimes, OpenProcess,
                    PROCESS_QUERY_LIMITED_INFORMATION,
                },
            };

            let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
            if handle.is_null() {
                let err = unsafe { windows_sys::Win32::Foundation::GetLastError() };
                const ERROR_ACCESS_DENIED: u32 = 5;
                if err == ERROR_ACCESS_DENIED {
                    return true;
                }
                return false;
            }

            let mut exit_code = 0u32;
            let ok = unsafe { GetExitCodeProcess(handle, &mut exit_code) };
            const STILL_ACTIVE: u32 = 259;

            if ok == 0 {
                let err = unsafe { windows_sys::Win32::Foundation::GetLastError() };
                unsafe { CloseHandle(handle) };
                const ERROR_ACCESS_DENIED: u32 = 5;
                if err == ERROR_ACCESS_DENIED {
                    return true;
                }
                return false;
            }

            if exit_code != STILL_ACTIVE {
                unsafe { CloseHandle(handle) };
                return false;
            }

            // PID reuse detection: creation time must match recorded timestamp
            if let Some(recorded_ticks) = recorded_creation_time {
                let mut creation = unsafe { std::mem::zeroed() };
                let mut exit = unsafe { std::mem::zeroed() };
                let mut kernel = unsafe { std::mem::zeroed() };
                let mut user = unsafe { std::mem::zeroed() };

                let ok_times = unsafe {
                    GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user)
                };
                unsafe { CloseHandle(handle) };

                if ok_times != 0 {
                    let current_ticks =
                        ((creation.dwHighDateTime as u64) << 32) | (creation.dwLowDateTime as u64);
                    return current_ticks == recorded_ticks;
                }
                return false;
            }

            unsafe { CloseHandle(handle) };
            true
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    fn get_process_image_path(&self, pid: u32) -> Result<String, RuntimeError> {
        if pid == 0 || pid > 4_194_304 {
            return Err(RuntimeError::Internal(format!("Invalid process PID {pid}")));
        }

        #[cfg(windows)]
        {
            use windows_sys::Win32::{
                Foundation::CloseHandle,
                System::Threading::{
                    OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
                },
            };

            let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
            if handle.is_null() {
                return Err(RuntimeError::ProcessVerificationFailed(format!(
                    "Unable to open process PID {pid} for image validation"
                )));
            }

            let mut buf = [0u16; 1024];
            let mut size = buf.len() as u32;

            let ok = unsafe { QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut size) };
            unsafe { CloseHandle(handle) };

            if ok != 0 && size > 0 {
                let path_str = String::from_utf16_lossy(&buf[..size as usize]);
                if let Ok(mut cache) = self.path_cache.lock() {
                    cache.insert(pid, path_str.clone());
                }
                Ok(path_str)
            } else {
                Err(RuntimeError::ProcessVerificationFailed(format!(
                    "QueryFullProcessImageNameW failed for PID {pid}"
                )))
            }
        }
        #[cfg(not(windows))]
        {
            Err(RuntimeError::PlatformNotSupported(
                "Windows process image inspection is only supported on Windows".to_string(),
            ))
        }
    }

    fn get_process_command_line(&self, pid: u32) -> Result<String, RuntimeError> {
        if pid == 0 || pid > 4_194_304 {
            return Err(RuntimeError::Internal(format!("Invalid process PID {pid}")));
        }

        #[cfg(windows)]
        {
            use windows_sys::Win32::{
                Foundation::{CloseHandle, HANDLE},
                System::{
                    Diagnostics::Debug::ReadProcessMemory,
                    LibraryLoader::{GetModuleHandleA, GetProcAddress},
                    Threading::{OpenProcess, PROCESS_QUERY_INFORMATION, PROCESS_VM_READ},
                },
            };

            let handle =
                unsafe { OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, 0, pid) };
            if handle.is_null() {
                return Err(RuntimeError::ProcessVerificationFailed(format!(
                    "Unable to open process PID {pid} for command line query"
                )));
            }

            let ntdll = unsafe { GetModuleHandleA(b"ntdll.dll\0".as_ptr()) };
            if ntdll.is_null() {
                unsafe { CloseHandle(handle) };
                return Err(RuntimeError::Internal(
                    "ntdll.dll handle unavailable".to_string(),
                ));
            }

            let proc_addr =
                unsafe { GetProcAddress(ntdll, b"NtQueryInformationProcess\0".as_ptr()) };
            let nt_query_opt: Option<
                unsafe extern "system" fn(HANDLE, u32, *mut std::ffi::c_void, u32, *mut u32) -> i32,
            > = unsafe { std::mem::transmute(proc_addr) };

            let nt_query = match nt_query_opt {
                Some(f) => f,
                None => {
                    unsafe { CloseHandle(handle) };
                    return Err(RuntimeError::Internal(
                        "NtQueryInformationProcess not found".to_string(),
                    ));
                }
            };

            #[repr(C)]
            struct ProcessBasicInfo {
                exit_status: i32,
                peb_base_address: *mut std::ffi::c_void,
                affinity_mask: usize,
                base_priority: i32,
                unique_process_id: usize,
                inherited_from_unique_process_id: usize,
            }

            let mut pbi: ProcessBasicInfo = unsafe { std::mem::zeroed() };
            let mut ret_len = 0u32;
            let status = unsafe {
                nt_query(
                    handle,
                    0, // ProcessBasicInformation
                    &mut pbi as *mut _ as *mut std::ffi::c_void,
                    std::mem::size_of::<ProcessBasicInfo>() as u32,
                    &mut ret_len,
                )
            };

            if status != 0 || pbi.peb_base_address.is_null() {
                unsafe { CloseHandle(handle) };
                return Err(RuntimeError::ProcessVerificationFailed(format!(
                    "NtQueryInformationProcess failed with status {status:#x} for PID {pid}"
                )));
            }

            // PEB.ProcessParameters offset is 0x20 on 64-bit Windows
            let mut proc_params: *mut std::ffi::c_void = std::ptr::null_mut();
            let mut bytes_read = 0usize;
            let ok = unsafe {
                ReadProcessMemory(
                    handle,
                    pbi.peb_base_address.cast::<u8>().add(0x20) as *const std::ffi::c_void,
                    &mut proc_params as *mut _ as *mut std::ffi::c_void,
                    std::mem::size_of::<*mut std::ffi::c_void>(),
                    &mut bytes_read,
                )
            };

            if ok == 0 || proc_params.is_null() {
                unsafe { CloseHandle(handle) };
                return Err(RuntimeError::ProcessVerificationFailed(format!(
                    "Failed to read ProcessParameters from PEB for PID {pid}"
                )));
            }

            // RTL_USER_PROCESS_PARAMETERS.CommandLine offset is 0x70 on 64-bit Windows
            #[repr(C)]
            struct UnicodeString {
                length: u16,
                maximum_length: u16,
                _pad: u32,
                buffer: *mut u16,
            }

            let mut cmd_line_str: UnicodeString = unsafe { std::mem::zeroed() };
            let ok = unsafe {
                ReadProcessMemory(
                    handle,
                    proc_params.cast::<u8>().add(0x70) as *const std::ffi::c_void,
                    &mut cmd_line_str as *mut _ as *mut std::ffi::c_void,
                    std::mem::size_of::<UnicodeString>(),
                    &mut bytes_read,
                )
            };

            if ok == 0 || cmd_line_str.buffer.is_null() || cmd_line_str.length == 0 {
                unsafe { CloseHandle(handle) };
                return Ok(String::new());
            }

            let char_count = (cmd_line_str.length as usize / 2).min(8192);
            let mut buf = vec![0u16; char_count];
            let ok = unsafe {
                ReadProcessMemory(
                    handle,
                    cmd_line_str.buffer as *const std::ffi::c_void,
                    buf.as_mut_ptr() as *mut std::ffi::c_void,
                    char_count * 2,
                    &mut bytes_read,
                )
            };
            unsafe { CloseHandle(handle) };

            if ok != 0 {
                let actual_chars = bytes_read / 2;
                Ok(String::from_utf16_lossy(&buf[..actual_chars]))
            } else {
                Ok(String::new())
            }
        }
        #[cfg(not(windows))]
        {
            let _ = pid;
            Ok(String::new())
        }
    }

    fn is_helper_process(&self, pid: u32) -> bool {
        if let Ok(path) = self.get_process_image_path(pid) {
            let clean = path.strip_prefix(r"\\?\").unwrap_or(&path);
            let file_name = WindowsRuntime::windows_file_name(clean)
                .map(|s| s.to_lowercase())
                .unwrap_or_default();
            if file_name.contains("crashpad")
                || file_name.contains("helper")
                || file_name.contains("renderer")
                || file_name.contains("gpu")
                || file_name == "crashpad_handler.exe"
                || file_name == "chrome_crashpad_handler.exe"
                || file_name == "elevated_helper.exe"
            {
                return true;
            }
        }

        if let Ok(cmdline) = self.get_process_command_line(pid) {
            let cmd_lower = cmdline.to_lowercase();
            if cmd_lower.contains("--type=")
                || cmd_lower.contains("-type=")
                || cmd_lower.contains("/type=")
                || cmd_lower.contains("--crashpad")
                || cmd_lower.contains("-crashpad")
                || cmd_lower.contains("/crashpad")
                || cmd_lower.contains("--crashpad-handler")
                || cmd_lower.contains("--crash-reporter")
                || cmd_lower.contains("--gpu-preferences")
                || cmd_lower.contains("--service-sandbox-type")
                || cmd_lower.contains("--utility-sub-type")
                || cmd_lower.contains("--renderer-client-id")
                || cmd_lower.contains("--enable-crashpad")
            {
                return true;
            }
        }

        false
    }

    fn send_close_message(&self, pid: u32) -> Result<bool, RuntimeError> {
        if pid == 0 || pid > 4_194_304 {
            return Err(RuntimeError::Internal(format!("Invalid process PID {pid}")));
        }

        #[cfg(windows)]
        {
            use windows_sys::Win32::{
                Foundation::{BOOL, HWND, LPARAM},
                UI::WindowsAndMessaging::{
                    EnumWindows, GetWindowThreadProcessId, PostMessageW, WM_CLOSE,
                },
            };

            let mut target_pids = vec![pid];
            // Include descendant child processes so child/worker windows also receive WM_CLOSE
            {
                use windows_sys::Win32::{
                    Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
                    System::Diagnostics::ToolHelp::{
                        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
                        TH32CS_SNAPPROCESS,
                    },
                };
                let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
                if snapshot != INVALID_HANDLE_VALUE {
                    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
                    entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;

                    let mut all_procs = Vec::new();
                    if unsafe { Process32FirstW(snapshot, &mut entry) } != 0 {
                        loop {
                            all_procs.push((entry.th32ProcessID, entry.th32ParentProcessID));
                            if unsafe { Process32NextW(snapshot, &mut entry) } == 0 {
                                break;
                            }
                        }
                    }
                    unsafe { CloseHandle(snapshot) };

                    let mut current_parents = vec![pid];
                    for _depth in 0..4 {
                        let mut next_parents = Vec::new();
                        for &(proc_id, parent_id) in &all_procs {
                            if current_parents.contains(&parent_id)
                                && proc_id != 0
                                && !target_pids.contains(&proc_id)
                            {
                                target_pids.push(proc_id);
                                next_parents.push(proc_id);
                            }
                        }
                        if next_parents.is_empty() {
                            break;
                        }
                        current_parents = next_parents;
                    }
                }
            }

            struct EnumCtx {
                target_pids: Vec<u32>,
                found_window: bool,
            }

            unsafe extern "system" fn enum_window_callback(hwnd: HWND, lparam: LPARAM) -> BOOL {
                let ctx = &mut *(lparam as *mut EnumCtx);
                let mut window_pid = 0u32;
                GetWindowThreadProcessId(hwnd, &mut window_pid);

                if ctx.target_pids.contains(&window_pid) {
                    ctx.found_window = true;
                    PostMessageW(hwnd, WM_CLOSE, 0, 0);
                }
                1 // Continue enumeration to close all top-level windows belonging to this process or children
            }

            let mut ctx = EnumCtx {
                target_pids,
                found_window: false,
            };

            unsafe {
                EnumWindows(Some(enum_window_callback), &mut ctx as *mut _ as LPARAM);
            }

            Ok(ctx.found_window)
        }
        #[cfg(not(windows))]
        {
            Err(RuntimeError::PlatformNotSupported(
                "WM_CLOSE message delivery is only supported on Windows".to_string(),
            ))
        }
    }

    fn terminate_process(&self, pid: u32) -> Result<(), RuntimeError> {
        let current_pid = std::process::id();
        if pid == 0 || pid == 4 || pid == current_pid || pid > 4_194_304 {
            return Err(RuntimeError::Internal(format!(
                "Refusing to terminate invalid or self/system process PID {pid}"
            )));
        }

        if let Ok(exe_path) = self.get_process_image_path(pid) {
            let lower = exe_path.to_lowercase();
            if lower.ends_with("app.exe")
                || lower.ends_with("ai-hub.exe")
                || lower.ends_with("ai-hub-desktop.exe")
                || lower.ends_with("ai-hub-installer.exe")
            {
                return Err(RuntimeError::Internal(format!(
                    "Refusing to terminate AI-Hub self-process PID {pid} ({exe_path})"
                )));
            }
        }

        #[cfg(windows)]
        {
            use windows_sys::Win32::{
                Foundation::CloseHandle,
                System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE},
            };

            let handle = unsafe { OpenProcess(PROCESS_TERMINATE, 0, pid) };
            if handle.is_null() {
                let err = unsafe { windows_sys::Win32::Foundation::GetLastError() };
                return Err(RuntimeError::ShutdownFailed(format!(
                    "Unable to open process PID {pid} with PROCESS_TERMINATE rights (Windows error {err})"
                )));
            }

            let ok = unsafe { TerminateProcess(handle, 1) };
            let err = if ok == 0 {
                unsafe { windows_sys::Win32::Foundation::GetLastError() }
            } else {
                0
            };
            unsafe { CloseHandle(handle) };

            if ok != 0 {
                Ok(())
            } else {
                Err(RuntimeError::ShutdownFailed(format!(
                    "TerminateProcess failed for PID {pid} (Windows error {err})"
                )))
            }
        }
        #[cfg(not(windows))]
        {
            Err(RuntimeError::PlatformNotSupported(
                "Process force-termination is only supported on Windows".to_string(),
            ))
        }
    }

    fn query_memory(&self) -> Result<SystemMemory, RuntimeError> {
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::SystemInformation::{
                GlobalMemoryStatusEx, MEMORYSTATUSEX,
            };

            let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
            status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;

            let ok = unsafe { GlobalMemoryStatusEx(&mut status) };
            if ok == 0 {
                return Err(RuntimeError::Internal(
                    "GlobalMemoryStatusEx call failed on Windows host".to_string(),
                ));
            }

            let total_bytes = status.ullTotalPhys;
            let available_bytes = status.ullAvailPhys;
            let used_bytes = total_bytes.saturating_sub(available_bytes);
            let used_percentage = status.dwMemoryLoad.min(100) as u8;

            let swap_total_bytes = status.ullTotalPageFile;
            let swap_free_bytes = status.ullAvailPageFile;
            let swap_used_bytes = swap_total_bytes.saturating_sub(swap_free_bytes);

            Ok(SystemMemory {
                total_bytes,
                available_bytes,
                used_bytes,
                used_percentage,
                swap_total_bytes,
                swap_free_bytes,
                swap_used_bytes,
            })
        }
        #[cfg(not(windows))]
        {
            Err(RuntimeError::PlatformNotSupported(
                "Windows memory queries are only supported on Windows".to_string(),
            ))
        }
    }

    fn scan_installed_applications(
        &self,
        providers: &[ProviderDefinition],
    ) -> Vec<ProviderDiscoveryResult> {
        let search_dirs = Self::get_well_known_directories();
        Self::scan_directories(providers, &search_dirs, &[], true)
    }

    fn find_child_process(
        &self,
        parent_pid: u32,
        candidate_names: &[String],
    ) -> Result<Option<u32>, RuntimeError> {
        if parent_pid == 0 || parent_pid > 4_194_304 {
            return Ok(None);
        }

        #[cfg(windows)]
        {
            use windows_sys::Win32::{
                Foundation::{CloseHandle, BOOL, HWND, INVALID_HANDLE_VALUE, LPARAM},
                System::Diagnostics::ToolHelp::{
                    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
                    TH32CS_SNAPPROCESS,
                },
                UI::WindowsAndMessaging::{
                    EnumWindows, GetWindowTextLengthW, GetWindowThreadProcessId, IsWindowVisible,
                },
            };

            let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
            if snapshot == INVALID_HANDLE_VALUE {
                return Err(RuntimeError::Internal(
                    "Failed to create Toolhelp32 process snapshot".to_string(),
                ));
            }

            let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
            entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;

            let mut all_procs = Vec::new();
            if unsafe { Process32FirstW(snapshot, &mut entry) } != 0 {
                loop {
                    let null_idx = entry
                        .szExeFile
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(entry.szExeFile.len());
                    let exe_name = String::from_utf16_lossy(&entry.szExeFile[..null_idx]);
                    all_procs.push((entry.th32ProcessID, entry.th32ParentProcessID, exe_name));

                    if unsafe { Process32NextW(snapshot, &mut entry) } == 0 {
                        break;
                    }
                }
            }
            unsafe { CloseHandle(snapshot) };

            // Find all descendants of parent_pid up to depth 4 (direct children first)
            let mut current_parents = vec![parent_pid];
            let mut descendants = Vec::new();

            for _depth in 0..4 {
                let mut next_parents = Vec::new();
                for &(pid, ppid, ref name) in &all_procs {
                    if current_parents.contains(&ppid)
                        && pid != 0
                        && !descendants.iter().any(|(d, _)| *d == pid)
                    {
                        descendants.push((pid, name.clone()));
                        next_parents.push(pid);
                    }
                }
                if next_parents.is_empty() {
                    break;
                }
                current_parents = next_parents;
            }

            // Check matching candidate executables
            let lower_candidates: Vec<String> =
                candidate_names.iter().map(|c| c.to_lowercase()).collect();

            let mut candidate_descendants = Vec::new();
            for (desc_pid, ref desc_name) in descendants {
                let name_lower = desc_name.to_lowercase();
                let matches_name = lower_candidates.iter().any(|c| name_lower == *c);

                if matches_name && self.is_running(desc_pid, None) {
                    candidate_descendants.push(desc_pid);
                } else if let Ok(full_path) = self.get_process_image_path(desc_pid) {
                    let full_clean = full_path
                        .strip_prefix(r"\\?\")
                        .unwrap_or(&full_path)
                        .to_lowercase();
                    let matches_path = lower_candidates.iter().any(|c| {
                        WindowsRuntime::windows_file_name(&full_clean)
                            .map(|n| n.to_lowercase() == *c)
                            .unwrap_or(false)
                    });
                    if matches_path && self.is_running(desc_pid, None) {
                        candidate_descendants.push(desc_pid);
                    }
                }
            }

            if candidate_descendants.is_empty() {
                return Ok(None);
            }

            // Exclude crashpad and helper processes
            candidate_descendants.retain(|&pid| !self.is_helper_process(pid));

            if candidate_descendants.is_empty() {
                return Ok(None);
            }

            // Check window ownership among descendants (must be visible, titled, and unowned top-level window)
            struct ChildWinCtx {
                candidate_pids: Vec<u32>,
                window_owners: Vec<u32>,
            }

            unsafe extern "system" fn enum_child_win(hwnd: HWND, lparam: LPARAM) -> BOOL {
                use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindow, GW_OWNER};
                let ctx = &mut *(lparam as *mut ChildWinCtx);
                let mut window_pid = 0u32;
                GetWindowThreadProcessId(hwnd, &mut window_pid);

                if ctx.candidate_pids.contains(&window_pid) {
                    let is_visible = IsWindowVisible(hwnd) != 0;
                    let text_len = GetWindowTextLengthW(hwnd);
                    let is_unowned = GetWindow(hwnd, GW_OWNER).is_null();
                    if is_visible && text_len > 0 && is_unowned {
                        if !ctx.window_owners.contains(&window_pid) {
                            ctx.window_owners.push(window_pid);
                        }
                    }
                }
                1
            }

            let mut win_ctx = ChildWinCtx {
                candidate_pids: candidate_descendants.clone(),
                window_owners: Vec::new(),
            };

            unsafe {
                EnumWindows(Some(enum_child_win), &mut win_ctx as *mut _ as LPARAM);
            }

            if !win_ctx.window_owners.is_empty() {
                win_ctx
                    .window_owners
                    .sort_by_key(|&p| self.get_process_creation_time(p).unwrap_or(u64::MAX));
                if let Some(&owner_pid) = win_ctx.window_owners.first() {
                    return Ok(Some(owner_pid));
                }
            }

            // Filter out descendants that are children of other candidate descendants
            let mut root_descendants = Vec::new();
            for &pid in &candidate_descendants {
                let ppid = all_procs
                    .iter()
                    .find(|(p, _, _)| *p == pid)
                    .map(|(_, pp, _)| *pp)
                    .unwrap_or(0);
                if !candidate_descendants.contains(&ppid) {
                    root_descendants.push(pid);
                }
            }

            if !root_descendants.is_empty() {
                root_descendants
                    .sort_by_key(|&p| self.get_process_creation_time(p).unwrap_or(u64::MAX));
                return Ok(Some(root_descendants[0]));
            }

            Ok(None)
        }
        #[cfg(not(windows))]
        {
            let _ = parent_pid;
            let _ = candidate_names;
            Ok(None)
        }
    }

    fn find_candidate_processes(
        &self,
        candidate_names: &[String],
    ) -> Result<Vec<u32>, RuntimeError> {
        if candidate_names.is_empty() {
            return Ok(Vec::new());
        }

        #[cfg(windows)]
        {
            use windows_sys::Win32::{
                Foundation::{CloseHandle, BOOL, HWND, INVALID_HANDLE_VALUE, LPARAM},
                System::Diagnostics::ToolHelp::{
                    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
                    TH32CS_SNAPPROCESS,
                },
                UI::WindowsAndMessaging::{
                    EnumWindows, GetWindowTextLengthW, GetWindowThreadProcessId, IsWindowVisible,
                },
            };

            let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
            if snapshot == INVALID_HANDLE_VALUE {
                return Err(RuntimeError::Internal(
                    "Failed to create Toolhelp32 process snapshot".to_string(),
                ));
            }

            let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
            entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;

            let mut all_procs = Vec::new();
            if unsafe { Process32FirstW(snapshot, &mut entry) } != 0 {
                loop {
                    let null_idx = entry
                        .szExeFile
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(entry.szExeFile.len());
                    let exe_name = String::from_utf16_lossy(&entry.szExeFile[..null_idx]);
                    all_procs.push((entry.th32ProcessID, entry.th32ParentProcessID, exe_name));

                    if unsafe { Process32NextW(snapshot, &mut entry) } == 0 {
                        break;
                    }
                }
            }
            unsafe { CloseHandle(snapshot) };

            let lower_candidates: Vec<String> =
                candidate_names.iter().map(|c| c.to_lowercase()).collect();

            // Find all matching processes
            let mut matching_pids = Vec::new();
            for &(pid, _, ref name) in &all_procs {
                let name_lower = name.to_lowercase();
                if lower_candidates.iter().any(|c| name_lower == *c) {
                    matching_pids.push(pid);
                }
            }

            if matching_pids.is_empty() {
                return Ok(Vec::new());
            }

            // Exclude helper executables
            matching_pids.retain(|&pid| !self.is_helper_process(pid));

            if matching_pids.is_empty() {
                return Ok(Vec::new());
            }

            // 1. Check window ownership: top-level visible unowned window with title
            struct WinEnumCtx {
                matching_pids: Vec<u32>,
                window_owners: Vec<u32>,
            }

            unsafe extern "system" fn enum_win_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
                use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindow, GW_OWNER};
                let ctx = &mut *(lparam as *mut WinEnumCtx);
                let mut window_pid = 0u32;
                GetWindowThreadProcessId(hwnd, &mut window_pid);

                if ctx.matching_pids.contains(&window_pid) {
                    let is_visible = IsWindowVisible(hwnd) != 0;
                    let text_len = GetWindowTextLengthW(hwnd);
                    let is_unowned = GetWindow(hwnd, GW_OWNER).is_null();
                    if is_visible && text_len > 0 && is_unowned {
                        if !ctx.window_owners.contains(&window_pid) {
                            ctx.window_owners.push(window_pid);
                        }
                    }
                }
                1
            }

            let mut win_ctx = WinEnumCtx {
                matching_pids: matching_pids.clone(),
                window_owners: Vec::new(),
            };

            unsafe {
                EnumWindows(Some(enum_win_proc), &mut win_ctx as *mut _ as LPARAM);
            }

            let mut sorted_candidates = Vec::new();
            if !win_ctx.window_owners.is_empty() {
                win_ctx
                    .window_owners
                    .sort_by_key(|&p| self.get_process_creation_time(p).unwrap_or(u64::MAX));
                for owner in win_ctx.window_owners {
                    if !sorted_candidates.contains(&owner) && self.is_running(owner, None) {
                        sorted_candidates.push(owner);
                    }
                }
            }

            // 2. Identify root candidates in the fleet (parent is not in the fleet)
            let mut root_pids = Vec::new();
            for &(pid, ppid, _) in &all_procs {
                if matching_pids.contains(&pid) && !matching_pids.contains(&ppid) {
                    if self.is_running(pid, None) && !sorted_candidates.contains(&pid) {
                        root_pids.push(pid);
                    }
                }
            }
            root_pids.sort_by_key(|&p| self.get_process_creation_time(p).unwrap_or(u64::MAX));
            for root in root_pids {
                if !sorted_candidates.contains(&root) {
                    sorted_candidates.push(root);
                }
            }

            for pid in matching_pids {
                if !sorted_candidates.contains(&pid) && self.is_running(pid, None) {
                    sorted_candidates.push(pid);
                }
            }

            Ok(sorted_candidates)
        }
        #[cfg(not(windows))]
        {
            let _ = candidate_names;
            Ok(Vec::new())
        }
    }

    fn find_main_process(&self, candidate_names: &[String]) -> Result<Option<u32>, RuntimeError> {
        let candidates = self.find_candidate_processes(candidate_names)?;
        Ok(candidates.into_iter().next())
    }

    fn find_process_fleet(
        &self,
        main_pid: u32,
        main_creation_ticks: Option<u64>,
    ) -> Result<Vec<u32>, RuntimeError> {
        if main_pid == 0 || main_pid > 4_194_304 {
            return Ok(Vec::new());
        }

        #[cfg(windows)]
        {
            use windows_sys::Win32::{
                Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
                System::Diagnostics::ToolHelp::{
                    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
                    TH32CS_SNAPPROCESS,
                },
            };

            let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
            if snapshot == INVALID_HANDLE_VALUE {
                return Err(RuntimeError::Internal(
                    "Failed to create Toolhelp32 process snapshot".to_string(),
                ));
            }

            let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
            entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;

            let mut all_procs = Vec::new();
            if unsafe { Process32FirstW(snapshot, &mut entry) } != 0 {
                loop {
                    all_procs.push((entry.th32ProcessID, entry.th32ParentProcessID));
                    if unsafe { Process32NextW(snapshot, &mut entry) } == 0 {
                        break;
                    }
                }
            }
            unsafe { CloseHandle(snapshot) };

            let current_ai_hub_pid = std::process::id();

            // Find all descendants of main_pid up to depth 6
            let mut current_parents = vec![main_pid];
            let mut descendant_pids = Vec::new();

            // Also check if main_pid has an immediate parent that is a launcher shim
            if let Some(&(_, ppid)) = all_procs.iter().find(|(pid, _)| *pid == main_pid) {
                if ppid != 0 && ppid != 4 && ppid != current_ai_hub_pid {
                    if let Ok(parent_img) = self.get_process_image_path(ppid) {
                        let clean_parent = parent_img.strip_prefix(r"\\?\").unwrap_or(&parent_img);
                        let p_name = WindowsRuntime::windows_file_name(clean_parent)
                            .map(|s| s.to_lowercase())
                            .unwrap_or_default();
                        if WindowsRuntime::is_launcher_shim_name(&p_name)
                            || clean_parent
                                .to_lowercase()
                                .contains(r"\microsoft\windowsapps\")
                        {
                            current_parents.push(ppid);
                            if !descendant_pids.contains(&ppid) {
                                descendant_pids.push(ppid);
                            }
                        }
                    }
                }
            }

            for _depth in 0..6 {
                let mut next_parents = Vec::new();
                for &(pid, ppid) in &all_procs {
                    if current_parents.contains(&ppid)
                        && pid != 0
                        && pid != 4
                        && pid != current_ai_hub_pid
                        && !descendant_pids.contains(&pid)
                        && pid != main_pid
                    {
                        descendant_pids.push(pid);
                        next_parents.push(pid);
                    }
                }
                if next_parents.is_empty() {
                    break;
                }
                current_parents = next_parents;
            }

            // Get main image directory for comparison
            let main_image_dir = self
                .get_process_image_path(main_pid)
                .ok()
                .or_else(|| self.path_cache.lock().unwrap().get(&main_pid).cloned())
                .and_then(|p| {
                    let clean = p.strip_prefix(r"\\?\").unwrap_or(&p).to_string();
                    WindowsRuntime::get_application_root_dir(Path::new(&clean))
                });

            let mut verified_fleet = Vec::new();

            for pid in descendant_pids {
                // Must be actively running in OS
                if !self.is_running(pid, None) {
                    continue;
                }

                // AI-Hub self-protection
                if pid == current_ai_hub_pid {
                    continue;
                }

                // Temporal validation: child must have been created around or after main process session
                if let (Ok(child_ticks), Some(parent_ticks)) =
                    (self.get_process_creation_time(pid), main_creation_ticks)
                {
                    // Allow 60 seconds grace for helper processes or launcher shims initialized before main window
                    if child_ticks < parent_ticks.saturating_sub(600_000_000) {
                        continue;
                    }
                }

                // Image validation
                if let Ok(child_img) = self.get_process_image_path(pid) {
                    let clean_child = child_img.strip_prefix(r"\\?\").unwrap_or(&child_img);
                    let child_path = Path::new(clean_child);
                    let child_file_name = WindowsRuntime::windows_file_name(clean_child)
                        .map(|s| s.to_lowercase())
                        .unwrap_or_default();

                    // Check if AI-Hub or Windows system binary or bootstrap shim
                    if child_file_name == "app.exe"
                        || child_file_name == "ai-hub.exe"
                        || child_file_name == "ai-hub-desktop.exe"
                        || child_file_name == "ai-hub-installer.exe"
                        || child_file_name == "explorer.exe"
                        || child_file_name == "services.exe"
                        || child_file_name == "svchost.exe"
                        || child_file_name == "csrss.exe"
                        || child_file_name == "wininit.exe"
                        || child_file_name == "smss.exe"
                        || WindowsRuntime::is_launcher_shim_name(&child_file_name)
                    {
                        continue;
                    }

                    let mut is_fleet_member = false;

                    if let Some(ref main_dir) = main_image_dir {
                        if WindowsRuntime::is_path_in_directory(child_path, main_dir) {
                            is_fleet_member = true;
                        }
                    }

                    if !is_fleet_member {
                        if let Ok(cmdline) = self.get_process_command_line(pid) {
                            let cmd_lower = cmdline.to_lowercase();
                            if cmd_lower.contains("--type=")
                                || cmd_lower.contains("--crashpad")
                                || cmd_lower.contains("--gpu-preferences")
                            {
                                is_fleet_member = true;
                            }
                        }
                    }

                    if !is_fleet_member {
                        if child_file_name.contains("crashpad")
                            || child_file_name.contains("helper")
                            || child_file_name == "crashpad_handler.exe"
                            || child_file_name == "chrome_crashpad_handler.exe"
                        {
                            is_fleet_member = true;
                        }
                    }

                    if is_fleet_member && !verified_fleet.contains(&pid) {
                        verified_fleet.push(pid);
                    }
                }
            }

            // Independent companion process discovery (directory-rooted in application installation directory)
            if let Some(ref main_dir) = main_image_dir {
                for &(pid, _ppid) in &all_procs {
                    if pid == 0
                        || pid == 4
                        || pid == main_pid
                        || pid == current_ai_hub_pid
                        || verified_fleet.contains(&pid)
                    {
                        continue;
                    }

                    if !self.is_running(pid, None) {
                        continue;
                    }

                    if let Ok(proc_img) = self.get_process_image_path(pid) {
                        let clean = proc_img.strip_prefix(r"\\?\").unwrap_or(&proc_img);
                        let p = Path::new(clean);
                        let file_name = WindowsRuntime::windows_file_name(clean)
                            .map(|s| s.to_lowercase())
                            .unwrap_or_default();

                        if file_name == "app.exe"
                            || file_name == "ai-hub.exe"
                            || file_name == "ai-hub-desktop.exe"
                            || file_name == "ai-hub-installer.exe"
                            || file_name == "explorer.exe"
                            || file_name == "services.exe"
                            || file_name == "svchost.exe"
                            || file_name == "csrss.exe"
                            || file_name == "wininit.exe"
                            || file_name == "smss.exe"
                            || WindowsRuntime::is_launcher_shim_name(&file_name)
                        {
                            continue;
                        }

                        if WindowsRuntime::is_path_in_directory(p, main_dir) {
                            let valid_session = if let (Some(parent_ticks), Ok(proc_ticks)) =
                                (main_creation_ticks, self.get_process_creation_time(pid))
                            {
                                if proc_ticks >= parent_ticks {
                                    true
                                } else {
                                    // Sibling processes (GPU, renderers, utility) or launcher processes may start slightly before main_pid
                                    parent_ticks.saturating_sub(proc_ticks) < 600_000_000
                                }
                            } else {
                                true
                            };

                            if valid_session {
                                verified_fleet.push(pid);
                            }
                        }
                    }
                }
            }

            // Check if main process is Kimi (by image path or directory)
            let is_kimi = main_image_dir
                .as_ref()
                .map(|d| d.to_string_lossy().to_lowercase().contains("kimi"))
                .unwrap_or(false)
                || self
                    .get_process_image_path(main_pid)
                    .map(|p| p.to_lowercase().contains("kimi"))
                    .unwrap_or(false);
            if is_kimi {
                if let Some(daemon_pid) = WindowsRuntime::discover_kimi_webbridge_daemon(
                    self,
                    main_pid,
                    main_creation_ticks,
                ) {
                    if !verified_fleet.contains(&daemon_pid) {
                        verified_fleet.push(daemon_pid);
                    }
                }
            }

            Ok(verified_fleet)
        }
        #[cfg(not(windows))]
        {
            let _ = main_pid;
            let _ = main_creation_ticks;
            Ok(Vec::new())
        }
    }

    fn is_window_visible(&self, pid: u32) -> bool {
        if pid == 0 || pid > 4_194_304 {
            return false;
        }

        #[cfg(windows)]
        {
            use windows_sys::Win32::{
                Foundation::{BOOL, HWND, LPARAM},
                UI::WindowsAndMessaging::{
                    EnumWindows, GetWindow, GetWindowTextLengthW, GetWindowThreadProcessId,
                    IsWindowVisible, GW_OWNER,
                },
            };

            struct WinCheckCtx {
                target_pid: u32,
                has_visible: bool,
            }

            unsafe extern "system" fn enum_check_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
                let ctx = &mut *(lparam as *mut WinCheckCtx);
                let mut window_pid = 0u32;
                GetWindowThreadProcessId(hwnd, &mut window_pid);

                if window_pid == ctx.target_pid {
                    let is_vis = IsWindowVisible(hwnd) != 0;
                    let text_len = GetWindowTextLengthW(hwnd);
                    let is_unowned = GetWindow(hwnd, GW_OWNER).is_null();
                    if is_vis && text_len > 0 && is_unowned {
                        ctx.has_visible = true;
                        return 0;
                    }
                }
                1
            }

            let mut ctx = WinCheckCtx {
                target_pid: pid,
                has_visible: false,
            };

            unsafe {
                EnumWindows(Some(enum_check_proc), &mut ctx as *mut _ as LPARAM);
            }

            ctx.has_visible
        }
        #[cfg(not(windows))]
        {
            let _ = pid;
            false
        }
    }
}

pub struct WindowsRuntime {
    launcher: Arc<dyn WindowsProcessLauncher>,
}

impl WindowsRuntime {
    pub fn new() -> Self {
        Self {
            launcher: Arc::new(OsWindowsLauncher::new()),
        }
    }

    pub fn with_launcher(launcher: Arc<dyn WindowsProcessLauncher>) -> Self {
        Self { launcher }
    }

    fn is_unc_verbatim_prefix(path: &str) -> bool {
        path.len() >= 8
            && path.as_bytes()[..4] == *b"\\\\?\\"
            && path.as_bytes()[4..7].eq_ignore_ascii_case(b"UNC")
            && (path.as_bytes()[7] == b'\\' || path.as_bytes()[7] == b'/')
    }

    /// Normalizes Windows extended-length prefixes (`\\?\C:\...` -> `C:\...`,
    /// `\\?\UNC\server\share\...` -> `\\server\share\...`).
    pub(crate) fn strip_windows_extended_prefix(path: &str) -> Cow<'_, str> {
        if Self::is_unc_verbatim_prefix(path) {
            Cow::Owned(format!(r"\\{}", &path[8..]))
        } else if let Some(stripped) = path.strip_prefix(r"\\?\") {
            Cow::Borrowed(stripped)
        } else {
            Cow::Borrowed(path)
        }
    }

    /// Extracts the final path component (file or directory name) from a Windows or POSIX path string,
    /// handling both `\` and `/` separators as well as `\\?\` and `\\?\UNC\` prefixes on all platforms.
    pub(crate) fn windows_file_name(path: &str) -> Option<&str> {
        let trimmed = path.trim_end_matches(['\\', '/']);
        if Self::is_unc_verbatim_prefix(trimmed) {
            let rest = &trimmed[8..];
            let first_sep = rest.find(['\\', '/'])?;
            let after_server = &rest[first_sep + 1..];
            let last_rel_sep = after_server.rfind(['\\', '/'])?;
            let segment = &after_server[last_rel_sep + 1..];
            return if segment.is_empty() {
                None
            } else {
                Some(segment)
            };
        }

        let clean = trimmed.strip_prefix(r"\\?\").unwrap_or(trimmed);
        if let Some(rest) = clean.strip_prefix(r"\\") {
            let first_sep = rest.find(['\\', '/'])?;
            let after_server = &rest[first_sep + 1..];
            let last_rel_sep = after_server.rfind(['\\', '/'])?;
            let segment = &after_server[last_rel_sep + 1..];
            return if segment.is_empty() {
                None
            } else {
                Some(segment)
            };
        }

        if clean.is_empty() {
            return None;
        }
        if clean.len() == 2
            && clean.as_bytes()[0].is_ascii_alphabetic()
            && clean.as_bytes()[1] == b':'
        {
            return None;
        }
        let segment = match clean.rfind(['\\', '/']) {
            Some(idx) => &clean[idx + 1..],
            None => {
                if clean.len() > 2
                    && clean.as_bytes()[0].is_ascii_alphabetic()
                    && clean.as_bytes()[1] == b':'
                {
                    &clean[2..]
                } else {
                    clean
                }
            }
        };
        if segment.is_empty() {
            None
        } else {
            Some(segment)
        }
    }

    /// Extracts the parent directory slice from a Windows or POSIX path string,
    /// handling both `\` and `/` separators as well as `\\?\` and `\\?\UNC\` prefixes on all platforms.
    pub(crate) fn windows_parent(path: &str) -> Option<&str> {
        let trimmed = path.trim_end_matches(['\\', '/']);
        if Self::is_unc_verbatim_prefix(trimmed) {
            let rest = &trimmed[8..];
            let first_sep = rest.find(['\\', '/'])?;
            let after_server = &rest[first_sep + 1..];
            let last_rel_sep = after_server.rfind(['\\', '/'])?;
            return Some(&trimmed[..8 + first_sep + 1 + last_rel_sep]);
        }

        let clean = trimmed.strip_prefix(r"\\?\").unwrap_or(trimmed);
        if let Some(rest) = clean.strip_prefix(r"\\") {
            let first_sep = rest.find(['\\', '/'])?;
            let after_server = &rest[first_sep + 1..];
            let last_rel_sep = after_server.rfind(['\\', '/'])?;
            return Some(&clean[..2 + first_sep + 1 + last_rel_sep]);
        }

        if clean.is_empty() {
            return None;
        }
        if clean.len() == 2
            && clean.as_bytes()[0].is_ascii_alphabetic()
            && clean.as_bytes()[1] == b':'
        {
            return None;
        }
        match clean.rfind(['\\', '/']) {
            Some(0) => Some(&clean[..1]),
            Some(idx) => {
                if idx == 2
                    && clean.as_bytes()[0].is_ascii_alphabetic()
                    && clean.as_bytes()[1] == b':'
                {
                    Some(&clean[..3])
                } else {
                    Some(&clean[..idx])
                }
            }
            None => None,
        }
    }

    pub fn is_shared_system_dir(dir: &Path) -> bool {
        let dir_str = dir.to_string_lossy().to_lowercase();
        let clean = Self::strip_windows_extended_prefix(&dir_str).replace('/', "\\");
        let trimmed = clean.trim_end_matches('\\');

        if trimmed.is_empty() || (trimmed.len() <= 2 && trimmed.ends_with(':')) {
            return true;
        }

        if let Some(unc_rest) = trimmed.strip_prefix(r"\\") {
            if unc_rest.matches('\\').count() <= 1 {
                return true;
            }
        }

        trimmed.ends_with(r"\program files")
            || trimmed.ends_with(r"\program files (x86)")
            || trimmed.ends_with(r"\windows")
            || trimmed.ends_with(r"\windows\system32")
            || trimmed.ends_with(r"\users")
            || trimmed.ends_with(r"\appdata")
            || trimmed.ends_with(r"\appdata\local")
            || trimmed.ends_with(r"\appdata\roaming")
            || trimmed.ends_with(r"\appdata\locallow")
            || trimmed.ends_with(r"\programdata")
            || trimmed.ends_with(r"\microsoft\windowsapps")
            || trimmed.ends_with(r"\windowsapps")
    }

    pub fn get_application_root_dir(exe_path: &Path) -> Option<PathBuf> {
        let clean = exe_path.to_string_lossy();
        let clean_str: Cow<'_, str> = if Self::is_unc_verbatim_prefix(&clean) {
            Cow::Borrowed(clean.as_ref())
        } else {
            Cow::Borrowed(clean.strip_prefix(r"\\?\").unwrap_or(&clean))
        };
        let parent = Self::windows_parent(&clean_str)?;

        if Self::is_shared_system_dir(Path::new(parent)) {
            return None;
        }

        if let Some(folder_name) = Self::windows_file_name(parent) {
            let lower = folder_name.to_lowercase();
            if lower.starts_with("app-")
                || lower.starts_with("app_")
                || lower == "bin"
                || lower == "current"
                || lower == "resources"
                || lower == "app"
            {
                if let Some(grandparent) = Self::windows_parent(parent) {
                    if !Self::is_shared_system_dir(Path::new(grandparent)) {
                        return Some(PathBuf::from(grandparent));
                    }
                }
            }
        }
        Some(PathBuf::from(parent))
    }

    pub fn is_path_matching_provider(path: &Path, provider: &ProviderDefinition) -> bool {
        let path_str = path.to_string_lossy().to_lowercase();
        let clean = Self::strip_windows_extended_prefix(&path_str).replace('/', "\\");
        let parent = Self::windows_parent(&clean)
            .map(|p| p.to_lowercase())
            .unwrap_or_default();

        let id_str = provider.id.as_str().to_lowercase();
        let name_str = provider.name.to_lowercase();

        if parent.contains(&id_str) || parent.contains(&name_str) {
            return true;
        }

        for key in &provider.candidate_windows_registry_keys {
            if parent.contains(&key.to_lowercase()) {
                return true;
            }
        }

        match provider.id {
            ProviderId::Gemini => parent.contains("google") || parent.contains("gemini"),
            ProviderId::Claude => parent.contains("anthropic") || parent.contains("claude"),
            ProviderId::ChatGPT => parent.contains("openai") || parent.contains("chatgpt"),
            ProviderId::Grok => {
                parent.contains("xai") || parent.contains("x-ai") || parent.contains("grok")
            }
            ProviderId::Kimi => parent.contains("moonshot") || parent.contains("kimi"),
            ProviderId::Perplexity => parent.contains("perplexity"),
        }
    }

    pub fn is_path_in_directory(path: &Path, dir: &Path) -> bool {
        let path_str = path.to_string_lossy().to_lowercase();
        let clean_path = Self::strip_windows_extended_prefix(&path_str).replace('/', "\\");
        let dir_str = dir.to_string_lossy().to_lowercase();
        let mut clean_dir = Self::strip_windows_extended_prefix(&dir_str).replace('/', "\\");
        if !clean_dir.ends_with('\\') {
            clean_dir.push('\\');
        }
        clean_path.starts_with(&clean_dir)
    }

    pub fn is_launcher_shim_name(name: &str) -> bool {
        let clean = name
            .strip_suffix(".exe")
            .or_else(|| name.strip_suffix(".EXE"))
            .unwrap_or(name);
        clean.eq_ignore_ascii_case("setup")
            || clean.eq_ignore_ascii_case("installer")
            || clean.eq_ignore_ascii_case("bootstrapper")
            || clean.eq_ignore_ascii_case("update")
            || clean.eq_ignore_ascii_case("claude-desktop-msstore")
            || clean.eq_ignore_ascii_case("chatgpt-classic")
    }

    /// Discover and validate the external Kimi webbridge daemon from %USERPROFILE%\.kimi-webbridge\daemon.pid.
    /// Strictly validates PID file format, process existence, canonical executable path,
    /// expected identity, and creation time against the managed Kimi session.
    pub fn discover_kimi_webbridge_daemon(
        launcher: &dyn WindowsProcessLauncher,
        main_pid: u32,
        main_creation_ticks: Option<u64>,
    ) -> Option<u32> {
        Self::discover_kimi_webbridge_daemon_from_path(
            launcher,
            main_pid,
            main_creation_ticks,
            None,
        )
    }

    pub fn discover_kimi_webbridge_daemon_from_path(
        launcher: &dyn WindowsProcessLauncher,
        _main_pid: u32,
        main_creation_ticks: Option<u64>,
        pid_file_override: Option<&Path>,
    ) -> Option<u32> {
        let pid_path = match pid_file_override {
            Some(p) => p.to_path_buf(),
            None => std::env::var_os("USERPROFILE")
                .or_else(|| std::env::var_os("HOME"))
                .map(|h| PathBuf::from(h).join(".kimi-webbridge").join("daemon.pid"))?,
        };

        if !pid_path.is_file() {
            return None;
        }

        let content = std::fs::read_to_string(&pid_path).ok()?;
        if content.len() > 32 {
            return None;
        }

        let daemon_pid = content.trim().parse::<u32>().ok()?;
        let current_ai_hub_pid = std::process::id();
        if daemon_pid == 0
            || daemon_pid == 4
            || daemon_pid == current_ai_hub_pid
            || daemon_pid > 4_194_304
        {
            return None;
        }

        // Must be actively running in OS
        if !launcher.is_running(daemon_pid, None) {
            return None;
        }

        // Canonical executable path and identity validation
        let img_path = launcher.get_process_image_path(daemon_pid).ok()?;
        let clean_img = img_path.strip_prefix(r"\\?\").unwrap_or(&img_path);
        let file_name = Self::windows_file_name(clean_img)
            .map(|f| f.to_lowercase())
            .unwrap_or_default();
        if file_name != "kimi-webbridge.exe" {
            return None;
        }

        let lower_path = clean_img.to_lowercase();
        if !lower_path.contains(".kimi-webbridge") {
            return None;
        }

        // Temporal validation: daemon must have been created at or after main process
        // A stale PID file or pre-existing daemon started before Kimi must NEVER authorize termination.
        let parent_ticks = main_creation_ticks?;
        let daemon_ticks = launcher.get_process_creation_time(daemon_pid).ok()?;
        if daemon_ticks < parent_ticks {
            return None;
        }

        Some(daemon_pid)
    }

    pub fn main_candidates_for_provider(id: ProviderId) -> Vec<String> {
        match id {
            ProviderId::ChatGPT => vec![
                "ChatGPT.exe".to_string(),
                "chatgpt.exe".to_string(),
                "ChatGPT Classic.exe".to_string(),
                "chatgpt-classic.exe".to_string(),
            ],
            ProviderId::Gemini => vec![
                "Gemini.exe".to_string(),
                "gemini.exe".to_string(),
                "gemini-desktop.exe".to_string(),
                "GeminiAppLauncher.exe".to_string(),
            ],
            ProviderId::Claude => vec![
                "Claude.exe".to_string(),
                "claude.exe".to_string(),
                "claude-desktop-msstore.exe".to_string(),
            ],
            ProviderId::Grok => vec![
                "Grok.exe".to_string(),
                "grok.exe".to_string(),
                "grok-desktop.exe".to_string(),
            ],
            ProviderId::Perplexity => {
                vec![
                    "Perplexity.exe".to_string(),
                    "perplexity.exe".to_string(),
                    "comet.exe".to_string(),
                ]
            }
            ProviderId::Kimi => vec![
                "kimi.exe".to_string(),
                "Kimi.exe".to_string(),
                "kimi-desktop.exe".to_string(),
            ],
        }
    }

    pub fn candidates_for_provider(id: ProviderId) -> Vec<String> {
        match id {
            ProviderId::ChatGPT => vec![
                "ChatGPT.exe".to_string(),
                "chatgpt.exe".to_string(),
                "ChatGPT Classic.exe".to_string(),
                "chatgpt-classic.exe".to_string(),
            ],
            ProviderId::Gemini => vec![
                "Gemini.exe".to_string(),
                "gemini.exe".to_string(),
                "gemini-desktop.exe".to_string(),
                "GeminiAppLauncher.exe".to_string(),
            ],
            ProviderId::Claude => vec![
                "Claude.exe".to_string(),
                "claude.exe".to_string(),
                "claude-desktop-msstore.exe".to_string(),
            ],
            ProviderId::Grok => vec![
                "Grok.exe".to_string(),
                "grok.exe".to_string(),
                "grok-desktop.exe".to_string(),
            ],
            ProviderId::Perplexity => {
                vec![
                    "Perplexity.exe".to_string(),
                    "perplexity.exe".to_string(),
                    "comet.exe".to_string(),
                ]
            }
            ProviderId::Kimi => vec![
                "kimi.exe".to_string(),
                "Kimi.exe".to_string(),
                "kimi-desktop.exe".to_string(),
            ],
        }
    }

    pub fn is_known_delegating_launcher(provider_id: ProviderId, exe_path: &Path) -> bool {
        let exe_str = exe_path.to_string_lossy();
        let file_name = Self::windows_file_name(&exe_str)
            .map(|s| s.to_lowercase())
            .unwrap_or_default();
        match provider_id {
            ProviderId::Gemini => file_name == "geminiapplauncher.exe",
            // Executables for ChatGPT, Claude, Kimi, Grok, and Perplexity directly spawn
            // the persistent main GUI process and are not delegating launchers.
            _ => false,
        }
    }
}

impl Default for WindowsRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for WindowsRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WindowsRuntime")
            .field("launcher", &self.launcher)
            .finish()
    }
}

impl RuntimePlatform for WindowsRuntime {
    fn name(&self) -> &'static str {
        "windows"
    }

    fn discover_all_applications(
        &self,
        providers: &[ProviderDefinition],
    ) -> Result<DiscoverySnapshot, RuntimeError> {
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);

        let results = self.launcher.scan_installed_applications(providers);
        let total = results
            .iter()
            .filter(|r| r.status == DiscoveryStatus::Confirmed)
            .count();

        Ok(DiscoverySnapshot {
            is_snap_available: false,
            scanned_at_ms: now_ms,
            total_packages_scanned: total,
            results,
            diagnostics: Some(
                "Native Windows application discovery (Registry + Filesystem)".to_string(),
            ),
            platform: Some("windows".to_string()),
        })
    }

    fn detect_application(
        &self,
        provider: &ProviderDefinition,
    ) -> Result<Option<InstalledApplication>, RuntimeError> {
        let results = self
            .launcher
            .scan_installed_applications(std::slice::from_ref(provider));

        if let Some(res) = results.into_iter().next() {
            if res.status == DiscoveryStatus::Confirmed {
                if let Some(exe_path) = res.executable_path {
                    return Ok(Some(InstalledApplication {
                        provider_id: provider.id,
                        display_name: provider.name.clone(),
                        version: res.version,
                        launch_type: LaunchType::WindowsApp,
                        executable_path: exe_path,
                        launch_args: Vec::new(),
                        icon_path: None,
                        package_id: res.matched_package,
                    }));
                }
            } else if res.status == DiscoveryStatus::Ambiguous {
                return Err(RuntimeError::AmbiguousMatch(format!(
                    "Ambiguous Windows application match for {}: {:?}",
                    provider.name, res.matched_package
                )));
            }
        }

        Ok(None)
    }

    fn launch_application(&self, app: &InstalledApplication) -> Result<LaunchResult, RuntimeError> {
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);

        // Security check: executable path must be absolute and cannot contain shell metacharacters
        let exe_path = Path::new(&app.executable_path);
        if !exe_path.is_absolute() {
            return Err(RuntimeError::InvalidLaunchTarget(format!(
                "Windows executable path must be absolute: {}",
                app.executable_path
            )));
        }

        if app.executable_path.contains(';')
            || app.executable_path.contains('|')
            || app.executable_path.contains('&')
            || app.executable_path.contains('`')
            || app.executable_path.contains('^')
        {
            return Err(RuntimeError::InvalidLaunchTarget(format!(
                "Windows executable path contains invalid metacharacters: {}",
                app.executable_path
            )));
        }

        if !exe_path.is_file() {
            return Err(RuntimeError::LaunchFailed(format!(
                "Target Windows executable not found on filesystem: {}",
                app.executable_path
            )));
        }

        // Spawn child process through launcher
        let pid = self
            .launcher
            .spawn(&app.executable_path, &app.launch_args)?;

        // Capture process creation ticks for PID reuse protection
        let creation_ticks = self.launcher.get_process_creation_time(pid).ok();

        let proc_name = Self::windows_file_name(&app.executable_path)
            .map(|s| s.to_string())
            .unwrap_or_else(|| app.executable_path.clone());

        let mut final_pid = pid;
        let mut final_ticks = creation_ticks;
        let mut final_exe_path = Some(app.executable_path.clone());
        let mut final_proc_name = proc_name.clone();

        let is_delegating = Self::is_known_delegating_launcher(app.provider_id, exe_path);
        let candidate_names = Self::main_candidates_for_provider(app.provider_id);

        if !is_delegating {
            // Check if a persistent main process was ALREADY running prior to this launch
            // (Fix C: Claude secondary single-instance activation / already running instance)
            let mut existing_prior_main = None;
            if let Ok(Some(existing_pid)) = self.launcher.find_main_process(&candidate_names) {
                if existing_pid != pid && self.launcher.is_running(existing_pid, None) {
                    let is_prior = if let (Ok(existing_ticks), Some(parent_ticks)) = (
                        self.launcher.get_process_creation_time(existing_pid),
                        creation_ticks,
                    ) {
                        existing_ticks <= parent_ticks
                    } else {
                        // If creation ticks could not be queried for the newly spawned PID (e.g. transient launch exit),
                        // existing_pid was already running prior to launch and is distinct from the spawned PID
                        true
                    };

                    if is_prior && !self.launcher.is_helper_process(existing_pid) {
                        existing_prior_main = Some(existing_pid);
                    }
                }
            }

            if let Some(existing_pid) = existing_prior_main {
                // When an existing main process was already running prior to launch, the newly spawned
                // process is a secondary invocation to activate the single-instance application.
                // Adopt the persistent existing main process rather than the transient secondary PID.
                final_pid = existing_pid;
                final_ticks = self.launcher.get_process_creation_time(existing_pid).ok();
                if let Ok(img) = self.launcher.get_process_image_path(existing_pid) {
                    let clean = img.strip_prefix(r"\\?\").unwrap_or(&img).to_string();
                    final_proc_name = Self::windows_file_name(&clean)
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| clean.clone());
                    final_exe_path = Some(clean);
                }
            } else {
                // Fix A: When spawn() returns a valid process identity that corresponds to the
                // actual persistent application, preserve it instead of searching for an arbitrary child.
                // Brief stabilization wait to ensure process did not immediately exit (e.g. secondary single-instance launch or launcher shim)
                std::thread::sleep(Duration::from_millis(150));

                if self.launcher.is_running(pid, creation_ticks)
                    && !Self::is_launcher_shim_name(&proc_name)
                {
                    // Persistent application process confirmed alive and tracked directly.
                    // Do not search for or adopt child helper processes.
                    final_pid = pid;
                    if let Ok(img) = self.launcher.get_process_image_path(pid) {
                        let clean = img.strip_prefix(r"\\?\").unwrap_or(&img).to_string();
                        final_proc_name = Self::windows_file_name(&clean)
                            .map(|s| s.to_string())
                            .unwrap_or_else(|| clean.clone());
                        final_exe_path = Some(clean);
                    }
                } else {
                    // If the spawned process exited quickly or was a launcher shim:
                    // Check if it delegated to a child process or persistent main process
                    let start_wait = Instant::now();
                    let max_child_wait = Duration::from_millis(3000);
                    let mut invalid_child = None;

                    while start_wait.elapsed() < max_child_wait {
                        if let Ok(Some(child_pid)) =
                            self.launcher.find_child_process(pid, &candidate_names)
                        {
                            if let Ok(child_ticks) =
                                self.launcher.get_process_creation_time(child_pid)
                            {
                                // Launch-time association: child must have been created around or after parent
                                let valid_association = if let Some(parent_ticks) = creation_ticks {
                                    child_ticks >= parent_ticks
                                } else {
                                    true
                                };

                                if valid_association {
                                    if let Ok(img) = self.launcher.get_process_image_path(child_pid)
                                    {
                                        let clean =
                                            img.strip_prefix(r"\\?\").unwrap_or(&img).to_string();
                                        let child_name = Self::windows_file_name(&clean)
                                            .map(|s| s.to_string())
                                            .unwrap_or_else(|| clean.clone());
                                        if !Self::is_launcher_shim_name(&child_name) {
                                            final_pid = child_pid;
                                            final_ticks = Some(child_ticks);
                                            final_proc_name = child_name;
                                            final_exe_path = Some(clean);
                                            break;
                                        }
                                    }
                                } else {
                                    invalid_child = Some(child_pid);
                                }
                            }
                        }

                        if let Ok(Some(existing_pid)) =
                            self.launcher.find_main_process(&candidate_names)
                        {
                            if Some(existing_pid) != invalid_child
                                && self.launcher.is_running(existing_pid, None)
                                && !self.launcher.is_helper_process(existing_pid)
                            {
                                if let Ok(img) = self.launcher.get_process_image_path(existing_pid)
                                {
                                    let clean =
                                        img.strip_prefix(r"\\?\").unwrap_or(&img).to_string();
                                    let m_name = Self::windows_file_name(&clean)
                                        .map(|s| s.to_string())
                                        .unwrap_or_else(|| clean.clone());
                                    if !Self::is_launcher_shim_name(&m_name) {
                                        final_pid = existing_pid;
                                        final_ticks = self
                                            .launcher
                                            .get_process_creation_time(existing_pid)
                                            .ok();
                                        final_proc_name = m_name;
                                        final_exe_path = Some(clean);
                                        break;
                                    }
                                }
                            }
                        }

                        std::thread::sleep(Duration::from_millis(50));
                    }
                }
            }
        } else {
            // Genuinely delegating launcher: poll for child process or newly spawned persistent main process
            let start = Instant::now();
            let max_wait = Duration::from_millis(4000);
            let poll_interval = Duration::from_millis(50);
            let mut resolved_main = false;

            while start.elapsed() <= max_wait {
                // 1. Try finding descendant child matching persistent main candidates
                if let Ok(Some(child_pid)) = self.launcher.find_child_process(pid, &candidate_names)
                {
                    if let Ok(child_ticks) = self.launcher.get_process_creation_time(child_pid) {
                        // Launch-time association check: child must be created around or after parent
                        let valid_association = if let Some(parent_ticks) = creation_ticks {
                            child_ticks >= parent_ticks.saturating_sub(600_000_000)
                        } else {
                            true
                        };

                        if valid_association && !self.launcher.is_helper_process(child_pid) {
                            if let Ok(img) = self.launcher.get_process_image_path(child_pid) {
                                let clean = img.strip_prefix(r"\\?\").unwrap_or(&img).to_string();
                                let child_name = Self::windows_file_name(&clean)
                                    .map(|s| s.to_string())
                                    .unwrap_or_else(|| clean.clone());
                                if !Self::is_launcher_shim_name(&child_name) {
                                    final_pid = child_pid;
                                    final_ticks = Some(child_ticks);
                                    final_proc_name = child_name;
                                    final_exe_path = Some(clean);
                                    resolved_main = true;
                                    break;
                                }
                            }
                        }
                    }
                }

                // 2. Try finding detached persistent main process created at or after the launcher
                if !resolved_main {
                    if let Ok(Some(main_pid)) = self.launcher.find_main_process(&candidate_names) {
                        if main_pid != pid
                            && self.launcher.is_running(main_pid, None)
                            && !self.launcher.is_helper_process(main_pid)
                        {
                            if let Ok(main_ticks) =
                                self.launcher.get_process_creation_time(main_pid)
                            {
                                let valid_association = if let Some(parent_ticks) = creation_ticks {
                                    main_ticks >= parent_ticks.saturating_sub(600_000_000)
                                } else {
                                    true
                                };

                                if valid_association {
                                    if let Ok(img) = self.launcher.get_process_image_path(main_pid)
                                    {
                                        let clean =
                                            img.strip_prefix(r"\\?\").unwrap_or(&img).to_string();
                                        let m_name = Self::windows_file_name(&clean)
                                            .map(|s| s.to_string())
                                            .unwrap_or_else(|| clean.clone());
                                        if !Self::is_launcher_shim_name(&m_name) {
                                            final_pid = main_pid;
                                            final_ticks = Some(main_ticks);
                                            final_proc_name = m_name;
                                            final_exe_path = Some(clean);
                                            resolved_main = true;
                                            break;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                std::thread::sleep(poll_interval);
            }

            if !resolved_main {
                if self.launcher.is_running(pid, creation_ticks)
                    && !Self::is_launcher_shim_name(&proc_name)
                {
                    final_pid = pid;
                    final_ticks = creation_ticks;
                    final_proc_name = proc_name;
                    final_exe_path = Some(app.executable_path.clone());
                } else {
                    final_pid = 0;
                }
            }
        }

        let is_alive = final_pid != 0
            && !Self::is_launcher_shim_name(&final_proc_name)
            && self.launcher.is_running(final_pid, final_ticks);
        let (status, proc_identity, details) = if is_alive {
            (
                LaunchStatus::Running,
                Some(ProcessIdentity {
                    pid: final_pid,
                    process_name: final_proc_name,
                    start_time_ms: Some(now_ms),
                    start_time_ticks: final_ticks,
                    executable_path: final_exe_path,
                    ownership: ProcessOwnership::StartedByAIHub,
                }),
                Some(format!(
                    "Windows application successfully launched with PID {final_pid}"
                )),
            )
        } else {
            (
                LaunchStatus::LaunchRequested,
                None,
                Some(
                    "Windows application launched but main process could not be resolved confidently"
                        .to_string(),
                ),
            )
        };

        Ok(LaunchResult {
            provider_id: app.provider_id,
            status,
            process: proc_identity,
            details,
            launched_at_ms: now_ms,
        })
    }

    fn is_process_running(&self, process: &ProcessIdentity) -> Result<bool, RuntimeError> {
        if process.pid == 0 {
            return Ok(false);
        }
        let running = self
            .launcher
            .is_running(process.pid, process.start_time_ticks);
        if !running {
            return Ok(false);
        }
        // If the process appears running in the OS, verify metadata accessibility
        if self.launcher.get_process_image_path(process.pid).is_err() {
            // Process image is inaccessible (e.g. process currently exiting / in teardown rundown)
            return Ok(false);
        }
        Ok(true)
    }

    fn validate_process(
        &self,
        process: &ProcessIdentity,
        provider: &ProviderDefinition,
    ) -> Result<bool, RuntimeError> {
        // Step 1: Check if the PID is currently running in the OS at all
        if !self.launcher.is_running(process.pid, None) {
            return Ok(false);
        }

        // Step 2: Validate creation ticks match to detect PID reuse
        if let Some(recorded_ticks) = process.start_time_ticks {
            if let Ok(current_ticks) = self.launcher.get_process_creation_time(process.pid) {
                if current_ticks != recorded_ticks {
                    return Err(RuntimeError::ProcessVerificationFailed(format!(
                        "Process PID {} creation time mismatch: PID reuse detected (recorded: {}, current: {})",
                        process.pid, recorded_ticks, current_ticks
                    )));
                }
            }
        }

        // Step 3: Reject helper processes (renderer, GPU, crashpad, utility)
        if self.launcher.is_helper_process(process.pid) {
            return Err(RuntimeError::ProcessVerificationFailed(format!(
                "Process PID {} is a helper process (renderer, GPU, crashpad, or utility), not the main application for {}",
                process.pid,
                provider.id.as_str()
            )));
        }

        // Validate image path matches provider definition
        let raw_image_path = self
            .launcher
            .get_process_image_path(process.pid)
            .map_err(|e| {
                RuntimeError::ProcessVerificationFailed(format!(
                    "Failed to access process image path for PID {}: {}",
                    process.pid, e
                ))
            })?;
        let image_path_cow = Self::strip_windows_extended_prefix(&raw_image_path);
        let image_path = image_path_cow.as_ref();
        let img_p = Path::new(image_path);
        let img_file_name = Self::windows_file_name(image_path).map(|s| s.to_lowercase());

        // Check if image is a transient bootstrap shim (never valid as persistent application)
        if let Some(name) = &img_file_name {
            if Self::is_launcher_shim_name(name) {
                return Err(RuntimeError::ProcessVerificationFailed(format!(
                    "Process PID {} is a transient bootstrap shim ({}), not the persistent main application for {}",
                    process.pid,
                    name,
                    provider.id.as_str()
                )));
            }
        }

        let mut matched = false;

        // Check against recorded executable path
        if let Some(rec) = &process.executable_path {
            let rec_clean_cow = Self::strip_windows_extended_prefix(rec);
            let rec_clean = rec_clean_cow.as_ref();
            let is_shim = Self::windows_file_name(rec_clean)
                .map(Self::is_launcher_shim_name)
                .unwrap_or(false);
            if !is_shim {
                if image_path.eq_ignore_ascii_case(rec_clean) {
                    matched = true;
                } else if let Some(rec_root) = Self::get_application_root_dir(Path::new(rec_clean))
                {
                    if Self::is_path_in_directory(img_p, &rec_root) {
                        if let Some(name) = &img_file_name {
                            if provider
                                .candidate_windows_executables
                                .iter()
                                .any(|c| c.to_lowercase() == *name)
                                || provider
                                    .main_windows_executables()
                                    .iter()
                                    .any(|c| c.to_lowercase() == *name)
                                || Self::main_candidates_for_provider(provider.id)
                                    .iter()
                                    .any(|c| c.to_lowercase() == *name)
                            {
                                matched = true;
                            }
                        }
                    }
                }
            }
        }

        // Check against provider's main candidate executables
        if !matched {
            if let Some(name) = &img_file_name {
                for cand in &provider.main_windows_executables() {
                    if name == &cand.to_lowercase() {
                        matched = true;
                        break;
                    }
                }
                if !matched {
                    for cand in &provider.candidate_windows_executables {
                        if name == &cand.to_lowercase() && !Self::is_launcher_shim_name(cand) {
                            matched = true;
                            break;
                        }
                    }
                }
                if !matched {
                    for cand in &provider.candidate_executables {
                        if name == &cand.to_lowercase() && !Self::is_launcher_shim_name(cand) {
                            matched = true;
                            break;
                        }
                    }
                }
                if !matched {
                    for cand in Self::main_candidates_for_provider(provider.id) {
                        if name == &cand.to_lowercase() {
                            matched = true;
                            break;
                        }
                    }
                }
            }
        }

        // If recorded executable path exists, verify that image is not from an unrelated directory
        if matched {
            if let Some(rec) = &process.executable_path {
                let rec_clean_cow = Self::strip_windows_extended_prefix(rec);
                let rec_clean = rec_clean_cow.as_ref();
                let is_shim = Self::windows_file_name(rec_clean)
                    .map(Self::is_launcher_shim_name)
                    .unwrap_or(false);
                if !is_shim {
                    if let Some(rec_root) = Self::get_application_root_dir(Path::new(rec_clean)) {
                        if !Self::is_path_in_directory(img_p, &rec_root) {
                            matched = false;
                        }
                    }
                }
            }
            if !Self::is_path_matching_provider(img_p, provider) {
                matched = false;
            }
        }

        if !matched {
            return Err(RuntimeError::ProcessVerificationFailed(format!(
                "Running image path '{}' for PID {} does not match provider {}",
                image_path,
                process.pid,
                provider.id.as_str()
            )));
        }

        Ok(true)
    }

    fn stop_process(
        &self,
        process: &ProcessIdentity,
        graceful_timeout_secs: u32,
        allow_force: bool,
    ) -> Result<bool, RuntimeError> {
        // Stage 1: Validate management authorization
        if !process.ownership.can_terminate() {
            return Err(RuntimeError::ProcessOwnershipUnknown(format!(
                "Cannot stop process PID {}: ownership {:?} is not authorized for AI-Hub termination",
                process.pid, process.ownership
            )));
        }

        // AI-Hub self-protection and system binary protection
        let current_ai_hub_pid = std::process::id();
        if process.pid == 0 || process.pid == 4 || process.pid == current_ai_hub_pid {
            return Err(RuntimeError::Internal(format!(
                "Refusing to stop protected or system process PID {}",
                process.pid
            )));
        }

        if let Ok(exe_path) = self.launcher.get_process_image_path(process.pid) {
            let clean = exe_path.strip_prefix(r"\\?\").unwrap_or(&exe_path);
            let lower = clean.to_lowercase();
            if lower.ends_with("app.exe")
                || lower.ends_with("ai-hub.exe")
                || lower.ends_with("ai-hub-desktop.exe")
                || lower.ends_with("ai-hub-installer.exe")
            {
                return Err(RuntimeError::Internal(format!(
                    "Refusing to stop AI-Hub self-process PID {} ({exe_path})",
                    process.pid
                )));
            }
        }

        if let Some(path) = &process.executable_path {
            self.launcher.cache_process_image_path(process.pid, path);
        }

        let main_alive = self
            .launcher
            .is_running(process.pid, process.start_time_ticks);
        let fleet = self
            .launcher
            .find_process_fleet(process.pid, process.start_time_ticks)
            .unwrap_or_default();

        let mut inventory: Vec<u32> = Vec::new();
        if main_alive {
            inventory.push(process.pid);
        }
        for &f_pid in &fleet {
            if f_pid != 0
                && f_pid != 4
                && f_pid != current_ai_hub_pid
                && !inventory.contains(&f_pid)
            {
                if self.launcher.is_running(f_pid, None) {
                    if let Ok(img) = self.launcher.get_process_image_path(f_pid) {
                        let clean = img.strip_prefix(r"\\?\").unwrap_or(&img);
                        let file_name = Self::windows_file_name(clean)
                            .map(|s| s.to_lowercase())
                            .unwrap_or_default();
                        if Self::is_launcher_shim_name(&file_name) {
                            continue;
                        }
                    }
                    inventory.push(f_pid);
                }
            }
        }

        if inventory.is_empty() {
            return Ok(true);
        }

        let mut graceful_clean = false;

        // Stage 2 & 3: Graceful application shutdown (bypassed if graceful_timeout_secs == 0)
        if graceful_timeout_secs > 0 {
            for &pid in &inventory {
                let _ = self.launcher.send_close_message(pid);
            }

            if allow_force {
                // Mandatory force escalation contract:
                // "Do not introduce a grace-period timeout between graceful shutdown and force escalation."
                // Give a brief yield (50ms) to detect processes that exited immediately upon WM_CLOSE.
                std::thread::sleep(Duration::from_millis(50));
                let any_alive = inventory.iter().any(|&p| {
                    if p == process.pid {
                        self.launcher.is_running(p, process.start_time_ticks)
                    } else {
                        self.launcher.is_running(p, None)
                    }
                });

                if !any_alive {
                    graceful_clean = true;
                }
            } else {
                let start = Instant::now();
                let timeout = Duration::from_secs(graceful_timeout_secs as u64);

                while start.elapsed() < timeout {
                    // Check if all processes in explicit inventory are dead
                    let any_alive = inventory.iter().any(|&p| {
                        if p == process.pid {
                            self.launcher.is_running(p, process.start_time_ticks)
                        } else {
                            self.launcher.is_running(p, None)
                        }
                    });

                    if !any_alive {
                        graceful_clean = true;
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        }

        if graceful_clean {
            return Ok(true);
        }

        // Check which processes in inventory are still alive after the graceful period
        let living_inventory: Vec<u32> = inventory
            .iter()
            .copied()
            .filter(|&p| {
                if p == process.pid {
                    self.launcher.is_running(p, process.start_time_ticks)
                } else {
                    self.launcher.is_running(p, None)
                }
            })
            .collect();

        if living_inventory.is_empty() {
            return Ok(true);
        }

        // Stage 4: Controlled force termination if and only if explicitly allowed by policy
        if allow_force {
            let mut last_terminate_err = None;
            for &p in &living_inventory {
                if p == process.pid {
                    // Re-verify PID identity before executing force termination
                    if let Some(recorded_ticks) = process.start_time_ticks {
                        if let Ok(current_ticks) = self.launcher.get_process_creation_time(p) {
                            if current_ticks != recorded_ticks {
                                return Err(RuntimeError::ProcessVerificationFailed(format!(
                                    "Refusing to force terminate PID {}: PID reuse detected",
                                    p
                                )));
                            }
                        }
                    } else if let Ok(current_img) = self.launcher.get_process_image_path(p) {
                        let clean = current_img.strip_prefix(r"\\?\").unwrap_or(&current_img);
                        let file_name = Self::windows_file_name(clean)
                            .map(|f| f.to_lowercase())
                            .unwrap_or_default();
                        let expected_name = process.process_name.to_lowercase();
                        if !expected_name.is_empty() && file_name != expected_name {
                            return Err(RuntimeError::ProcessVerificationFailed(format!(
                                "Refusing to force terminate PID {}: image mismatch ({} vs {})",
                                p, file_name, expected_name
                            )));
                        }
                    }
                } else {
                    // Companion process: verify not a launcher shim
                    if let Ok(img) = self.launcher.get_process_image_path(p) {
                        let clean = img.strip_prefix(r"\\?\").unwrap_or(&img);
                        let file_name = Self::windows_file_name(clean)
                            .map(|s| s.to_lowercase())
                            .unwrap_or_default();
                        if Self::is_launcher_shim_name(&file_name) {
                            continue;
                        }
                    }
                }

                if let Err(err) = self.launcher.terminate_process(p) {
                    last_terminate_err = Some(err);
                }
            }

            // Await termination confirmation (up to 2s)
            let force_start = Instant::now();
            while force_start.elapsed() < Duration::from_secs(2) {
                let any_alive = living_inventory.iter().any(|&p| {
                    if p == process.pid {
                        self.launcher.is_running(p, process.start_time_ticks)
                    } else {
                        self.launcher.is_running(p, None)
                    }
                });
                if !any_alive {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }

            // Verify actual exit
            let mut remaining = Vec::new();
            for &p in &living_inventory {
                let is_alive = if p == process.pid {
                    self.launcher.is_running(p, process.start_time_ticks)
                } else {
                    self.launcher.is_running(p, None)
                };
                if is_alive {
                    remaining.push(p);
                }
            }

            if remaining.is_empty() {
                Ok(false)
            } else {
                let err_detail = last_terminate_err
                    .map(|e| format!(": {e}"))
                    .unwrap_or_default();
                Err(RuntimeError::ShutdownFailed(format!(
                    "Process PID {} failed to terminate after force termination signal (remaining PIDs: {:?}){}",
                    process.pid, remaining, err_detail
                )))
            }
        } else {
            Err(RuntimeError::ShutdownTimeout(format!(
                "Process PID {} did not terminate within {} seconds after graceful termination request (remaining fleet count: {})",
                process.pid, graceful_timeout_secs, living_inventory.len()
            )))
        }
    }

    fn get_system_resources(&self) -> Result<ResourceSnapshot, RuntimeError> {
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);

        match self.launcher.query_memory() {
            Ok(sys_mem) => {
                let total_mb = sys_mem.total_bytes / (1024 * 1024);
                let available_mb = sys_mem.available_bytes / (1024 * 1024);
                let used_pct = sys_mem.used_percentage;

                let (warning, message) = if available_mb < 512 || used_pct >= 85 {
                    (
                        true,
                        Some(format!(
                            "Resource Saver advisory: memory pressure detected ({}% used, {} MB available of {} MB total)",
                            used_pct, available_mb, total_mb
                        )),
                    )
                } else {
                    (false, None)
                };

                Ok(ResourceSnapshot {
                    is_available: true,
                    diagnostics: Some("System memory queried via GlobalMemoryStatusEx".to_string()),
                    system_memory: Some(sys_mem),
                    memory_pressure_warning: warning,
                    memory_pressure_message: message,
                    platform: Some("windows".to_string()),
                    timestamp_ms: now_ms,
                    ..Default::default()
                })
            }
            Err(e) => Ok(ResourceSnapshot {
                is_available: false,
                diagnostics: Some(format!("Windows memory query unavailable: {e}")),
                platform: Some("windows".to_string()),
                timestamp_ms: now_ms,
                ..Default::default()
            }),
        }
    }

    fn find_associated_process(
        &self,
        process: &ProcessIdentity,
        provider: &ProviderDefinition,
    ) -> Result<Option<ProcessIdentity>, RuntimeError> {
        if process.ownership != ProcessOwnership::StartedByAIHub {
            return Ok(None);
        }

        let mut candidate_names = provider.main_windows_executables();
        if candidate_names.is_empty() {
            candidate_names = if !provider.candidate_windows_executables.is_empty() {
                provider.candidate_windows_executables.clone()
            } else {
                provider.candidate_executables.clone()
            };
        }
        for fallback in Self::main_candidates_for_provider(provider.id) {
            if !candidate_names.contains(&fallback) {
                candidate_names.push(fallback);
            }
        }
        candidate_names.retain(|cand| !Self::is_launcher_shim_name(cand));

        if let Ok(Some(child_pid)) = self
            .launcher
            .find_child_process(process.pid, &candidate_names)
        {
            if self.launcher.is_running(child_pid, None)
                && !self.launcher.is_helper_process(child_pid)
            {
                if let Ok(child_ticks) = self.launcher.get_process_creation_time(child_pid) {
                    // PID reuse safety: child must have been created at or after parent
                    if let Some(parent_ticks) = process.start_time_ticks {
                        if child_ticks < parent_ticks {
                            return Ok(None);
                        }
                    }

                    let child_image = self.launcher.get_process_image_path(child_pid).ok();
                    let child_proc_name = child_image
                        .as_ref()
                        .and_then(|img| {
                            let clean = img.strip_prefix(r"\\?\").unwrap_or(img);
                            Self::windows_file_name(clean).map(|n| n.to_string())
                        })
                        .unwrap_or_else(|| format!("{}-child", process.process_name));

                    if Self::is_launcher_shim_name(&child_proc_name) {
                        return Ok(None);
                    }

                    let candidate_identity = ProcessIdentity {
                        pid: child_pid,
                        process_name: child_proc_name,
                        start_time_ms: process.start_time_ms,
                        start_time_ticks: Some(child_ticks),
                        executable_path: child_image,
                        ownership: ProcessOwnership::StartedByAIHub,
                    };

                    if self
                        .validate_process(&candidate_identity, provider)
                        .unwrap_or(false)
                    {
                        return Ok(Some(candidate_identity));
                    }
                }
            }
        }

        Ok(None)
    }

    fn find_running_process(
        &self,
        provider: &ProviderDefinition,
    ) -> Result<Option<ProcessIdentity>, RuntimeError> {
        let mut candidate_names = provider.main_windows_executables();
        if candidate_names.is_empty() {
            candidate_names = if !provider.candidate_windows_executables.is_empty() {
                provider.candidate_windows_executables.clone()
            } else {
                provider.candidate_executables.clone()
            };
        }
        for fallback in Self::main_candidates_for_provider(provider.id) {
            if !candidate_names.contains(&fallback) {
                candidate_names.push(fallback);
            }
        }
        candidate_names.retain(|cand| !Self::is_launcher_shim_name(cand));

        let candidate_pids = self
            .launcher
            .find_candidate_processes(&candidate_names)
            .unwrap_or_default();

        for main_pid in candidate_pids {
            if self.launcher.is_running(main_pid, None) {
                let ticks = self.launcher.get_process_creation_time(main_pid).ok();
                let image_path = self.launcher.get_process_image_path(main_pid).ok();

                // Safety: Do not treat launcher shims as proof of active main application
                if let Some(ref img) = image_path {
                    let clean = img.strip_prefix(r"\\?\").unwrap_or(img);
                    let file_name = Self::windows_file_name(clean)
                        .map(|s| s.to_lowercase())
                        .unwrap_or_default();
                    if Self::is_launcher_shim_name(&file_name) {
                        continue;
                    }
                }

                if self.launcher.is_helper_process(main_pid) {
                    continue;
                }

                let proc_name = image_path
                    .as_ref()
                    .and_then(|p| {
                        let clean = p.strip_prefix(r"\\?\").unwrap_or(p);
                        Self::windows_file_name(clean).map(|n| n.to_string())
                    })
                    .unwrap_or_else(|| format!("{}.exe", provider.id.as_str()));

                let identity = ProcessIdentity {
                    pid: main_pid,
                    process_name: proc_name,
                    start_time_ms: None,
                    start_time_ticks: ticks,
                    executable_path: image_path.clone(),
                    ownership: ProcessOwnership::DiscoveredUnmanaged,
                };

                // Validate image path matches provider definition
                if self.validate_process(&identity, provider).unwrap_or(false) {
                    if let Some(ref p) = image_path {
                        self.launcher.cache_process_image_path(main_pid, p);
                    }
                    return Ok(Some(identity));
                }
            }
        }

        Ok(None)
    }

    fn cache_process_image_path(&self, pid: u32, path: &str) {
        self.launcher.cache_process_image_path(pid, path);
    }

    fn find_process_fleet(
        &self,
        main_pid: u32,
        main_creation_ticks: Option<u64>,
    ) -> Result<Vec<u32>, RuntimeError> {
        self.launcher
            .find_process_fleet(main_pid, main_creation_ticks)
    }

    fn is_window_visible(&self, pid: u32) -> bool {
        self.launcher.is_window_visible(pid)
    }

    fn capture_process_inventory(
        &self,
        process: &ProcessIdentity,
        provider: &ProviderDefinition,
    ) -> Result<Vec<ProcessInventoryItem>, RuntimeError> {
        let current_ai_hub_pid = std::process::id();
        let mut inventory = Vec::new();

        // 1. Capture main process if alive
        let main_alive = self
            .launcher
            .is_running(process.pid, process.start_time_ticks);
        if main_alive {
            let ticks = self
                .launcher
                .get_process_creation_time(process.pid)
                .ok()
                .or(process.start_time_ticks);
            let img = self
                .launcher
                .get_process_image_path(process.pid)
                .ok()
                .or_else(|| process.executable_path.clone());
            inventory.push(ProcessInventoryItem {
                pid: process.pid,
                creation_ticks: ticks,
                canonical_path: img,
                provider_id: provider.id,
                ownership: process.ownership,
                relationship: "main".to_string(),
            });
        }

        // 2. Capture process fleet (descendants)
        let fleet = self
            .launcher
            .find_process_fleet(process.pid, process.start_time_ticks)
            .unwrap_or_default();
        for f_pid in fleet {
            if f_pid != 0
                && f_pid != 4
                && f_pid != current_ai_hub_pid
                && !inventory.iter().any(|i| i.pid == f_pid)
            {
                if self.launcher.is_running(f_pid, None) {
                    let ticks = self.launcher.get_process_creation_time(f_pid).ok();
                    let img = self.launcher.get_process_image_path(f_pid).ok();
                    let rel = if let Some(ref path) = img {
                        let lower = path.to_lowercase();
                        if lower.contains("crashpad") {
                            "crashpad".to_string()
                        } else if lower.contains("geminiapplauncher") {
                            "gemini_launcher".to_string()
                        } else if lower.contains("kimi-webbridge") {
                            "kimi_webbridge_daemon".to_string()
                        } else {
                            "companion".to_string()
                        }
                    } else {
                        "companion".to_string()
                    };
                    inventory.push(ProcessInventoryItem {
                        pid: f_pid,
                        creation_ticks: ticks,
                        canonical_path: img,
                        provider_id: provider.id,
                        ownership: process.ownership,
                        relationship: rel,
                    });
                }
            }
        }

        // 3. Application directory companions & Kimi external daemon
        if provider.id == ProviderId::Kimi {
            if let Some(daemon_pid) = Self::discover_kimi_webbridge_daemon(
                self.launcher.as_ref(),
                process.pid,
                process.start_time_ticks,
            ) {
                if !inventory.iter().any(|i| i.pid == daemon_pid)
                    && daemon_pid != 0
                    && daemon_pid != 4
                    && daemon_pid != current_ai_hub_pid
                    && self.launcher.is_running(daemon_pid, None)
                {
                    let ticks = self.launcher.get_process_creation_time(daemon_pid).ok();
                    let img = self.launcher.get_process_image_path(daemon_pid).ok();
                    inventory.push(ProcessInventoryItem {
                        pid: daemon_pid,
                        creation_ticks: ticks,
                        canonical_path: img,
                        provider_id: provider.id,
                        ownership: process.ownership,
                        relationship: "kimi_webbridge_daemon".to_string(),
                    });
                }
            }
        }

        Ok(inventory)
    }
}
