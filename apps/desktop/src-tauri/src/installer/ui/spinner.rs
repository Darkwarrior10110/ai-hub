use super::theme::{
    Color, ColorMode, TerminalTheme, ELECTRIC_CYAN, ERROR_RED, SUCCESS_GREEN, WARNING_AMBER,
};
use std::{
    io::{self, Write},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

const BRAILLE_FRAMES: &[&str] = &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

static PAUSE_SPINNER_OUTPUT: AtomicBool = AtomicBool::new(false);

/// Temporarily suspends spinner ANSI redraws (for example while sudo prompts on TTY).
pub fn pause_spinner_output() {
    PAUSE_SPINNER_OUTPUT.store(true, Ordering::SeqCst);
}

/// Resumes spinner redraws after interactive prompt finishes.
pub fn resume_spinner_output() {
    PAUSE_SPINNER_OUTPUT.store(false, Ordering::SeqCst);
}

pub struct SpinnerPauseGuard;

impl SpinnerPauseGuard {
    pub fn new() -> Self {
        pause_spinner_output();
        Self
    }
}

impl Default for SpinnerPauseGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for SpinnerPauseGuard {
    fn drop(&mut self) {
        resume_spinner_output();
    }
}

pub struct CyberSpinner {
    running: Arc<AtomicBool>,
    message: Arc<Mutex<String>>,
    thread_handle: Option<JoinHandle<()>>,
    theme: TerminalTheme,
    last_printed_msg: String,
}

impl CyberSpinner {
    pub fn start(theme: TerminalTheme, initial_message: impl Into<String>) -> Self {
        let msg = initial_message.into();
        let running = Arc::new(AtomicBool::new(true));
        let message = Arc::new(Mutex::new(msg.clone()));

        let mut handle = None;

        if theme.mode != ColorMode::Plain {
            let r_flag = running.clone();
            let m_text = message.clone();
            let t_theme = theme.clone();

            handle = Some(thread::spawn(move || {
                let mut frame_idx = 0;
                let mut cleared_for_pause = false;
                while r_flag.load(Ordering::Relaxed) {
                    if PAUSE_SPINNER_OUTPUT.load(Ordering::SeqCst) {
                        if !cleared_for_pause {
                            print!("\r\x1b[K");
                            let _ = io::stdout().flush();
                            cleared_for_pause = true;
                        }
                        thread::sleep(Duration::from_millis(80));
                        continue;
                    }
                    cleared_for_pause = false;

                    let frame = BRAILLE_FRAMES[frame_idx % BRAILLE_FRAMES.len()];
                    frame_idx = frame_idx.wrapping_add(1);

                    let current_msg = {
                        let guard = m_text.lock().unwrap();
                        guard.clone()
                    };

                    let colored_bracket_open = t_theme.secondary("[");
                    let colored_frame = t_theme.cyan(frame);
                    let colored_bracket_close = t_theme.secondary("]");
                    let colored_msg = t_theme.main(&current_msg);

                    // \r + clear line to end \x1b[K
                    print!(
                        "\r{}{}{} {} \x1b[K",
                        colored_bracket_open, colored_frame, colored_bracket_close, colored_msg
                    );
                    let _ = io::stdout().flush();

                    thread::sleep(Duration::from_millis(80));
                }
            }));
        }

        Self {
            running,
            message,
            thread_handle: handle,
            theme,
            last_printed_msg: msg,
        }
    }

    pub fn update_message(&mut self, new_message: impl Into<String>) {
        let msg = new_message.into();
        self.last_printed_msg = msg.clone();
        if let Ok(mut guard) = self.message.lock() {
            *guard = msg;
        }
    }

    fn finish_internal(&mut self, symbol: &str, color: Color, final_msg: &str) {
        self.running.store(false, Ordering::Relaxed);
        if let Some(handle) = self.thread_handle.take() {
            let _ = handle.join();
        }

        let symbol_styled = self.theme.color(symbol, color);
        let bracket_open = self.theme.secondary("[");
        let bracket_close = self.theme.secondary("]");
        let msg_styled = self.theme.main(final_msg);

        if self.theme.mode != ColorMode::Plain {
            print!(
                "\r{}{}{} {}\x1b[K\n",
                bracket_open, symbol_styled, bracket_close, msg_styled
            );
        } else {
            println!("[{}] {}", symbol, final_msg);
        }
        let _ = io::stdout().flush();
    }

    pub fn finish_success(&mut self, final_msg: &str) {
        self.finish_internal("✓", SUCCESS_GREEN, final_msg);
    }

    pub fn finish_failure(&mut self, final_msg: &str) {
        self.finish_internal("✗", ERROR_RED, final_msg);
    }

    pub fn finish_warning(&mut self, final_msg: &str) {
        self.finish_internal("!", WARNING_AMBER, final_msg);
    }

    pub fn finish_info(&mut self, final_msg: &str) {
        self.finish_internal("i", ELECTRIC_CYAN, final_msg);
    }
}

impl Drop for CyberSpinner {
    fn drop(&mut self) {
        if self.running.load(Ordering::Relaxed) {
            self.running.store(false, Ordering::Relaxed);
            if let Some(handle) = self.thread_handle.take() {
                let _ = handle.join();
                if self.theme.mode != ColorMode::Plain {
                    print!("\r\x1b[K");
                    let _ = io::stdout().flush();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_plain_spinner_does_not_panic() {
        let theme = TerminalTheme::plain();
        let mut spinner = CyberSpinner::start(theme, "Testing plain spinner");
        spinner.update_message("Updated message");
        spinner.finish_success("Testing complete");
    }

    #[test]
    fn test_spinner_drop_cleans_up() {
        let theme = TerminalTheme::plain();
        let spinner = CyberSpinner::start(theme, "Testing drop");
        drop(spinner);
    }
}
