use crate::domain::provider::ProviderId;
use std::collections::HashSet;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

/// Parsed fields from the `[Desktop Entry]` group of a `.desktop` launcher.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopEntryInfo {
    pub path: PathBuf,
    pub desktop_id: String,
    pub entry_type: String,
    pub name: String,
    pub exec_raw: String,
    pub exec_binary: Option<String>,
    pub try_exec: Option<String>,
    pub icon: Option<String>,
    pub terminal: bool,
    pub no_display: bool,
    pub hidden: bool,
    pub startup_wm_class: Option<String>,
    pub version: Option<String>,
}

pub fn xdg_application_dirs_from(
    xdg_data_home: Option<&str>,
    home: Option<&str>,
    xdg_data_dirs: Option<&str>,
) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut seen = HashSet::new();

    let mut push_unique = |dir: PathBuf| {
        if seen.insert(dir.clone()) {
            dirs.push(dir);
        }
    };

    let custom_xdg_data_home = xdg_data_home
        .map(str::trim)
        .filter(|s| !s.is_empty() && Path::new(s).is_absolute());
    if let Some(data_home) = custom_xdg_data_home {
        push_unique(PathBuf::from(data_home).join("applications"));
    } else if let Some(h) = home.map(str::trim).filter(|s| !s.is_empty()) {
        push_unique(PathBuf::from(h).join(".local/share/applications"));
    }

    push_unique(PathBuf::from("/var/lib/snapd/desktop/applications"));
    push_unique(PathBuf::from("/usr/local/share/applications"));
    push_unique(PathBuf::from("/usr/share/applications"));

    if let Some(data_dirs) = xdg_data_dirs {
        for raw_dir in data_dirs.split(':') {
            let trimmed = raw_dir.trim();
            if !trimmed.is_empty() {
                push_unique(PathBuf::from(trimmed).join("applications"));
            }
        }
    }

    dirs
}

/// Returns standard XDG application directories ordered from highest user precedence to system paths.
pub fn default_xdg_application_dirs() -> Vec<PathBuf> {
    let xdg_data_home = std::env::var("XDG_DATA_HOME").ok();
    let home = std::env::var("HOME").ok();
    let xdg_data_dirs = std::env::var("XDG_DATA_DIRS").ok();
    xdg_application_dirs_from(
        xdg_data_home.as_deref(),
        home.as_deref(),
        xdg_data_dirs.as_deref(),
    )
}

/// Returns standard PATH search directories plus common Linux binary locations.
pub fn default_search_paths() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut seen = HashSet::new();
    let mut push_unique = |dir: PathBuf| {
        if seen.insert(dir.clone()) {
            dirs.push(dir);
        }
    };

    if let Ok(path_var) = std::env::var("PATH") {
        for entry in std::env::split_paths(&path_var) {
            if !entry.as_os_str().is_empty() {
                push_unique(entry);
            }
        }
    }

    for fallback in ["/snap/bin", "/usr/local/bin", "/usr/bin", "/bin"] {
        push_unique(PathBuf::from(fallback));
    }

    dirs
}

/// Parses `.desktop` file content, inspecting only the primary `[Desktop Entry]` group.
pub fn parse_desktop_str(path: &Path, content: &str) -> Result<DesktopEntryInfo, String> {
    let mut in_desktop_entry = false;
    let mut found_desktop_entry = false;
    let mut entry_type = String::new();
    let mut name = String::new();
    let mut exec_raw = String::new();
    let mut try_exec = None;
    let mut icon = None;
    let mut terminal = false;
    let mut no_display = false;
    let mut hidden = false;
    let mut startup_wm_class = None;
    let mut version = None;

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_desktop_entry = line == "[Desktop Entry]";
            if in_desktop_entry {
                found_desktop_entry = true;
            }
            continue;
        }
        if !in_desktop_entry {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        match key {
            "Type" => entry_type = val.to_string(),
            "Name" if name.is_empty() => name = val.to_string(),
            "Exec" => exec_raw = val.to_string(),
            "TryExec" if !val.is_empty() => try_exec = Some(val.to_string()),
            "Icon" if !val.is_empty() => icon = Some(val.to_string()),
            "Terminal" => terminal = val.eq_ignore_ascii_case("true"),
            "NoDisplay" => no_display = val.eq_ignore_ascii_case("true"),
            "Hidden" => hidden = val.eq_ignore_ascii_case("true"),
            "StartupWMClass" if !val.is_empty() => startup_wm_class = Some(val.to_string()),
            "X-AI-Hub-Version" if !val.is_empty() => version = Some(val.to_string()),
            _ => {}
        }
    }

    if !found_desktop_entry {
        return Err(format!(
            "Desktop entry '{}' is missing [Desktop Entry] header",
            path.display()
        ));
    }

    let desktop_id = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_string();

    let exec_binary = extract_exec_binary(&exec_raw);

    Ok(DesktopEntryInfo {
        path: path.to_path_buf(),
        desktop_id,
        entry_type,
        name,
        exec_raw,
        exec_binary,
        try_exec,
        icon,
        terminal,
        no_display,
        hidden,
        startup_wm_class,
        version,
    })
}

/// Reads and parses a `.desktop` file from disk.
pub fn parse_desktop_file(path: &Path) -> Result<DesktopEntryInfo, String> {
    let content = std::fs::read_to_string(path)
        .map_err(|e| format!("Failed to read desktop file '{}': {e}", path.display()))?;
    parse_desktop_str(path, &content)
}

/// Extracts the primary executable token from a Desktop Entry `Exec=` value.
pub fn extract_exec_binary(exec_raw: &str) -> Option<String> {
    let tokens = split_desktop_exec_tokens(exec_raw);
    let mut idx = 0;
    while idx < tokens.len() {
        let tok = &tokens[idx];
        if idx == 0 && (tok == "env" || tok == "/usr/bin/env") {
            idx += 1;
            while idx < tokens.len() && tokens[idx].contains('=') && !tokens[idx].starts_with('-') {
                idx += 1;
            }
            continue;
        }
        if tok.starts_with('%') {
            idx += 1;
            continue;
        }
        if !tok.is_empty() {
            return Some(tok.clone());
        }
        idx += 1;
    }
    None
}

fn split_desktop_exec_tokens(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut quote_char = '\0';
    let mut escape = false;

    for ch in input.chars() {
        if escape {
            cur.push(ch);
            escape = false;
            continue;
        }
        if ch == '\\' && (!in_quotes || quote_char == '"') {
            escape = true;
            continue;
        }
        if in_quotes {
            if ch == quote_char {
                in_quotes = false;
            } else {
                cur.push(ch);
            }
            continue;
        }
        if ch == '"' || ch == '\'' {
            in_quotes = true;
            quote_char = ch;
            continue;
        }
        if ch.is_whitespace() {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            continue;
        }
        cur.push(ch);
    }

    if !cur.is_empty() {
        out.push(cur);
    }

    out
}

/// Checks if a file exists, is a regular file (following symlinks), and has executable permissions.
pub fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        (meta.permissions().mode() & 0o111) != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Verifies that a file begins with the ELF magic header (`0x7F 'E' 'L' 'F'`).
pub fn is_native_elf_binary(path: &Path) -> bool {
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let mut magic = [0u8; 4];
    file.read_exact(&mut magic).is_ok() && &magic == b"\x7fELF"
}

/// Resolves an executable name or absolute path against configured PATH search directories.
pub fn resolve_executable_path(bin: &str, path_dirs: &[PathBuf]) -> Option<PathBuf> {
    let trimmed = bin.trim();
    if trimmed.is_empty() {
        return None;
    }

    let p = Path::new(trimmed);
    if p.is_absolute() || trimmed.contains('/') {
        return is_executable_file(p).then(|| p.to_path_buf());
    }

    for dir in path_dirs {
        let candidate = dir.join(trimmed);
        if is_executable_file(&candidate) {
            return Some(candidate);
        }
    }

    None
}

/// Detects fake browser URL wrappers, terminal wrappers, or CLI tools misidentified as desktop GUIs.
pub fn is_disallowed_non_gui_target(
    exec_raw: &str,
    resolved_exe: Option<&Path>,
    provider_id: ProviderId,
) -> bool {
    let tokens = split_desktop_exec_tokens(exec_raw);
    let exec_lower = exec_raw.to_lowercase();
    let first_base = tokens
        .first()
        .and_then(|t| Path::new(t).file_name().and_then(|n| n.to_str()))
        .map(|s| s.to_lowercase());
    let resolved_base = resolved_exe
        .and_then(|p| p.file_name().and_then(|n| n.to_str()))
        .map(|s| s.to_lowercase());
    let resolved_str = resolved_exe
        .map(|p| p.to_string_lossy().to_lowercase())
        .unwrap_or_default();

    const WRAPPER_BINS: &[&str] = &[
        "xdg-open",
        "firefox",
        "chromium",
        "chromium-browser",
        "google-chrome",
        "brave-browser",
        "vivaldi",
        "opera",
        "konsole",
        "gnome-terminal",
        "xterm",
        "kitty",
        "alacritty",
        "sh",
        "bash",
        "zsh",
        "fish",
    ];

    if first_base
        .as_deref()
        .is_some_and(|b| WRAPPER_BINS.contains(&b))
        || resolved_base
            .as_deref()
            .is_some_and(|b| WRAPPER_BINS.contains(&b))
    {
        return true;
    }

    let looks_like_node_cli = resolved_str.contains("/.nvm/")
        || resolved_str.contains("/node_modules/")
        || exec_lower.contains("/.nvm/")
        || exec_lower.contains("node_modules");

    if looks_like_node_cli {
        return true;
    }

    if provider_id == ProviderId::Claude {
        if first_base.as_deref() == Some("claude")
            || resolved_base.as_deref() == Some("claude")
            || exec_lower.contains("@anthropic-ai/claude-code")
        {
            return true;
        }
    }

    if provider_id == ProviderId::Gemini
        && (first_base.as_deref() == Some("gemini") || resolved_base.as_deref() == Some("gemini"))
    {
        return true;
    }

    false
}

/// Validates that a `.desktop` entry defines a real non-terminal GUI application using a custom executable resolver.
pub fn validate_desktop_entry_with_resolver<F>(
    info: &DesktopEntryInfo,
    provider_id: ProviderId,
    mut resolver: F,
) -> Result<PathBuf, String>
where
    F: FnMut(&str) -> Option<PathBuf>,
{
    if !info.entry_type.eq_ignore_ascii_case("Application") {
        return Err(format!(
            "Desktop entry '{}' has invalid Type='{}' (expected 'Application')",
            info.path.display(),
            info.entry_type
        ));
    }
    if info.name.trim().is_empty() {
        return Err(format!(
            "Desktop entry '{}' is missing required Name field",
            info.path.display()
        ));
    }
    if info.hidden {
        return Err(format!(
            "Desktop entry '{}' is marked Hidden=true",
            info.path.display()
        ));
    }
    if info.terminal {
        return Err(format!(
            "Desktop entry '{}' runs in a terminal (Terminal=true); GUI app required",
            info.path.display()
        ));
    }

    let exec_bin = info.exec_binary.as_deref().ok_or_else(|| {
        format!(
            "Desktop entry '{}' is missing a valid Exec target",
            info.path.display()
        )
    })?;

    if let Some(try_exec) = &info.try_exec {
        let clean_try = try_exec.replace("\\ ", " ");
        if resolver(&clean_try).is_none() {
            return Err(format!(
                "Desktop entry '{}' TryExec target '{}' was not found",
                info.path.display(),
                try_exec
            ));
        }
    }

    let resolved = resolver(exec_bin).ok_or_else(|| {
        format!(
            "Desktop entry '{}' Exec target '{}' does not exist or is not executable",
            info.path.display(),
            exec_bin
        )
    })?;

    if is_disallowed_non_gui_target(&info.exec_raw, Some(&resolved), provider_id) {
        return Err(format!(
            "Desktop entry '{}' points to a browser wrapper or CLI tool rather than a native GUI app",
            info.path.display()
        ));
    }

    Ok(resolved)
}

/// Validates that a `.desktop` entry defines a real non-terminal GUI application and resolves its executable.
pub fn validate_desktop_entry(
    info: &DesktopEntryInfo,
    path_dirs: &[PathBuf],
    provider_id: ProviderId,
) -> Result<PathBuf, String> {
    validate_desktop_entry_with_resolver(info, provider_id, |bin| {
        resolve_executable_path(bin, path_dirs)
    })
}

/// Validates AI-Hub's own installed `.desktop` entry without provider-specific CLI exclusions.
pub fn validate_gateway_desktop_entry(
    info: &DesktopEntryInfo,
    path_dirs: &[PathBuf],
) -> Result<PathBuf, String> {
    if !info.entry_type.eq_ignore_ascii_case("Application") {
        return Err(format!(
            "Desktop entry '{}' has invalid Type='{}' (expected 'Application')",
            info.path.display(),
            info.entry_type
        ));
    }
    if info.name.trim().is_empty() {
        return Err(format!(
            "Desktop entry '{}' is missing required Name field",
            info.path.display()
        ));
    }
    if info.hidden {
        return Err(format!(
            "Desktop entry '{}' is marked Hidden=true",
            info.path.display()
        ));
    }
    if info.terminal {
        return Err(format!(
            "Desktop entry '{}' runs in a terminal (Terminal=true); GUI app required",
            info.path.display()
        ));
    }

    let exec_bin = info.exec_binary.as_deref().ok_or_else(|| {
        format!(
            "Desktop entry '{}' is missing a valid Exec target",
            info.path.display()
        )
    })?;

    if let Some(try_exec) = &info.try_exec {
        let clean_try = try_exec.replace("\\ ", " ");
        if resolve_executable_path(&clean_try, path_dirs).is_none() {
            return Err(format!(
                "Desktop entry '{}' TryExec target '{}' was not found",
                info.path.display(),
                try_exec
            ));
        }
    }

    resolve_executable_path(exec_bin, path_dirs).ok_or_else(|| {
        format!(
            "Desktop entry '{}' Exec target '{}' does not exist or is not executable",
            info.path.display(),
            exec_bin
        )
    })
}

/// Finds and parses `.desktop` entries across `app_dirs` whose filenames match `candidate_desktop_ids`.
pub fn find_desktop_entries_in_dirs(
    candidate_desktop_ids: &[String],
    app_dirs: &[PathBuf],
) -> Vec<DesktopEntryInfo> {
    let mut found = Vec::new();
    let mut seen_paths = HashSet::new();

    for desktop_id in candidate_desktop_ids {
        for dir in app_dirs {
            let candidate_path = dir.join(desktop_id);
            if candidate_path.is_file() && seen_paths.insert(candidate_path.clone()) {
                if let Ok(parsed) = parse_desktop_file(&candidate_path) {
                    found.push(parsed);
                }
            }
        }
    }

    found
}

/// Writes or updates a `.desktop` file atomically and idempotently without creating duplicates.
pub fn write_atomic_desktop_entry(dest: &Path, content: &str) -> Result<bool, String> {
    if let Ok(existing) = std::fs::read_to_string(dest) {
        if existing == content {
            return Ok(false);
        }
    }

    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| {
            format!(
                "Failed to create desktop applications directory '{}': {e}",
                parent.display()
            )
        })?;
    }

    let file_name = dest
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("app.desktop");
    let tmp_path = dest.with_file_name(format!(".{file_name}.tmp.{}", std::process::id()));

    std::fs::write(&tmp_path, content).map_err(|e| {
        format!(
            "Failed to write temporary desktop entry '{}': {e}",
            tmp_path.display()
        )
    })?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp_path, std::fs::Permissions::from_mode(0o644)).map_err(
            |e| {
                let _ = std::fs::remove_file(&tmp_path);
                format!(
                    "Failed to set permissions on desktop entry '{}': {e}",
                    tmp_path.display()
                )
            },
        )?;
    }

    std::fs::rename(&tmp_path, dest).map_err(|e| {
        let _ = std::fs::remove_file(&tmp_path);
        format!("Failed to finalize desktop entry '{}': {e}", dest.display())
    })?;

    Ok(true)
}
