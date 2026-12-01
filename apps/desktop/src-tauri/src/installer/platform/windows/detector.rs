use crate::domain::provider::ProviderId;
use crate::installer::{
    catalog::InstallerProviderSpec,
    detection::{DetectionReport, DetectionState, ProviderDetector},
};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegistryQueryError {
    KeyNotFound(String),
    ValueNotFound(String),
    AccessDenied(String),
    RegistryUnavailable(String),
    General(String),
}

/// Trait to abstract Windows system queries for testing and native execution
pub trait WindowsSystemQuery: Send + Sync + std::fmt::Debug {
    fn query_uninstall_registry(
        &self,
        spec: &InstallerProviderSpec,
    ) -> Result<Option<(String, Option<String>)>, RegistryQueryError>;
    fn query_app_paths_registry(
        &self,
        spec: &InstallerProviderSpec,
    ) -> Result<Option<String>, RegistryQueryError>;
    fn query_appmodel_packages(&self, spec: &InstallerProviderSpec) -> Option<String>;
    fn query_start_menu_shortcuts(
        &self,
        spec: &InstallerProviderSpec,
    ) -> Option<(String, Option<String>)>;
    fn query_well_known_paths(&self, spec: &InstallerProviderSpec) -> Option<String>;
    fn simulate_failure(&self, spec: &InstallerProviderSpec) -> Option<String>;
}

#[derive(Debug, Default)]
pub struct NativeWindowsSystemQuery;

impl NativeWindowsSystemQuery {
    pub fn new() -> Self {
        Self
    }

    #[cfg(windows)]
    fn read_reg_string(
        hkey: windows_sys::Win32::System::Registry::HKEY,
        name: &str,
    ) -> Option<String> {
        use windows_sys::Win32::System::Registry::RegQueryValueExW;

        let wide_name: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        let mut data_type = 0u32;
        let mut data_len = 0u32;

        let status = unsafe {
            RegQueryValueExW(
                hkey,
                wide_name.as_ptr(),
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
                wide_name.as_ptr(),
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
}

impl WindowsSystemQuery for NativeWindowsSystemQuery {
    fn simulate_failure(&self, _spec: &InstallerProviderSpec) -> Option<String> {
        None
    }

    fn query_uninstall_registry(
        &self,
        spec: &InstallerProviderSpec,
    ) -> Result<Option<(String, Option<String>)>, RegistryQueryError> {
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::Registry::{
                RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER,
                HKEY_LOCAL_MACHINE, KEY_READ,
            };

            let roots = [(HKEY_CURRENT_USER, "HKCU"), (HKEY_LOCAL_MACHINE, "HKLM")];
            let subkeys = [
                "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
                "Software\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
            ];

            for &(root, root_name) in &roots {
                for &subkey_path in &subkeys {
                    let wide_path: Vec<u16> = subkey_path
                        .encode_utf16()
                        .chain(std::iter::once(0))
                        .collect();
                    let mut hkey: HKEY = std::ptr::null_mut();

                    let open_status =
                        unsafe { RegOpenKeyExW(root, wide_path.as_ptr(), 0, KEY_READ, &mut hkey) };
                    if open_status != 0 || hkey.is_null() {
                        if open_status == 5 {
                            return Err(RegistryQueryError::AccessDenied(format!(
                                "Access denied opening registry key '{root_name}\\{subkey_path}'"
                            )));
                        } else if open_status == 2 {
                            // Missing key (ERROR_FILE_NOT_FOUND) is normal, check next subkey/root
                            continue;
                        } else if open_status == 1722 || open_status == 14 {
                            return Err(RegistryQueryError::RegistryUnavailable(format!(
                                "Registry service unavailable (error {open_status}) opening '{root_name}\\{subkey_path}'"
                            )));
                        } else {
                            return Err(RegistryQueryError::General(format!(
                                "Registry query error {open_status} opening '{root_name}\\{subkey_path}'"
                            )));
                        }
                    }

                    let mut index = 0u32;
                    let mut key_name_buf = [0u16; 256];

                    loop {
                        let mut key_name_len = key_name_buf.len() as u32;
                        if unsafe {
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
                        } != 0
                        {
                            break;
                        }

                        index += 1;
                        let subkey_name =
                            String::from_utf16_lossy(&key_name_buf[..key_name_len as usize]);

                        let wide_app_subkey: Vec<u16> = format!("{subkey_path}\\{subkey_name}")
                            .encode_utf16()
                            .chain(std::iter::once(0))
                            .collect();

                        let mut app_hkey: HKEY = std::ptr::null_mut();
                        if unsafe {
                            RegOpenKeyExW(
                                root,
                                wide_app_subkey.as_ptr(),
                                0,
                                KEY_READ,
                                &mut app_hkey,
                            )
                        } != 0
                            || app_hkey.is_null()
                        {
                            continue;
                        }

                        let display_name = Self::read_reg_string(app_hkey, "DisplayName");
                        let install_location = Self::read_reg_string(app_hkey, "InstallLocation");
                        let display_icon = Self::read_reg_string(app_hkey, "DisplayIcon");
                        unsafe { RegCloseKey(app_hkey) };

                        let haystack =
                            format!("{} {}", display_name.as_deref().unwrap_or(""), subkey_name)
                                .to_lowercase();

                        let matched_spec = spec
                            .candidate_registry_keys
                            .iter()
                            .any(|k| haystack.contains(&k.to_lowercase()))
                            || haystack.contains(&spec.id.as_str().to_lowercase())
                            || haystack.contains(&spec.display_name.to_lowercase());

                        if matched_spec {
                            // Try resolving executable
                            let mut resolved_exe = None;

                            if let Some(icon) = &display_icon {
                                let clean = icon
                                    .split(',')
                                    .next()
                                    .unwrap_or(icon)
                                    .trim()
                                    .trim_matches('"')
                                    .trim();
                                if clean.to_lowercase().ends_with(".exe")
                                    && Path::new(clean).is_file()
                                {
                                    resolved_exe = Some(clean.to_string());
                                }
                            }

                            if resolved_exe.is_none() {
                                if let Some(loc) = &install_location {
                                    let clean_loc = loc.trim().trim_matches('"').trim();
                                    let loc_path = Path::new(clean_loc);
                                    if loc_path.is_file() {
                                        resolved_exe = Some(clean_loc.to_string());
                                    } else {
                                        for cand in &spec.candidate_executables {
                                            for cand_path in [
                                                loc_path.join(cand),
                                                loc_path.join("Application").join(cand),
                                                loc_path.join("bin").join(cand),
                                                loc_path.join("app").join(cand),
                                            ] {
                                                if cand_path.is_file() {
                                                    resolved_exe = Some(
                                                        cand_path.to_string_lossy().to_string(),
                                                    );
                                                    break;
                                                }
                                            }
                                            if resolved_exe.is_some() {
                                                break;
                                            }
                                        }
                                    }
                                }
                            }

                            unsafe { RegCloseKey(hkey) };
                            return Ok(Some((display_name.unwrap_or(subkey_name), resolved_exe)));
                        }
                    }

                    unsafe { RegCloseKey(hkey) };
                }
            }
        }

        Ok(None)
    }

    fn query_app_paths_registry(
        &self,
        spec: &InstallerProviderSpec,
    ) -> Result<Option<String>, RegistryQueryError> {
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::Registry::{
                RegCloseKey, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ,
            };

            let roots = [(HKEY_CURRENT_USER, "HKCU"), (HKEY_LOCAL_MACHINE, "HKLM")];
            for &(root, root_name) in &roots {
                for candidate in &spec.candidate_executables {
                    let subkeys = [
                        format!("Software\\Microsoft\\Windows\\CurrentVersion\\App Paths\\{candidate}"),
                        format!("Software\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\App Paths\\{candidate}"),
                    ];

                    for subkey in &subkeys {
                        let wide_subkey: Vec<u16> =
                            subkey.encode_utf16().chain(std::iter::once(0)).collect();
                        let mut app_hkey: HKEY = std::ptr::null_mut();

                        let open_status = unsafe {
                            RegOpenKeyExW(root, wide_subkey.as_ptr(), 0, KEY_READ, &mut app_hkey)
                        };

                        if open_status == 5 {
                            return Err(RegistryQueryError::AccessDenied(format!(
                                "Access denied opening App Paths key '{root_name}\\{subkey}'"
                            )));
                        } else if open_status == 1722 || open_status == 14 {
                            return Err(RegistryQueryError::RegistryUnavailable(format!(
                                "Registry service unavailable (error {open_status}) opening App Paths key '{root_name}\\{subkey}'"
                            )));
                        } else if open_status != 0 && open_status != 2 {
                            return Err(RegistryQueryError::General(format!(
                                "Registry query error {open_status} opening App Paths key '{root_name}\\{subkey}'"
                            )));
                        }

                        if open_status == 0 && !app_hkey.is_null() {
                            let raw_path = Self::read_reg_string(app_hkey, "");
                            unsafe { RegCloseKey(app_hkey) };

                            if let Some(path_str) = raw_path {
                                let clean = path_str.trim().trim_matches('"').trim();
                                if !clean.is_empty() && Path::new(clean).is_file() {
                                    return Ok(Some(clean.to_string()));
                                }
                            }
                        }
                    }
                }
            }
        }

        Ok(None)
    }

    fn query_appmodel_packages(&self, spec: &InstallerProviderSpec) -> Option<String> {
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::Registry::{
                RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
            };

            let appmodel_path = "Software\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\CurrentVersion\\AppModel\\Repository\\Packages";
            let wide_path: Vec<u16> = appmodel_path
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let mut hkey: HKEY = std::ptr::null_mut();

            if unsafe {
                RegOpenKeyExW(
                    HKEY_CURRENT_USER,
                    wide_path.as_ptr(),
                    0,
                    KEY_READ,
                    &mut hkey,
                )
            } == 0
                && !hkey.is_null()
            {
                let mut index = 0u32;
                let mut key_buf = [0u16; 512];

                loop {
                    let mut key_len = key_buf.len() as u32;
                    if unsafe {
                        RegEnumKeyExW(
                            hkey,
                            index,
                            key_buf.as_mut_ptr(),
                            &mut key_len,
                            std::ptr::null_mut(),
                            std::ptr::null_mut(),
                            std::ptr::null_mut(),
                            std::ptr::null_mut(),
                        )
                    } != 0
                    {
                        break;
                    }

                    index += 1;
                    let package_full_name = String::from_utf16_lossy(&key_buf[..key_len as usize]);
                    let lower_pkg = package_full_name.to_lowercase();

                    let matched = spec.candidate_store_package_names.iter().any(|pkg| {
                        let lower_candidate = pkg.to_lowercase();
                        lower_pkg == lower_candidate
                            || lower_pkg.starts_with(&format!("{lower_candidate}_"))
                    });

                    if matched {
                        unsafe { RegCloseKey(hkey) };
                        return Some(package_full_name);
                    }
                }

                unsafe { RegCloseKey(hkey) };
            }
        }

        None
    }

    fn query_start_menu_shortcuts(
        &self,
        spec: &InstallerProviderSpec,
    ) -> Option<(String, Option<String>)> {
        let mut dirs = Vec::new();
        if let Ok(app_data) = std::env::var("APPDATA") {
            let user_start = PathBuf::from(app_data)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs");
            if user_start.is_dir() {
                dirs.push(user_start);
            }
        }
        if let Ok(program_data) = std::env::var("ProgramData") {
            let common_start = PathBuf::from(program_data)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs");
            if common_start.is_dir() {
                dirs.push(common_start);
            }
        }

        let mut all_lnks = Vec::new();
        for dir in dirs {
            collect_lnk_files(&dir, 0, 3, &mut all_lnks);
        }

        let spec_name_lower = spec.display_name.to_lowercase();
        let spec_id_lower = spec.id.as_str().to_lowercase();

        for lnk in all_lnks {
            let stem = lnk
                .file_stem()
                .map(|s| s.to_string_lossy().to_lowercase())
                .unwrap_or_default();

            if stem.contains(&spec_name_lower) || stem.contains(&spec_id_lower) {
                // For Perplexity: exclude unrelated shortcuts
                if spec.id == ProviderId::Perplexity
                    && (stem.contains("backup") || stem.contains("apache"))
                {
                    continue;
                }

                let resolved_exe = if let Ok(bytes) = std::fs::read(&lnk) {
                    extract_executable_from_lnk(&bytes, &spec.candidate_executables)
                } else {
                    None
                };

                return Some((lnk.to_string_lossy().to_string(), resolved_exe));
            }
        }

        None
    }

    fn query_well_known_paths(&self, spec: &InstallerProviderSpec) -> Option<String> {
        let mut check_dirs = Vec::new();

        if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
            let p = PathBuf::from(local_app_data);
            check_dirs.push(p.join("Programs"));
            check_dirs.push(p.join("Microsoft").join("WindowsApps"));
            check_dirs.push(p.join("Google").join("Gemini").join("Application"));
            check_dirs.push(p.join("Programs").join("Perplexity"));
            check_dirs.push(p.join("Perplexity"));
            check_dirs.push(p);
        }

        if let Ok(prog_files) = std::env::var("ProgramFiles") {
            let p = PathBuf::from(prog_files);
            check_dirs.push(p.join("Google").join("Gemini").join("Application"));
            check_dirs.push(p.join("Perplexity"));
            check_dirs.push(p);
        }

        if let Ok(prog_files_x86) = std::env::var("ProgramFiles(x86)") {
            check_dirs.push(PathBuf::from(prog_files_x86));
        }

        // Direct directory checks
        for dir in check_dirs {
            for candidate in &spec.candidate_executables {
                let direct = dir.join(candidate);
                if direct.is_file() {
                    return Some(direct.to_string_lossy().to_string());
                }

                let sub1 = dir.join(&spec.display_name).join(candidate);
                if sub1.is_file() {
                    return Some(sub1.to_string_lossy().to_string());
                }

                let sub2 = dir.join(spec.id.as_str()).join(candidate);
                if sub2.is_file() {
                    return Some(sub2.to_string_lossy().to_string());
                }
            }
        }

        // System PATH check - strictly filter out generic comet.exe for Perplexity
        if let Ok(path_var) = std::env::var("PATH") {
            for path_dir in path_var.split(';') {
                let trimmed = path_dir.trim();
                if trimmed.is_empty() {
                    continue;
                }
                for candidate in &spec.candidate_executables {
                    if spec.id == ProviderId::Perplexity
                        && candidate.to_lowercase().contains("comet")
                    {
                        continue;
                    }
                    let exe_path = Path::new(trimmed).join(candidate);
                    if exe_path.is_file() {
                        return Some(exe_path.to_string_lossy().to_string());
                    }
                }
            }
        }

        None
    }
}

fn collect_lnk_files(dir: &Path, current_depth: usize, max_depth: usize, files: &mut Vec<PathBuf>) {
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
                collect_lnk_files(&path, current_depth + 1, max_depth, files);
            }
        }
    }
}

pub(crate) fn extract_executable_from_lnk(bytes: &[u8], candidates: &[String]) -> Option<String> {
    let utf8 = String::from_utf8_lossy(bytes);
    if let Some(p) = find_exe_in_str(&utf8, candidates) {
        return Some(p);
    }

    if bytes.len() >= 2 {
        let u16_vec: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        let utf16 = String::from_utf16_lossy(&u16_vec);
        if let Some(p) = find_exe_in_str(&utf16, candidates) {
            return Some(p);
        }
    }

    if bytes.len() >= 3 {
        let u16_vec: Vec<u16> = bytes[1..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        let utf16 = String::from_utf16_lossy(&u16_vec);
        if let Some(p) = find_exe_in_str(&utf16, candidates) {
            return Some(p);
        }
    }

    None
}

fn find_exe_in_str(haystack: &str, candidates: &[String]) -> Option<String> {
    let lower_haystack = haystack.to_lowercase();
    for candidate in candidates {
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

/// Validates Perplexity identity evidence to prevent false-positive classification
/// of unrelated Comet Backup or Apache Comet software
pub fn verify_perplexity_identity(
    exe_path: &str,
    display_name: Option<&str>,
) -> Option<DetectionState> {
    let lower_path = exe_path.to_lowercase();
    let lower_name = display_name.unwrap_or("").to_lowercase();

    // 1. Explicit exclusion of known unrelated Comet applications
    if lower_name.contains("comet backup")
        || lower_name.contains("apache comet")
        || lower_name.contains("comet ml")
        || lower_name.contains("cometml")
        || lower_path.contains("comet backup")
        || lower_path.contains("apache comet")
        || lower_path.contains("comet ml")
        || lower_path.contains("cometml")
        || lower_path.contains("apache")
    {
        return None;
    }

    // 2. Clear Perplexity branding in path or display name
    if lower_path.contains("perplexity") || lower_name.contains("perplexity") {
        return Some(DetectionState::Installed);
    }

    // 3. Generic comet.exe without trustworthy Perplexity path evidence:
    // return DetectionUncertain rather than Installed
    if lower_path.ends_with("comet.exe") {
        return Some(DetectionState::DetectionUncertain);
    }

    // 4. Executable named perplexity.exe
    if lower_path.ends_with("perplexity.exe") {
        return Some(DetectionState::Installed);
    }

    Some(DetectionState::DetectionUncertain)
}

pub struct WindowsDetector {
    query: Box<dyn WindowsSystemQuery>,
}

impl Default for WindowsDetector {
    fn default() -> Self {
        Self::new()
    }
}

impl WindowsDetector {
    pub fn new() -> Self {
        Self {
            query: Box::new(NativeWindowsSystemQuery::new()),
        }
    }

    pub fn with_query(query: Box<dyn WindowsSystemQuery>) -> Self {
        Self { query }
    }
}

impl ProviderDetector for WindowsDetector {
    fn detect(&self, spec: &InstallerProviderSpec) -> DetectionReport {
        // 0. Check simulated failure
        if let Some(err) = self.query.simulate_failure(spec) {
            return DetectionReport {
                provider_id: spec.id,
                state: DetectionState::DetectionFailed,
                details: format!("Detection query error: {err}"),
                executable_path: None,
                package_id: None,
            };
        }

        let mut last_registry_error: Option<RegistryQueryError> = None;

        // 1. Check App Paths (HKCU / HKLM)
        match self.query.query_app_paths_registry(spec) {
            Ok(Some(exe_path)) => {
                if spec.id == ProviderId::Perplexity {
                    if let Some(state) = verify_perplexity_identity(&exe_path, None) {
                        return DetectionReport {
                            provider_id: spec.id,
                            state,
                            details: format!("Discovered via App Paths registry at '{exe_path}'"),
                            executable_path: if state == DetectionState::Installed {
                                Some(exe_path)
                            } else {
                                None
                            },
                            package_id: None,
                        };
                    }
                } else {
                    return DetectionReport {
                        provider_id: spec.id,
                        state: DetectionState::Installed,
                        details: format!("Discovered via App Paths registry at '{exe_path}'"),
                        executable_path: Some(exe_path),
                        package_id: None,
                    };
                }
            }
            Err(e) => {
                last_registry_error = Some(e);
            }
            Ok(None) => {}
        }

        // 2. Check Uninstall registry keys (HKCU / HKLM)
        match self.query.query_uninstall_registry(spec) {
            Ok(Some((name, exe_opt))) => {
                let name_lower = name.to_lowercase();
                if spec.id == ProviderId::Perplexity
                    && (name_lower.contains("comet backup")
                        || name_lower.contains("apache comet")
                        || name_lower.contains("comet ml")
                        || name_lower.contains("cometml")
                        || name_lower.contains("apache")
                        || (name_lower.contains("backup") && !name_lower.contains("perplexity")))
                {
                    // Unrelated application; ignore
                } else if spec.id == ProviderId::Perplexity {
                    if let Some(exe) = &exe_opt {
                        let state = verify_perplexity_identity(exe, Some(&name))
                            .unwrap_or(DetectionState::DetectionUncertain);
                        return DetectionReport {
                            provider_id: spec.id,
                            state,
                            details: format!(
                                "Discovered via Uninstall registry entry '{name}' with executable '{exe}'"
                            ),
                            executable_path: if state == DetectionState::Installed {
                                Some(exe.clone())
                            } else {
                                None
                            },
                            package_id: None,
                        };
                    } else if name_lower.contains("perplexity") {
                        return DetectionReport {
                            provider_id: spec.id,
                            state: DetectionState::DetectionUncertain,
                            details: format!(
                                "Found Windows registry entry '{name}' for Perplexity, but executable could not be resolved on disk"
                            ),
                            executable_path: None,
                            package_id: None,
                        };
                    }
                } else if let Some(exe) = exe_opt {
                    return DetectionReport {
                        provider_id: spec.id,
                        state: DetectionState::Installed,
                        details: format!(
                            "Discovered via Uninstall registry entry '{name}' with executable '{exe}'"
                        ),
                        executable_path: Some(exe),
                        package_id: None,
                    };
                } else {
                    return DetectionReport {
                        provider_id: spec.id,
                        state: DetectionState::DetectionUncertain,
                        details: format!(
                            "Found Windows registry entry '{name}' for {}, but executable could not be resolved on disk",
                            spec.display_name
                        ),
                        executable_path: None,
                        package_id: None,
                    };
                }
            }
            Err(e) => {
                if last_registry_error.is_none() {
                    last_registry_error = Some(e);
                }
            }
            Ok(None) => {}
        }

        // 3. Check AppModel / Store packages
        if let Some(pkg_name) = self.query.query_appmodel_packages(spec) {
            let exe = self.query.query_well_known_paths(spec);
            return DetectionReport {
                provider_id: spec.id,
                state: DetectionState::Installed,
                details: format!("Discovered registered Microsoft Store package '{pkg_name}'"),
                executable_path: exe,
                package_id: Some(pkg_name),
            };
        }

        // 4. Check Start Menu shortcuts
        if let Some((lnk_path, exe_opt)) = self.query.query_start_menu_shortcuts(spec) {
            let lnk_lower = lnk_path.to_lowercase();
            if spec.id == ProviderId::Perplexity
                && (lnk_lower.contains("comet backup") || lnk_lower.contains("apache comet"))
            {
                // Unrelated Comet shortcut, skip
            } else if let Some(exe) = exe_opt {
                if spec.id == ProviderId::Perplexity {
                    let state = verify_perplexity_identity(&exe, None)
                        .unwrap_or(DetectionState::DetectionUncertain);
                    return DetectionReport {
                        provider_id: spec.id,
                        state,
                        details: format!(
                            "Discovered via Start Menu shortcut '{lnk_path}' pointing to '{exe}'"
                        ),
                        executable_path: if state == DetectionState::Installed {
                            Some(exe)
                        } else {
                            None
                        },
                        package_id: None,
                    };
                } else {
                    return DetectionReport {
                        provider_id: spec.id,
                        state: DetectionState::Installed,
                        details: format!(
                            "Discovered via Start Menu shortcut '{lnk_path}' pointing to '{exe}'"
                        ),
                        executable_path: Some(exe),
                        package_id: None,
                    };
                }
            } else {
                return DetectionReport {
                    provider_id: spec.id,
                    state: DetectionState::DetectionUncertain,
                    details: format!(
                        "Found Start Menu shortcut '{lnk_path}' for {}, but target executable could not be verified",
                        spec.display_name
                    ),
                    executable_path: None,
                    package_id: None,
                };
            }
        }

        // 5. Check well-known program folders and PATH
        if let Some(exe_path) = self.query.query_well_known_paths(spec) {
            if spec.id == ProviderId::Perplexity {
                let state = verify_perplexity_identity(&exe_path, None)
                    .unwrap_or(DetectionState::DetectionUncertain);
                return DetectionReport {
                    provider_id: spec.id,
                    state,
                    details: format!("Discovered existing executable at '{exe_path}'"),
                    executable_path: if state == DetectionState::Installed {
                        Some(exe_path)
                    } else {
                        None
                    },
                    package_id: None,
                };
            } else {
                return DetectionReport {
                    provider_id: spec.id,
                    state: DetectionState::Installed,
                    details: format!("Discovered existing executable at '{exe_path}'"),
                    executable_path: Some(exe_path),
                    package_id: None,
                };
            }
        }

        // 6. Check if a registry query failed with AccessDenied, RegistryUnavailable, or native error
        if let Some(err) = last_registry_error {
            let details = match &err {
                RegistryQueryError::AccessDenied(msg) => {
                    format!("Registry access denied during inspection: {msg}")
                }
                RegistryQueryError::RegistryUnavailable(msg) => {
                    format!("Registry unavailable during inspection: {msg}")
                }
                RegistryQueryError::General(msg) => {
                    format!("Registry query failed during inspection: {msg}")
                }
                RegistryQueryError::KeyNotFound(msg) | RegistryQueryError::ValueNotFound(msg) => {
                    format!("Registry entry not found: {msg}")
                }
            };
            if !matches!(
                err,
                RegistryQueryError::KeyNotFound(_) | RegistryQueryError::ValueNotFound(_)
            ) {
                return DetectionReport {
                    provider_id: spec.id,
                    state: DetectionState::DetectionFailed,
                    details,
                    executable_path: None,
                    package_id: None,
                };
            }
        }

        // 7. Confirmed not installed
        DetectionReport {
            provider_id: spec.id,
            state: DetectionState::NotInstalled,
            details: format!("No installation detected for {}", spec.display_name),
            executable_path: None,
            package_id: None,
        }
    }
}
