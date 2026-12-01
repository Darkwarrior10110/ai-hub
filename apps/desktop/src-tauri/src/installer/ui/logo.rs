use super::theme::{TerminalTheme, CYBER_GRADIENT};

const FULL_LOGO: &[&str] = &[
    r"    █████╗ ██╗      ██╗  ██╗██╗   ██╗██████╗ ",
    r"   ██╔══██╗██║      ██║  ██║██║   ██║██╔══██╗",
    r"   ███████║██║█████╗███████║██║   ██║██████╔╝",
    r"   ██╔══██║██║╚════╝██╔══██║██║   ██║██╔══██╗",
    r"   ██║  ██║██║      ██║  ██║╚██████╔╝██████╔╝",
    r"   ╚═╝  ╚═╝╚═╝      ╚═╝  ╚═╝ ╚═════╝ ╚═════╝ ",
];

const COMPACT_LOGO: &[&str] = &[r"  ▄▀█ █   █░█ █░█ █▄▄", r"  █▀█ █ ▄ █▀█ █▄█ █▄█"];

const SUBTITLE_TAG: &str = "[ NEURAL INSTALLATION INTERFACE // v2.6 ]";
const TAGLINE: &str = "ENGINEERING WHAT COMES NEXT";

pub fn render_logo(theme: &TerminalTheme, term_width: u16) -> String {
    let mut out = String::new();
    out.push('\n');

    let is_compact = term_width > 0 && term_width < 50;
    let lines = if is_compact { COMPACT_LOGO } else { FULL_LOGO };

    for line in lines {
        let colored_line = theme.gradient(line, &CYBER_GRADIENT);
        out.push_str(&colored_line);
        out.push('\n');
    }

    out.push('\n');

    let divider_len = if is_compact { 36 } else { 47 };
    let divider_bar = "━".repeat(divider_len);
    let colored_divider = theme.gradient(&divider_bar, &CYBER_GRADIENT);

    let tag = theme.cyan(SUBTITLE_TAG);
    let tagline = theme.secondary(TAGLINE);

    out.push_str(&format!("   {}\n", tag));
    out.push_str(&format!("   {}\n", colored_divider));
    out.push_str(&format!("       {}\n", tagline));
    out.push('\n');

    out
}

pub fn render_section_divider(theme: &TerminalTheme, title: &str, width: usize) -> String {
    let bar_len = width.saturating_sub(title.len() + 6).max(4);
    let left = "━".repeat(3);
    let right = "━".repeat(bar_len);
    let left_grad = theme.gradient(&left, &CYBER_GRADIENT);
    let right_grad = theme.gradient(&right, &CYBER_GRADIENT);
    let title_styled = theme.cyan(&format!(" [ {} ] ", title));
    format!("{}{}{}\n", left_grad, title_styled, right_grad)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_logo_renders_full_and_compact() {
        let theme = TerminalTheme::plain();
        let full = render_logo(&theme, 80);
        assert!(full.contains("█████╗"));
        assert!(full.contains(SUBTITLE_TAG));
        assert!(full.contains(TAGLINE));

        let compact = render_logo(&theme, 40);
        assert!(compact.contains("▄▀█"));
        assert!(compact.contains(SUBTITLE_TAG));
    }

    #[test]
    fn test_section_divider() {
        let theme = TerminalTheme::plain();
        let div = render_section_divider(&theme, "STAGE 1", 50);
        assert!(div.contains("[ STAGE 1 ]"));
    }
}
