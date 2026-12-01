use std::io::IsTerminal;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Color {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    pub const fn from_hex(hex: u32) -> Self {
        Self {
            r: ((hex >> 16) & 0xFF) as u8,
            g: ((hex >> 8) & 0xFF) as u8,
            b: (hex & 0xFF) as u8,
        }
    }

    pub fn interpolate(c1: Color, c2: Color, t: f32) -> Color {
        let t = t.clamp(0.0, 1.0);
        let r = (c1.r as f32 + (c2.r as f32 - c1.r as f32) * t).round() as u8;
        let g = (c1.g as f32 + (c2.g as f32 - c1.g as f32) * t).round() as u8;
        let b = (c1.b as f32 + (c2.b as f32 - c1.b as f32) * t).round() as u8;
        Color { r, g, b }
    }

    pub fn to_ansi16_code(self) -> u8 {
        // Map RGB to standard 16-color ANSI code (30-37 or 90-97)
        // Check primary cyberpunk hues
        if self.g > 200 && self.r < 100 && self.b > 200 {
            96 // Bright Cyan
        } else if self.r > 200 && self.g < 100 && self.b > 180 {
            95 // Bright Magenta
        } else if self.r > 200 && self.g < 80 && self.b < 100 {
            91 // Bright Red
        } else if self.g > 200 && self.r < 100 {
            92 // Bright Green
        } else if self.r > 200 && self.g > 150 && self.b < 80 {
            93 // Bright Yellow / Amber
        } else if self.b > 200 && self.r < 100 {
            94 // Bright Blue
        } else if self.r > 100 && self.b > 180 {
            35 // Magenta / Purple
        } else if self.r > 200 && self.g > 200 && self.b > 200 {
            97 // Bright White
        } else if self.r < 150 && self.g < 160 && self.b < 190 {
            90 // Bright Black / Gray
        } else {
            37 // Default White
        }
    }
}

// Visual Identity — AI-Hub Cyberpunk Palette
pub const ELECTRIC_CYAN: Color = Color::rgb(0x00, 0xF5, 0xFF);
pub const NEON_BLUE: Color = Color::rgb(0x16, 0x8B, 0xFF);
pub const CYBER_PURPLE: Color = Color::rgb(0x8B, 0x5C, 0xF6);
pub const NEON_MAGENTA: Color = Color::rgb(0xFF, 0x00, 0xE5);
pub const ELECTRIC_PINK: Color = Color::rgb(0xFF, 0x3C, 0xAC);
pub const SUCCESS_GREEN: Color = Color::rgb(0x39, 0xFF, 0x88);
pub const WARNING_AMBER: Color = Color::rgb(0xFF, 0xB0, 0x00);
pub const ERROR_RED: Color = Color::rgb(0xFF, 0x36, 0x5E);
pub const SECONDARY_TEXT: Color = Color::rgb(0x8B, 0x9B, 0xB4);
pub const MAIN_TEXT: Color = Color::rgb(0xEA, 0xF6, 0xFF);

pub const CYBER_GRADIENT: [Color; 4] = [ELECTRIC_CYAN, NEON_BLUE, CYBER_PURPLE, NEON_MAGENTA];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorMode {
    TrueColor,
    StandardAnsi,
    Plain,
}

#[derive(Debug, Clone)]
pub struct TerminalTheme {
    pub mode: ColorMode,
}

impl Default for TerminalTheme {
    fn default() -> Self {
        Self::detect()
    }
}

impl TerminalTheme {
    pub fn detect() -> Self {
        let is_tty = std::io::stdout().is_terminal();
        if !is_tty {
            return Self {
                mode: ColorMode::Plain,
            };
        }

        if std::env::var_os("NO_COLOR").is_some()
            || std::env::var("TERM").map(|t| t == "dumb").unwrap_or(false)
        {
            return Self {
                mode: ColorMode::Plain,
            };
        }

        // Try to enable VT processing on Windows
        #[cfg(windows)]
        let vt_enabled = enable_windows_vt_mode();
        #[cfg(not(windows))]
        let vt_enabled = true;

        if !vt_enabled {
            return Self {
                mode: ColorMode::Plain,
            };
        }

        // Check if true-color is supported
        let colorterm = std::env::var("COLORTERM").unwrap_or_default();
        let is_truecolor = colorterm == "truecolor"
            || colorterm == "24bit"
            || std::env::var_os("WT_SESSION").is_some() // Windows Terminal supports 24-bit TrueColor
            || cfg!(windows); // Modern Windows 10/11 conhost v2 supports 24-bit TrueColor when VT is active

        if is_truecolor {
            Self {
                mode: ColorMode::TrueColor,
            }
        } else {
            Self {
                mode: ColorMode::StandardAnsi,
            }
        }
    }

    pub fn plain() -> Self {
        Self {
            mode: ColorMode::Plain,
        }
    }

    pub fn true_color() -> Self {
        Self {
            mode: ColorMode::TrueColor,
        }
    }

    pub fn standard_ansi() -> Self {
        Self {
            mode: ColorMode::StandardAnsi,
        }
    }

    pub fn color(&self, text: &str, color: Color) -> String {
        match self.mode {
            ColorMode::Plain => text.to_string(),
            ColorMode::TrueColor => {
                format!(
                    "\x1b[38;2;{};{};{}m{}\x1b[0m",
                    color.r, color.g, color.b, text
                )
            }
            ColorMode::StandardAnsi => {
                format!("\x1b[{}m{}\x1b[0m", color.to_ansi16_code(), text)
            }
        }
    }

    pub fn gradient(&self, text: &str, palette: &[Color]) -> String {
        if text.is_empty() {
            return String::new();
        }
        match self.mode {
            ColorMode::Plain => text.to_string(),
            ColorMode::TrueColor => {
                let chars: Vec<char> = text.chars().collect();
                let len = chars.len();
                if len <= 1 || palette.len() < 2 {
                    return self.color(text, palette.first().copied().unwrap_or(ELECTRIC_CYAN));
                }

                let num_segments = palette.len().saturating_sub(1).max(1);
                let mut out = String::with_capacity(text.len() * 20);

                for (i, &ch) in chars.iter().enumerate() {
                    let progress = i as f32 / (len - 1) as f32;
                    let segment_float = progress * num_segments as f32;
                    let segment_idx = (segment_float.floor() as usize).min(palette.len() - 2);
                    let segment_t = segment_float - segment_idx as f32;

                    let c1 = palette[segment_idx];
                    let c2 = palette[segment_idx + 1];
                    let interpolated = Color::interpolate(c1, c2, segment_t);

                    out.push_str(&format!(
                        "\x1b[38;2;{};{};{}m{}\x1b[0m",
                        interpolated.r, interpolated.g, interpolated.b, ch
                    ));
                }
                out
            }
            ColorMode::StandardAnsi => {
                let chars: Vec<char> = text.chars().collect();
                let len = chars.len();
                if len <= 1 || palette.len() < 2 {
                    return self.color(text, palette.first().copied().unwrap_or(ELECTRIC_CYAN));
                }

                let num_segments = palette.len().saturating_sub(1).max(1);
                let mut out = String::with_capacity(text.len() * 12);

                for (i, &ch) in chars.iter().enumerate() {
                    let progress = i as f32 / (len - 1) as f32;
                    let segment_float = progress * num_segments as f32;
                    let segment_idx = (segment_float.floor() as usize).min(palette.len() - 2);
                    let segment_t = segment_float - segment_idx as f32;

                    let c1 = palette[segment_idx];
                    let c2 = palette[segment_idx + 1];
                    let interpolated = Color::interpolate(c1, c2, segment_t);

                    out.push_str(&format!(
                        "\x1b[{}m{}\x1b[0m",
                        interpolated.to_ansi16_code(),
                        ch
                    ));
                }
                out
            }
        }
    }

    pub fn cyan(&self, text: &str) -> String {
        self.color(text, ELECTRIC_CYAN)
    }

    pub fn magenta(&self, text: &str) -> String {
        self.color(text, NEON_MAGENTA)
    }

    pub fn green(&self, text: &str) -> String {
        self.color(text, SUCCESS_GREEN)
    }

    pub fn amber(&self, text: &str) -> String {
        self.color(text, WARNING_AMBER)
    }

    pub fn red(&self, text: &str) -> String {
        self.color(text, ERROR_RED)
    }

    pub fn secondary(&self, text: &str) -> String {
        self.color(text, SECONDARY_TEXT)
    }

    pub fn main(&self, text: &str) -> String {
        self.color(text, MAIN_TEXT)
    }

    pub fn bold(&self, text: &str) -> String {
        match self.mode {
            ColorMode::Plain => text.to_string(),
            _ => format!("\x1b[1m{}\x1b[0m", text),
        }
    }

    pub fn dim(&self, text: &str) -> String {
        match self.mode {
            ColorMode::Plain => text.to_string(),
            _ => format!("\x1b[2m{}\x1b[0m", text),
        }
    }
}

#[cfg(windows)]
fn enable_windows_vt_mode() -> bool {
    use windows_sys::Win32::System::Console::{
        GetConsoleMode, GetStdHandle, SetConsoleMode, ENABLE_VIRTUAL_TERMINAL_PROCESSING,
        STD_OUTPUT_HANDLE,
    };

    unsafe {
        let handle = GetStdHandle(STD_OUTPUT_HANDLE);
        if handle.is_null() || handle == -1isize as *mut _ {
            return false;
        }

        let mut mode: u32 = 0;
        if GetConsoleMode(handle, &mut mode) == 0 {
            return false;
        }

        let new_mode = mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING;
        SetConsoleMode(handle, new_mode) != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_color_interpolation_endpoints() {
        let c1 = Color::rgb(0, 0, 0);
        let c2 = Color::rgb(100, 200, 250);

        assert_eq!(Color::interpolate(c1, c2, 0.0), c1);
        assert_eq!(Color::interpolate(c1, c2, 1.0), c2);
        let mid = Color::interpolate(c1, c2, 0.5);
        assert_eq!(mid, Color::rgb(50, 100, 125));
    }

    #[test]
    fn test_plain_mode_strips_ansi() {
        let theme = TerminalTheme::plain();
        let colored = theme.cyan("AI-Hub");
        assert_eq!(colored, "AI-Hub");
        let grad = theme.gradient("AI-Hub Installer", &CYBER_GRADIENT);
        assert_eq!(grad, "AI-Hub Installer");
        let bold = theme.bold("Title");
        assert_eq!(bold, "Title");
    }

    #[test]
    fn test_true_color_formatting() {
        let theme = TerminalTheme::true_color();
        let colored = theme.color("Test", Color::rgb(10, 20, 30));
        assert!(colored.contains("\x1b[38;2;10;20;30mTest\x1b[0m"));
    }

    #[test]
    fn test_standard_ansi_formatting() {
        let theme = TerminalTheme::standard_ansi();
        let colored = theme.color("Test", ELECTRIC_CYAN);
        assert!(colored.starts_with("\x1b["));
        assert!(colored.ends_with("\x1b[0m"));
    }

    #[test]
    fn test_gradient_rendering_non_empty() {
        let theme = TerminalTheme::true_color();
        let grad = theme.gradient("CYBERPUNK", &CYBER_GRADIENT);
        assert!(grad.contains("\x1b[38;2;"));
    }

    #[test]
    fn test_gradient_single_color_palette_does_not_panic() {
        let theme = TerminalTheme::true_color();
        let single = [ELECTRIC_CYAN];
        let grad = theme.gradient("CYBERPUNK", &single);
        assert!(grad.contains("\x1b[38;2;"));

        let empty: [Color; 0] = [];
        let grad_empty = theme.gradient("CYBERPUNK", &empty);
        assert!(!grad_empty.is_empty());
    }
}
