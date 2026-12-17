use super::theme::{ColorMode, TerminalTheme, CYBER_GRADIENT};
use crate::{
    domain::provider::ProviderId,
    installer::{
        catalog::{InstallSource, InstallerCatalog, InstallerProviderSpec},
        selection::{parse_user_selection, UserSelection},
    },
};
use crossterm::{
    cursor::{Hide, MoveToColumn, MoveUp, Show},
    event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
    execute,
    terminal::{disable_raw_mode, enable_raw_mode},
};
use std::io::{self, BufRead, IsTerminal, Write};

struct RawModeGuard;

impl RawModeGuard {
    fn new() -> io::Result<Self> {
        enable_raw_mode()?;
        let _ = execute!(io::stdout(), Hide);
        Ok(Self)
    }
}

impl Drop for RawModeGuard {
    fn drop(&mut self) {
        let _ = execute!(io::stdout(), Show);
        let _ = disable_raw_mode();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SelectionKeyAction {
    MoveUp,
    MoveDown,
    Toggle,
    SelectAll,
    SelectNone,
    Confirm,
    Cancel,
    Ignore,
}

#[cfg(not(windows))]
fn classify_selection_key(key: crossterm::event::KeyEvent) -> SelectionKeyAction {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let alt = key.modifiers.contains(KeyModifiers::ALT);
    match key.code {
        KeyCode::Char('c') if ctrl => SelectionKeyAction::Cancel,
        KeyCode::Enter => SelectionKeyAction::Confirm,
        // In Linux raw mode, LF ('\n', ASCII 0x0a) and CR ('\r', ASCII 0x0d) may arrive as Ctrl+J / Ctrl+M.
        KeyCode::Char('\n') => SelectionKeyAction::Confirm,
        KeyCode::Char('j') | KeyCode::Char('m') if ctrl && !alt => SelectionKeyAction::Confirm,
        _ if ctrl || alt => SelectionKeyAction::Ignore,
        KeyCode::Up | KeyCode::Char('k') | KeyCode::BackTab => SelectionKeyAction::MoveUp,
        KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab => SelectionKeyAction::MoveDown,
        KeyCode::Char(' ') | KeyCode::Char('x') | KeyCode::Char('X') => SelectionKeyAction::Toggle,
        KeyCode::Char('a') | KeyCode::Char('A') => SelectionKeyAction::SelectAll,
        KeyCode::Char('n') | KeyCode::Char('N') => SelectionKeyAction::SelectNone,
        KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('Q') => SelectionKeyAction::Cancel,
        _ => SelectionKeyAction::Ignore,
    }
}

#[cfg(target_os = "windows")]
fn classify_selection_key(key: crossterm::event::KeyEvent) -> SelectionKeyAction {
    match key.code {
        KeyCode::Up | KeyCode::Char('k') | KeyCode::BackTab => SelectionKeyAction::MoveUp,
        KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab => SelectionKeyAction::MoveDown,
        KeyCode::Char(' ') | KeyCode::Char('x') | KeyCode::Char('X') => SelectionKeyAction::Toggle,
        KeyCode::Char('a') | KeyCode::Char('A') => SelectionKeyAction::SelectAll,
        KeyCode::Char('n') | KeyCode::Char('N') => SelectionKeyAction::SelectNone,
        KeyCode::Enter => SelectionKeyAction::Confirm,
        KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('Q') => SelectionKeyAction::Cancel,
        KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            SelectionKeyAction::Cancel
        }
        _ => SelectionKeyAction::Ignore,
    }
}

pub fn run_interactive_selection(
    catalog: &InstallerCatalog,
    theme: &TerminalTheme,
) -> UserSelection {
    run_interactive_selection_with(catalog, theme, event::read)
}

fn run_interactive_selection_with<F>(
    catalog: &InstallerCatalog,
    theme: &TerminalTheme,
    mut read_event: F,
) -> UserSelection
where
    F: FnMut() -> io::Result<Event>,
{
    // If not a terminal or in plain mode, fall back to line-based input
    if theme.mode == ColorMode::Plain || !io::stdout().is_terminal() || !io::stdin().is_terminal() {
        return run_fallback_selection(catalog, theme);
    }

    let specs = catalog.list();
    if specs.is_empty() {
        return UserSelection::Selected(Vec::new());
    }

    // Default: all providers checked
    let mut selected: Vec<bool> = vec![true; specs.len()];
    let mut focus_idx: usize = 0;

    let _guard = match RawModeGuard::new() {
        Ok(g) => g,
        Err(_) => return run_fallback_selection(catalog, theme),
    };

    let mut last_line_count = 0;

    loop {
        let rendered = format_selection_box(catalog, &selected, focus_idx, theme);
        let line_count = rendered.lines().count();

        if last_line_count > 0 {
            let _ = execute!(
                io::stdout(),
                MoveUp(last_line_count as u16),
                MoveToColumn(0)
            );
        }
        last_line_count = line_count;

        print!("{}", rendered_output(&rendered));
        let _ = io::stdout().flush();

        // Read keyboard events
        match read_event() {
            Ok(Event::Key(key)) if key.kind == KeyEventKind::Press => {
                match classify_selection_key(key) {
                    SelectionKeyAction::MoveUp => {
                        if focus_idx == 0 {
                            focus_idx = specs.len().saturating_sub(1);
                        } else {
                            focus_idx = focus_idx.saturating_sub(1);
                        }
                    }
                    SelectionKeyAction::MoveDown => {
                        if focus_idx + 1 >= specs.len() {
                            focus_idx = 0;
                        } else {
                            focus_idx += 1;
                        }
                    }
                    SelectionKeyAction::Toggle => {
                        if focus_idx < selected.len() {
                            selected[focus_idx] = !selected[focus_idx];
                        }
                    }
                    SelectionKeyAction::SelectAll => {
                        selected.fill(true);
                    }
                    SelectionKeyAction::SelectNone => {
                        selected.fill(false);
                    }
                    SelectionKeyAction::Confirm => {
                        drop(_guard);
                        println!();
                        let result: Vec<ProviderId> = specs
                            .iter()
                            .enumerate()
                            .filter(|(i, _)| selected[*i])
                            .map(|(_, s)| s.id)
                            .collect();
                        return UserSelection::Selected(result);
                    }
                    SelectionKeyAction::Cancel => {
                        drop(_guard);
                        println!();
                        return UserSelection::Cancel;
                    }
                    SelectionKeyAction::Ignore => {}
                }
            }
            Ok(_) => {}
            Err(_) => {
                drop(_guard);
                return run_fallback_selection(catalog, theme);
            }
        }
    }
}

/// Formats a selection frame for raw-mode terminal output on non-Windows platforms
/// where `enable_raw_mode()` disables `OPOST`/`ONLCR` LF->CRLF translation.
#[cfg(not(windows))]
fn format_raw_mode_frame(rendered: &str) -> String {
    let mut out = String::with_capacity(rendered.len() + 32);
    let mut prev_cr = false;
    for ch in rendered.chars() {
        if ch == '\n' && !prev_cr {
            out.push_str("\r\n");
        } else {
            out.push(ch);
        }
        prev_cr = ch == '\r';
    }
    out
}

#[cfg(not(windows))]
fn rendered_output(rendered: &str) -> std::borrow::Cow<'_, str> {
    std::borrow::Cow::Owned(format_raw_mode_frame(rendered))
}

#[cfg(windows)]
fn rendered_output(rendered: &str) -> std::borrow::Cow<'_, str> {
    std::borrow::Cow::Borrowed(rendered)
}

pub fn format_selection_box(
    catalog: &InstallerCatalog,
    selected: &[bool],
    focus_idx: usize,
    theme: &TerminalTheme,
) -> String {
    let mut out = String::new();
    let specs = catalog.list();
    let box_width = 68;

    let border_top = theme.gradient(&format!("╭{}╮", "─".repeat(box_width)), &CYBER_GRADIENT);
    let border_mid = theme.gradient(&format!("├{}┤", "─".repeat(box_width)), &CYBER_GRADIENT);
    let border_bot = theme.gradient(&format!("╰{}╯", "─".repeat(box_width)), &CYBER_GRADIENT);
    let v_border = theme.cyan("│");

    out.push_str(&border_top);
    out.push('\n');

    // Title
    let title_str = "SELECT AI PROVIDERS";
    let title_pad_left = (box_width.saturating_sub(title_str.len())) / 2;
    let title_pad_right = box_width.saturating_sub(title_str.len() + title_pad_left);
    let title_line = format!(
        "{}{}{}{}{}\n",
        v_border,
        " ".repeat(title_pad_left),
        theme.gradient(title_str, &CYBER_GRADIENT),
        " ".repeat(title_pad_right),
        v_border
    );
    out.push_str(&title_line);
    out.push_str(&border_mid);
    out.push('\n');

    // Empty padding row
    out.push_str(&format!(
        "{}{}{}\n",
        v_border,
        " ".repeat(box_width),
        v_border
    ));

    // Rows
    for (i, spec) in specs.iter().enumerate() {
        let is_focused = i == focus_idx;
        let is_checked = selected.get(i).copied().unwrap_or(false);

        let pointer = if is_focused {
            theme.cyan("►")
        } else {
            " ".to_string()
        };

        let checkmark = if is_checked {
            theme.green("[x]")
        } else {
            theme.secondary("[ ]")
        };

        let raw_name = format!("{:<12}", spec.display_name);
        let name = if is_focused {
            theme.gradient(&raw_name, &CYBER_GRADIENT)
        } else {
            theme.main(&raw_name)
        };

        let (raw_source, raw_badge, source_col, badge_col) = source_info(spec);
        let padded_source = format!("{:<24}", raw_source);
        let styled_source = theme.color(&padded_source, source_col);
        let styled_badge = theme.color(raw_badge, badge_col);

        // Visible length breakdown:
        // "  " (2) + pointer (1) + " " (1) + checkmark (3) + " " (1) + name (12) + "  " (2) + source (24) + " " (1) + badge (raw_badge.len())
        let visible_len = 2 + 1 + 1 + 3 + 1 + 12 + 2 + 24 + 1 + raw_badge.len();
        let pad_len = box_width.saturating_sub(visible_len);

        out.push_str(&format!(
            "{}  {} {} {}  {} {}{}{}\n",
            v_border,
            pointer,
            checkmark,
            name,
            styled_source,
            styled_badge,
            " ".repeat(pad_len),
            v_border
        ));
    }

    // Empty padding row
    out.push_str(&format!(
        "{}{}{}\n",
        v_border,
        " ".repeat(box_width),
        v_border
    ));
    out.push_str(&border_mid);
    out.push('\n');

    // Footer info
    let selected_count = selected.iter().filter(|&&b| b).count();
    let count_text = format!("Selected: {} / {}", selected_count, specs.len());
    let count_styled = theme.cyan(&count_text);
    let count_pad = box_width.saturating_sub(count_text.len() + 2);
    out.push_str(&format!(
        "{}  {}{}{}\n",
        v_border,
        count_styled,
        " ".repeat(count_pad),
        v_border
    ));

    let nav_text = "SPACE: Select  ENTER: Continue  A: All  N: None  Q: Quit";
    let nav_styled = theme.secondary(nav_text);
    let nav_pad = box_width.saturating_sub(nav_text.len() + 2);
    out.push_str(&format!(
        "{}  {}{}{}\n",
        v_border,
        nav_styled,
        " ".repeat(nav_pad),
        v_border
    ));

    out.push_str(&border_bot);
    out.push('\n');

    out
}

#[cfg(target_os = "windows")]
fn source_info(
    spec: &InstallerProviderSpec,
) -> (
    &'static str,
    &'static str,
    super::theme::Color,
    super::theme::Color,
) {
    use super::theme::{ELECTRIC_CYAN, SECONDARY_TEXT, SUCCESS_GREEN, WARNING_AMBER};
    match &spec.windows_source {
        Some(InstallSource::MicrosoftStore { .. }) => (
            "Microsoft Store",
            "[Official Store]",
            SECONDARY_TEXT,
            ELECTRIC_CYAN,
        ),
        Some(InstallSource::PageResolvedDownload { .. }) => (
            "Official Google Source",
            "[Official Google]",
            SECONDARY_TEXT,
            SUCCESS_GREEN,
        ),
        Some(InstallSource::DirectDownload {
            is_third_party: true,
            ..
        }) => (
            "Third-party Executable",
            "[Community Dist]",
            WARNING_AMBER,
            WARNING_AMBER,
        ),
        Some(InstallSource::DirectDownload { .. }) => (
            "Direct Download",
            "[Verified Direct]",
            SECONDARY_TEXT,
            SUCCESS_GREEN,
        ),
        _ => (
            "System Package",
            "[Standard]",
            SECONDARY_TEXT,
            SECONDARY_TEXT,
        ),
    }
}

#[cfg(not(windows))]
fn source_info(
    spec: &InstallerProviderSpec,
) -> (
    &'static str,
    &'static str,
    super::theme::Color,
    super::theme::Color,
) {
    use super::theme::{ELECTRIC_CYAN, SECONDARY_TEXT, SUCCESS_GREEN, WARNING_AMBER};
    match &spec.linux_source {
        Some(InstallSource::LinuxPackage { method, .. }) if method == "apt" => (
            "Official Anthropic APT",
            "[Official Beta]",
            SECONDARY_TEXT,
            SUCCESS_GREEN,
        ),
        Some(InstallSource::LinuxPackage { method, .. }) if method == "snap:edge" => (
            "Snap Store (--edge)",
            "[Community Edge]",
            WARNING_AMBER,
            WARNING_AMBER,
        ),
        Some(InstallSource::LinuxPackage { method, .. }) if method == "snap" => (
            "Snap Store",
            "[Snap Package]",
            SECONDARY_TEXT,
            ELECTRIC_CYAN,
        ),
        Some(InstallSource::DirectDownload {
            is_third_party: true,
            ..
        }) => (
            "AppImage Download",
            "[Community AppImage]",
            WARNING_AMBER,
            WARNING_AMBER,
        ),
        Some(InstallSource::DirectDownload { .. }) => (
            "Direct Download",
            "[Verified Direct]",
            SECONDARY_TEXT,
            SUCCESS_GREEN,
        ),
        _ => (
            "Linux Package",
            "[Standard]",
            SECONDARY_TEXT,
            SECONDARY_TEXT,
        ),
    }
}

pub fn run_fallback_selection(catalog: &InstallerCatalog, theme: &TerminalTheme) -> UserSelection {
    println!("{}", theme.cyan("Available AI desktop providers:"));
    println!();
    for (i, spec) in catalog.list().iter().enumerate() {
        let (raw_source, raw_badge, s_col, b_col) = source_info(spec);
        let s_styled = theme.color(raw_source, s_col);
        let b_styled = theme.color(raw_badge, b_col);
        println!(
            "  [{}] {:<12} - {} {} ({})",
            i + 1,
            spec.display_name,
            s_styled,
            b_styled,
            spec.vendor
        );
    }
    let all_opt = catalog.len() + 1;
    println!("  [{all_opt}] All providers");
    println!();
    print!(
        "{}",
        theme.cyan("Enter selections (e.g. 1,3,4 or 'all', 'q' to cancel): ")
    );
    let _ = io::stdout().flush();

    let stdin = io::stdin();
    let mut line = String::new();
    if stdin.lock().read_line(&mut line).is_err() {
        eprintln!("Failed to read standard input.");
        return UserSelection::Cancel;
    }

    match parse_user_selection(&line, catalog) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("\nSelection error: {e}");
            UserSelection::Cancel
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_selection_box_renders_all_providers() {
        let catalog = InstallerCatalog::new();
        assert_eq!(catalog.len(), 6, "Catalog must contain exactly 6 providers");
        let selected = vec![true; catalog.len()];
        let theme = TerminalTheme::plain();
        let rendered = format_selection_box(&catalog, &selected, 0, &theme);

        assert!(rendered.contains("SELECT AI PROVIDERS"));
        assert!(rendered.contains("ChatGPT"));
        assert!(rendered.contains("Claude"));
        assert!(rendered.contains("Gemini"));
        assert!(rendered.contains("Grok"));
        assert!(rendered.contains("Perplexity"));
        assert!(rendered.contains("Kimi"));
        assert!(rendered.contains("[x]"));

        // Verify all lines in the box have matching borders
        for line in rendered.lines() {
            if line.contains('│') {
                assert!(line.starts_with('│') && line.ends_with('│'));
                assert_eq!(line.chars().count(), 68 + 2);
            }
        }
    }

    #[test]
    fn test_kimi_selection_and_parsing_variations() {
        let catalog = InstallerCatalog::new();

        // 1. Select Kimi by name
        let sel = parse_user_selection("kimi", &catalog).expect("parse kimi");
        assert_eq!(sel, UserSelection::Selected(vec![ProviderId::Kimi]));

        // 2. Select Kimi by 1-based index (6)
        let sel_num = parse_user_selection("6", &catalog).expect("parse 6");
        assert_eq!(sel_num, UserSelection::Selected(vec![ProviderId::Kimi]));

        // 3. Multi-selection containing Kimi
        let sel_multi = parse_user_selection("chatgpt, kimi", &catalog).expect("parse multi");
        assert_eq!(
            sel_multi,
            UserSelection::Selected(vec![ProviderId::ChatGPT, ProviderId::Kimi])
        );

        // 4. Select-all contains all 6 providers including Kimi
        let sel_all = parse_user_selection("all", &catalog).expect("parse all");
        match sel_all {
            UserSelection::Selected(ids) => {
                assert_eq!(ids.len(), 6);
                assert!(ids.contains(&ProviderId::Kimi));
            }
            _ => panic!("Expected Selected for 'all'"),
        }
    }

    #[test]
    fn test_format_selection_box_focus_and_uncheck() {
        let catalog = InstallerCatalog::new();
        let mut selected = vec![true; catalog.len()];
        selected[0] = false;
        let theme = TerminalTheme::true_color();
        let rendered = format_selection_box(&catalog, &selected, 1, &theme);

        assert!(rendered.contains("[ ]"));
        assert!(rendered.contains("►"));
    }

    #[cfg(not(windows))]
    #[test]
    fn test_classify_selection_key_handles_linux_raw_mode_enter_and_ctrl_guards() {
        use crossterm::event::KeyEvent;

        assert_eq!(
            classify_selection_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
            SelectionKeyAction::Confirm
        );
        // Raw-mode LF ('\n', ASCII 0x0a) arrives as Ctrl+J and must confirm rather than moving down.
        assert_eq!(
            classify_selection_key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::CONTROL)),
            SelectionKeyAction::Confirm
        );
        assert_eq!(
            classify_selection_key(KeyEvent::new(KeyCode::Char('m'), KeyModifiers::CONTROL)),
            SelectionKeyAction::Confirm
        );
        assert_eq!(
            classify_selection_key(KeyEvent::new(KeyCode::Char('\n'), KeyModifiers::NONE)),
            SelectionKeyAction::Confirm
        );
        assert_eq!(
            classify_selection_key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE)),
            SelectionKeyAction::MoveDown
        );
        assert_eq!(
            classify_selection_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)),
            SelectionKeyAction::Cancel
        );
        assert_eq!(
            classify_selection_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL)),
            SelectionKeyAction::Ignore
        );
        assert_eq!(
            classify_selection_key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::CONTROL)),
            SelectionKeyAction::Ignore
        );
    }

    #[cfg(not(windows))]
    #[test]
    fn test_format_raw_mode_frame_normalizes_lf_to_crlf_idempotently() {
        let input = "╭──╮\n│hi│\r\n╰──╯\n";
        let out = format_raw_mode_frame(input);
        assert_eq!(out, "╭──╮\r\n│hi│\r\n╰──╯\r\n");
    }

    #[cfg(all(test, not(windows)))]
    #[test]
    fn test_linux_pty_raw_mode_crlf_redraw_and_termios_restore() {
        use std::ffi::CString;
        use std::os::unix::process::CommandExt;
        use std::process::Command;
        use std::time::{Duration, Instant};

        fn assert_termios_restored() {
            let mut after: libc::termios = unsafe { std::mem::zeroed() };
            assert_eq!(unsafe { libc::tcgetattr(0, &mut after) }, 0);
            assert_ne!(after.c_oflag & libc::OPOST, 0, "OPOST must be restored");
            assert_ne!(after.c_lflag & libc::ICANON, 0, "ICANON must be restored");
            assert_ne!(after.c_lflag & libc::ECHO, 0, "ECHO must be restored");
        }

        if let Ok(mode) = std::env::var("AI_HUB_PTY_CHILD_MODE") {
            let catalog = InstallerCatalog::new();
            let theme = TerminalTheme::true_color();
            match mode.as_str() {
                "confirm" => {
                    let sel = run_interactive_selection(&catalog, &theme);
                    assert_termios_restored();
                    match sel {
                        UserSelection::Selected(ids) => assert_eq!(ids.len(), 6),
                        other => panic!("Expected 6 selected providers, got {:?}", other),
                    }
                }
                "cancel" => {
                    let sel = run_interactive_selection(&catalog, &theme);
                    assert_termios_restored();
                    assert_eq!(sel, UserSelection::Cancel);
                }
                "error" => {
                    let mut saw_raw_before_err = false;
                    let sel = run_interactive_selection_with(&catalog, &theme, || {
                        let mut active: libc::termios = unsafe { std::mem::zeroed() };
                        if unsafe { libc::tcgetattr(0, &mut active) } == 0
                            && (active.c_oflag & libc::OPOST) == 0
                            && (active.c_lflag & (libc::ICANON | libc::ECHO)) == 0
                        {
                            saw_raw_before_err = true;
                        }
                        Err(io::Error::new(
                            io::ErrorKind::BrokenPipe,
                            "simulated pty read failure",
                        ))
                    });
                    assert!(
                        saw_raw_before_err,
                        "Raw mode must be active before event read error"
                    );
                    assert_termios_restored();
                    assert_eq!(sel, UserSelection::Cancel);

                    // Verify RawModeGuard::drop restores cooked flags on panic unwind.
                    let panic_res = std::panic::catch_unwind(|| {
                        let _g = RawModeGuard::new().expect("enable raw mode");
                        panic!("simulated render error");
                    });
                    assert!(panic_res.is_err());
                    assert_termios_restored();
                }
                other => panic!("Unknown AI_HUB_PTY_CHILD_MODE: {other}"),
            }
            return;
        }

        fn assert_no_bare_lf(bytes: &[u8]) {
            for (idx, &b) in bytes.iter().enumerate() {
                if b == b'\n' {
                    assert!(
                        idx > 0 && bytes[idx - 1] == b'\r',
                        "Found bare LF byte at offset {idx} in raw-mode PTY output: {:?}",
                        String::from_utf8_lossy(
                            &bytes[idx.saturating_sub(24)..(idx + 24).min(bytes.len())]
                        )
                    );
                }
            }
        }

        fn find_marker(haystack: &[u8], marker: &[u8]) -> Option<usize> {
            haystack.windows(marker.len()).position(|w| w == marker)
        }

        fn open_cooked_pty() -> (libc::c_int, libc::c_int, CString) {
            let mut master: libc::c_int = -1;
            let mut slave: libc::c_int = -1;
            let mut ws = libc::winsize {
                ws_row: 30,
                ws_col: 113,
                ws_xpixel: 0,
                ws_ypixel: 0,
            };
            let mut name_buf = vec![0 as libc::c_char; 256];
            let rc = unsafe {
                libc::openpty(
                    &mut master,
                    &mut slave,
                    name_buf.as_mut_ptr(),
                    std::ptr::null(),
                    &mut ws,
                )
            };
            assert_eq!(
                rc,
                0,
                "libc::openpty failed: {}",
                io::Error::last_os_error()
            );

            // Keep master out of child after exec; attach child cleanly in pre_exec.
            unsafe {
                let flags = libc::fcntl(master, libc::F_GETFD);
                if flags >= 0 {
                    libc::fcntl(master, libc::F_SETFD, flags | libc::FD_CLOEXEC);
                }
            }

            let mut t: libc::termios = unsafe { std::mem::zeroed() };
            assert_eq!(unsafe { libc::tcgetattr(slave, &mut t) }, 0);
            t.c_oflag |= libc::OPOST | libc::ONLCR;
            t.c_lflag |= libc::ICANON | libc::ECHO | libc::ISIG;
            assert_eq!(unsafe { libc::tcsetattr(slave, libc::TCSANOW, &t) }, 0);

            let cstr = unsafe { std::ffi::CStr::from_ptr(name_buf.as_ptr()) }.to_owned();
            (master, slave, cstr)
        }

        fn spawn_pty_child(slave: libc::c_int, mode: &str) -> std::process::Child {
            let exe = std::env::current_exe().expect("current_exe");
            let mut cmd = Command::new(exe);
            cmd.arg("--exact")
                .arg("installer::ui::selection::tests::test_linux_pty_raw_mode_crlf_redraw_and_termios_restore")
                .arg("--nocapture")
                .env("AI_HUB_PTY_CHILD_MODE", mode)
                .env("TERM", "xterm-256color")
                .env("COLORTERM", "truecolor");
            unsafe {
                cmd.pre_exec(move || {
                    if libc::setsid() == -1 {
                        return Err(io::Error::last_os_error());
                    }
                    libc::ioctl(slave, libc::TIOCSCTTY, 0);
                    if libc::dup2(slave, 0) == -1
                        || libc::dup2(slave, 1) == -1
                        || libc::dup2(slave, 2) == -1
                    {
                        return Err(io::Error::last_os_error());
                    }
                    if slave > 2 {
                        libc::close(slave);
                    }
                    Ok(())
                });
            }
            cmd.spawn().expect("spawn PTY test child")
        }

        fn read_pty_until(
            master: libc::c_int,
            buf: &mut Vec<u8>,
            start_offset: usize,
            marker: &[u8],
            timeout: Duration,
        ) {
            let start = Instant::now();
            let mut chunk = [0u8; 4096];
            while find_marker(&buf[start_offset..], marker).is_none() {
                let remaining = timeout.saturating_sub(start.elapsed());
                assert!(
                    !remaining.is_zero(),
                    "Timed out waiting for {:?} in PTY output:\n{}",
                    String::from_utf8_lossy(marker),
                    String::from_utf8_lossy(buf)
                );
                let mut pfd = libc::pollfd {
                    fd: master,
                    events: libc::POLLIN,
                    revents: 0,
                };
                let prc = unsafe {
                    libc::poll(&mut pfd, 1, remaining.as_millis().min(200) as libc::c_int)
                };
                if prc > 0 && (pfd.revents & libc::POLLIN) != 0 {
                    let n = unsafe {
                        libc::read(master, chunk.as_mut_ptr() as *mut libc::c_void, chunk.len())
                    };
                    if n > 0 {
                        buf.extend_from_slice(&chunk[..n as usize]);
                    } else if n == 0 {
                        break;
                    }
                }
            }
        }

        fn read_slave_termios(pts_path: &CString) -> libc::termios {
            let fd = unsafe { libc::open(pts_path.as_ptr(), libc::O_RDONLY | libc::O_NOCTTY) };
            assert!(
                fd >= 0,
                "open {:?} failed: {}",
                pts_path,
                io::Error::last_os_error()
            );
            let mut t: libc::termios = unsafe { std::mem::zeroed() };
            let rc = unsafe { libc::tcgetattr(fd, &mut t) };
            unsafe { libc::close(fd) };
            assert_eq!(rc, 0, "tcgetattr on slave pts failed");
            t
        }

        fn wait_child_ok(child: &mut std::process::Child) {
            let start = Instant::now();
            loop {
                match child.try_wait().expect("try_wait") {
                    Some(status) => {
                        assert!(status.success(), "PTY child failed with status {status}");
                        return;
                    }
                    None if start.elapsed() >= Duration::from_secs(8) => {
                        let _ = child.kill();
                        let _ = child.wait();
                        panic!("Timed out waiting for PTY child process");
                    }
                    None => std::thread::sleep(Duration::from_millis(20)),
                }
            }
        }

        // --- Subtest 1: Interactive render, live raw mode check, 'j' cursor-up + redraw, '\n' confirm, termios restore ---
        {
            let (master, slave, pts_path) = open_cooked_pty();
            let mut child = spawn_pty_child(slave, "confirm");
            unsafe { libc::close(slave) };

            let mut captured = Vec::new();
            read_pty_until(
                master,
                &mut captured,
                0,
                "╯\x1b[0m\r\n".as_bytes(),
                Duration::from_secs(8),
            );
            let raw_start = find_marker(&captured, b"\x1b[?25l")
                .expect("Expected cursor-hide sequence on raw-mode entry");
            assert!(
                captured[raw_start..]
                    .windows(b"Q: Quit".len())
                    .any(|w| w == b"Q: Quit"),
                "Expected full selection frame before waiting for key"
            );

            let active_t = read_slave_termios(&pts_path);
            assert_eq!(
                active_t.c_oflag & libc::OPOST,
                0,
                "Expected OPOST disabled while raw mode is active"
            );
            assert_eq!(
                active_t.c_lflag & (libc::ICANON | libc::ECHO),
                0,
                "Expected ICANON|ECHO disabled while raw mode is active"
            );

            assert!(
                captured[raw_start..]
                    .windows(b"\r\n".len())
                    .any(|w| w == b"\r\n"),
                "Expected CRLF line endings in rendered raw-mode selection frame"
            );
            assert_no_bare_lf(&captured[raw_start..]);

            // Send 'j' to move focus from ChatGPT (row 0) to Claude (row 1) and force ANSI redraw.
            let frame1_len = captured.len();
            assert_eq!(
                unsafe { libc::write(master, b"j".as_ptr() as *const libc::c_void, 1) },
                1
            );
            read_pty_until(
                master,
                &mut captured,
                frame1_len,
                "╯\x1b[0m\r\n".as_bytes(),
                Duration::from_secs(8),
            );
            let frame2 = &captured[frame1_len..];
            let frame2_str = String::from_utf8_lossy(frame2);
            assert!(
                frame2_str.contains("\x1b[15A")
                    && (frame2_str.contains("\x1b[1G") || frame2_str.contains("\x1b[G")),
                "Expected MoveUp(15) + MoveToColumn(0) ANSI redraw sequence in frame 2, got:\n{frame2_str}"
            );
            assert!(
                frame2_str.contains("\r\n"),
                "Expected CRLF in redrawn frame 2"
            );
            assert_no_bare_lf(frame2);

            // Send raw LF ('\n') to confirm selection and verify exit restores cursor & cooked mode.
            let frame2_end = captured.len();
            assert_eq!(
                unsafe { libc::write(master, b"\n".as_ptr() as *const libc::c_void, 1) },
                1
            );
            read_pty_until(
                master,
                &mut captured,
                frame2_end,
                b"\x1b[?25h",
                Duration::from_secs(8),
            );
            wait_child_ok(&mut child);
            let final_t = read_slave_termios(&pts_path);
            assert_ne!(final_t.c_oflag & libc::OPOST, 0);
            assert_ne!(final_t.c_lflag & (libc::ICANON | libc::ECHO), 0);
            unsafe { libc::close(master) };
        }

        // --- Subtest 2: Cancel ('q') restores terminal mode ---
        {
            let (master, slave, pts_path) = open_cooked_pty();
            let mut child = spawn_pty_child(slave, "cancel");
            unsafe { libc::close(slave) };

            let mut captured = Vec::new();
            read_pty_until(
                master,
                &mut captured,
                0,
                "╯\x1b[0m\r\n".as_bytes(),
                Duration::from_secs(8),
            );
            let raw_start = find_marker(&captured, b"\x1b[?25l").expect("Hide cursor marker");
            assert_no_bare_lf(&captured[raw_start..]);
            let after_frame = captured.len();
            assert_eq!(
                unsafe { libc::write(master, b"q".as_ptr() as *const libc::c_void, 1) },
                1
            );
            read_pty_until(
                master,
                &mut captured,
                after_frame,
                b"\x1b[?25h",
                Duration::from_secs(8),
            );
            wait_child_ok(&mut child);
            let final_t = read_slave_termios(&pts_path);
            assert_ne!(final_t.c_oflag & libc::OPOST, 0);
            assert_ne!(final_t.c_lflag & (libc::ICANON | libc::ECHO), 0);
            unsafe { libc::close(master) };
        }

        // --- Subtest 3: Error paths (event::read() Err fallback + RawModeGuard unwind/drop) restore terminal mode ---
        {
            let (master, slave, pts_path) = open_cooked_pty();
            let mut child = spawn_pty_child(slave, "error");
            unsafe { libc::close(slave) };

            let mut captured = Vec::new();
            read_pty_until(
                master,
                &mut captured,
                0,
                "╯\x1b[0m\r\n".as_bytes(),
                Duration::from_secs(8),
            );
            let raw_start = find_marker(&captured, b"\x1b[?25l").expect("Hide cursor marker");
            assert_no_bare_lf(&captured[raw_start..]);
            let after_frame = captured.len();
            assert_eq!(
                unsafe { libc::write(master, b"q\n".as_ptr() as *const libc::c_void, 2) },
                2
            );
            read_pty_until(
                master,
                &mut captured,
                after_frame,
                b"\x1b[?25h",
                Duration::from_secs(8),
            );
            wait_child_ok(&mut child);
            let final_t = read_slave_termios(&pts_path);
            assert_ne!(final_t.c_oflag & libc::OPOST, 0);
            assert_ne!(final_t.c_lflag & (libc::ICANON | libc::ECHO), 0);
            unsafe { libc::close(master) };
        }
    }
}
