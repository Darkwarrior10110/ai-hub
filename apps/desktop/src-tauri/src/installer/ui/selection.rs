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

pub fn run_interactive_selection(
    catalog: &InstallerCatalog,
    theme: &TerminalTheme,
) -> UserSelection {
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

        print!("{}", rendered);
        let _ = io::stdout().flush();

        // Read keyboard events
        match event::read() {
            Ok(Event::Key(key)) if key.kind == KeyEventKind::Press => match key.code {
                KeyCode::Up | KeyCode::Char('k') | KeyCode::BackTab => {
                    if focus_idx == 0 {
                        focus_idx = specs.len().saturating_sub(1);
                    } else {
                        focus_idx = focus_idx.saturating_sub(1);
                    }
                }
                KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab => {
                    if focus_idx + 1 >= specs.len() {
                        focus_idx = 0;
                    } else {
                        focus_idx += 1;
                    }
                }
                KeyCode::Char(' ') | KeyCode::Char('x') | KeyCode::Char('X') => {
                    if focus_idx < selected.len() {
                        selected[focus_idx] = !selected[focus_idx];
                    }
                }
                KeyCode::Char('a') | KeyCode::Char('A') => {
                    for item in &mut selected {
                        *item = true;
                    }
                }
                KeyCode::Char('n') | KeyCode::Char('N') => {
                    for item in &mut selected {
                        *item = false;
                    }
                }
                KeyCode::Enter => {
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
                KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('Q') => {
                    drop(_guard);
                    println!();
                    return UserSelection::Cancel;
                }
                KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    drop(_guard);
                    println!();
                    return UserSelection::Cancel;
                }
                _ => {}
            },
            Ok(_) => {}
            Err(_) => {
                drop(_guard);
                return run_fallback_selection(catalog, theme);
            }
        }
    }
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
}
