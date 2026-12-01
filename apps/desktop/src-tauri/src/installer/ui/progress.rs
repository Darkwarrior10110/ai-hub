use super::spinner::CyberSpinner;
use super::theme::{ColorMode, TerminalTheme, CYBER_GRADIENT};
use crate::domain::provider::ProviderId;
use crate::installer::{
    orchestrator::PlanExecutionObserver,
    planner::PlannedItem,
    report::{InstallStatus, ProviderInstallOutcome},
};
use std::collections::HashSet;

pub struct CyberProgressBar {
    theme: TerminalTheme,
    bar_width: usize,
}

impl CyberProgressBar {
    pub fn new(theme: TerminalTheme) -> Self {
        Self {
            theme,
            bar_width: 20,
        }
    }

    pub fn with_width(theme: TerminalTheme, bar_width: usize) -> Self {
        Self { theme, bar_width }
    }

    pub fn format(&self, completed: usize, total: usize, stage_name: &str) -> String {
        let percent = if total == 0 {
            100
        } else {
            ((completed as f32 / total as f32) * 100.0).round() as usize
        }
        .min(100);

        let filled_chars = if total == 0 {
            self.bar_width
        } else {
            ((completed as f32 / total as f32) * self.bar_width as f32).round() as usize
        }
        .min(self.bar_width);

        let empty_chars = self.bar_width.saturating_sub(filled_chars);

        let filled_str = "█".repeat(filled_chars);
        let empty_str = "░".repeat(empty_chars);

        let colored_filled = self.theme.gradient(&filled_str, &CYBER_GRADIENT);
        let colored_empty = self.theme.secondary(&empty_str);
        let bracket_open = self.theme.secondary("[");
        let bracket_close = self.theme.secondary("]");
        let percent_str = self.theme.cyan(&format!("{:>3}%", percent));

        let stage_header = self.theme.bold(&self.theme.cyan("INSTALLATION PROGRESS"));
        let stage_label = self.theme.secondary("Current stage: ");
        let stage_val = self.theme.main(stage_name);
        let count_label = self.theme.secondary("Completed:     ");
        let count_val = self
            .theme
            .main(&format!("{} / {} providers", completed, total));

        format!(
            "{}\n\n{}{}{}{} {}\n\n{}{}\n{}{}\n",
            stage_header,
            bracket_open,
            colored_filled,
            colored_empty,
            bracket_close,
            percent_str,
            stage_label,
            stage_val,
            count_label,
            count_val
        )
    }
}

pub struct CyberpunkObserver {
    theme: TerminalTheme,
    pub bar: CyberProgressBar,
    current_spinner: Option<CyberSpinner>,
    pub completed_providers: HashSet<ProviderId>,
    pub total_count: usize,
    pub captured_events: Vec<String>,
    pub lines_rendered: usize,
    pub progress_history: Vec<usize>,
    pub rendered_in_place_count: usize,
    pub final_100_rendered: bool,
}

impl CyberpunkObserver {
    pub fn new(theme: TerminalTheme, total: usize) -> Self {
        Self {
            bar: CyberProgressBar::with_width(theme.clone(), 24),
            theme,
            current_spinner: None,
            completed_providers: HashSet::new(),
            total_count: total,
            captured_events: Vec::new(),
            lines_rendered: 0,
            progress_history: Vec::new(),
            rendered_in_place_count: 0,
            final_100_rendered: false,
        }
    }

    pub fn completed_count(&self) -> usize {
        self.completed_providers.len()
    }

    pub fn is_complete(&self) -> bool {
        self.completed_providers.len() >= self.total_count && self.total_count > 0
    }

    pub fn current_percent(&self) -> usize {
        if self.total_count == 0 {
            100
        } else {
            ((self.completed_providers.len() as f32 / self.total_count as f32) * 100.0).round()
                as usize
        }
        .min(100)
    }

    pub fn clear_rendered_progress(&mut self) {
        if self.lines_rendered > 0 && self.theme.mode != ColorMode::Plain {
            use crossterm::{
                cursor, execute,
                terminal::{self, ClearType},
            };
            use std::io::{stdout, Write};
            let mut out = stdout();
            let _ = execute!(
                out,
                cursor::MoveUp(self.lines_rendered as u16),
                terminal::Clear(ClearType::FromCursorDown)
            );
            let _ = out.flush();
            self.lines_rendered = 0;
        }
    }

    pub fn render_progress_in_place(&mut self, stage_desc: &str) {
        let completed = self.completed_providers.len();
        let percent = self.current_percent();

        // Monotonic recording: ensure percentage never regresses
        let last_percent = self.progress_history.last().copied().unwrap_or(0);
        let monotonic_percent = percent.max(last_percent);
        self.progress_history.push(monotonic_percent);
        if monotonic_percent >= 100 {
            self.final_100_rendered = true;
        }

        if self.theme.mode != ColorMode::Plain {
            use crossterm::{
                cursor, execute,
                terminal::{self, ClearType},
            };
            use std::io::{stdout, Write};

            let mut out = stdout();
            if self.lines_rendered > 0 {
                let _ = execute!(
                    out,
                    cursor::MoveUp(self.lines_rendered as u16),
                    terminal::Clear(ClearType::FromCursorDown)
                );
            }

            let formatted = self.bar.format(completed, self.total_count, stage_desc);
            let line_count = formatted.lines().count();
            print!("{formatted}");
            let _ = out.flush();

            self.lines_rendered = line_count;
            self.rendered_in_place_count += 1;
        } else {
            // Non-TTY / Plain mode: single line without ANSI escape sequences
            println!(
                "[PROGRESS] {}/{} providers ({}%) - {}",
                completed, self.total_count, percent, stage_desc
            );
        }
    }
}

impl PlanExecutionObserver for CyberpunkObserver {
    fn on_item_pre_resolved(&mut self, item: &PlannedItem, outcome: &ProviderInstallOutcome) {
        // Pre-resolved items advance completion without starting any installer or spinner
        let is_new = self.completed_providers.insert(item.provider_id);
        self.captured_events.push(format!(
            "pre_resolved:{}:{}:is_new={}",
            item.provider_id.as_str(),
            outcome.status.as_str(),
            is_new
        ));

        if is_new {
            self.clear_rendered_progress();
            let symbol_styled = self.theme.cyan("i");
            let bracket_open = self.theme.secondary("[");
            let bracket_close = self.theme.secondary("]");
            let name_styled = self.theme.main(&item.display_name);
            let msg_styled = self
                .theme
                .secondary(&format!("already installed ({})", outcome.message));

            if self.theme.mode != ColorMode::Plain {
                println!("{bracket_open}{symbol_styled}{bracket_close} {name_styled} {msg_styled}");
            } else {
                println!(
                    "[i] {} already installed ({})",
                    item.display_name, outcome.message
                );
            }

            let stage_desc = format!(
                "Checked {} ({})",
                item.display_name,
                outcome.status.as_str()
            );
            self.render_progress_in_place(&stage_desc);
        }
    }

    fn on_item_start(&mut self, item: &PlannedItem, index: usize, _total: usize) {
        // Clear any persistent progress bar before launching spinner to prevent cursor corruption
        self.clear_rendered_progress();

        let msg = format!(
            "Installing {} (step {} of {})...",
            item.display_name,
            index + 1,
            self.total_count
        );
        self.captured_events
            .push(format!("start:{}", item.provider_id.as_str()));
        self.current_spinner = Some(CyberSpinner::start(self.theme.clone(), msg));
    }

    fn on_item_completed(&mut self, item: &PlannedItem, outcome: &ProviderInstallOutcome) {
        if let Some(mut spinner) = self.current_spinner.take() {
            match outcome.status {
                InstallStatus::Success => {
                    spinner.finish_success(&format!(
                        "{} installation command completed; verifying...",
                        item.display_name
                    ));
                }
                InstallStatus::AlreadyInstalled => {
                    spinner.finish_info(&format!(
                        "{} is already installed ({})",
                        item.display_name, outcome.message
                    ));
                }
                InstallStatus::SkippedByUser => {
                    spinner.finish_warning(&format!(
                        "{} skipped ({})",
                        item.display_name, outcome.message
                    ));
                }
                InstallStatus::PendingUserAction => {
                    spinner.finish_warning(&format!(
                        "{} action required: {}",
                        item.display_name, outcome.message
                    ));
                }
                InstallStatus::Failed => {
                    spinner.finish_failure(&format!(
                        "{} installation failed: {}",
                        item.display_name, outcome.message
                    ));
                }
            }
        }

        // Count every terminal outcome exactly once (duplicate protection)
        let is_new = self.completed_providers.insert(item.provider_id);
        self.captured_events.push(format!(
            "completed:{}:{}:is_new={}",
            item.provider_id.as_str(),
            outcome.status.as_str(),
            is_new
        ));

        if is_new {
            let stage_desc = format!(
                "Completed {} ({})",
                item.display_name,
                outcome.status.as_str()
            );
            self.render_progress_in_place(&stage_desc);
        }
    }

    fn on_verification_start(&mut self) {
        self.clear_rendered_progress();
        println!();
        self.captured_events.push("verification_start".to_string());
        self.current_spinner = Some(CyberSpinner::start(
            self.theme.clone(),
            "Running independent post-installation verifications...",
        ));
    }

    fn on_verification_completed(&mut self) {
        if let Some(mut spinner) = self.current_spinner.take() {
            spinner.finish_success("Independent post-installation verifications complete");
        }
        self.captured_events
            .push("verification_completed".to_string());
        if self.completed_providers.len() == self.total_count
            && self.total_count > 0
            && !self.final_100_rendered
        {
            self.final_100_rendered = true;
            self.render_progress_in_place("All planned operations finalized");
        }
    }

    fn on_launch_start(&mut self) {
        println!();
        self.captured_events.push("launch_start".to_string());
        self.current_spinner = Some(CyberSpinner::start(
            self.theme.clone(),
            "Launching AI-Hub Desktop Gateway...",
        ));
    }

    fn on_launch_completed(&mut self, success: bool, message: &str) {
        self.captured_events
            .push(format!("launch_completed:{success}"));
        if let Some(mut spinner) = self.current_spinner.take() {
            if success {
                spinner.finish_success(&format!("AI-Hub launched successfully: {}", message));
            } else {
                spinner.finish_warning(&format!("AI-Hub launch note: {}", message));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_progress_bar_plain_formatting() {
        let theme = TerminalTheme::plain();
        let bar = CyberProgressBar::with_width(theme, 10);
        let rendered = bar.format(1, 2, "Verifying");
        assert!(rendered.contains("50%"));
        assert!(rendered.contains("Completed:     1 / 2 providers"));
        assert!(rendered.contains("Verifying"));
    }

    #[test]
    fn test_progress_bar_full_completion() {
        let theme = TerminalTheme::plain();
        let bar = CyberProgressBar::with_width(theme, 10);
        let rendered = bar.format(5, 5, "Finalizing");
        assert!(rendered.contains("100%"));
        assert!(rendered.contains("Completed:     5 / 5 providers"));
    }
}
