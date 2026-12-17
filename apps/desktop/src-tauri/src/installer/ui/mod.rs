pub mod logo;
pub mod progress;
pub mod selection;
pub mod spinner;
pub mod theme;

/// Returns true when a Unicode scalar value occupies 2 cells in standard terminal grids.
fn is_wide_terminal_char(ch: char) -> bool {
    let cp = ch as u32;
    matches!(
        cp,
        0x1100..=0x115F
            | 0x2329..=0x232A
            | 0x2E80..=0x303E
            | 0x3040..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE10..=0xFE19
            | 0xFE30..=0xFE6F
            | 0xFF00..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x1F300..=0x1FAFF
            | 0x20000..=0x3FFFD
    )
}

/// Returns true when a Unicode scalar value is zero-width in terminal grids (combining/joiner/VS).
fn is_zero_width_terminal_char(ch: char) -> bool {
    if ch.is_control() {
        return true;
    }
    let cp = ch as u32;
    matches!(
        cp,
        0x0300..=0x036F
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x200B..=0x200F
            | 0x202A..=0x202E
            | 0x2060..=0x206F
            | 0x20D0..=0x20FF
            | 0xFE00..=0xFE0F
            | 0xFE20..=0xFE2F
    )
}

/// Computes terminal display column width for UTF-8 strings, ignoring ANSI CSI escape sequences.
pub fn terminal_display_width(text: &str) -> usize {
    let mut width = 0usize;
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            for seq_ch in chars.by_ref() {
                if ('@'..='~').contains(&seq_ch) {
                    break;
                }
            }
            continue;
        }
        if is_zero_width_terminal_char(ch) {
            continue;
        }
        width += if is_wide_terminal_char(ch) { 2 } else { 1 };
    }
    width
}

#[cfg(test)]
mod tests {
    use super::terminal_display_width;

    #[test]
    fn test_terminal_display_width_handles_symbols_ansi_and_cjk() {
        let notice = "▲ SECURITY NOTICE: THIRD-PARTY DISTRIBUTION DETECTED";
        assert_eq!(notice.len(), 54);
        assert_eq!(terminal_display_width(notice), 52);
        assert_eq!(terminal_display_width("\x1b[33m▲ Alert\x1b[0m"), 7);
        assert_eq!(terminal_display_width("a\u{0301}b"), 2);
        assert_eq!(terminal_display_width("中文"), 4);
    }
}
