use crate::domain::provider::ProviderId;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum InstallStatus {
    AlreadyInstalled,
    Success,
    Failed,
    SkippedByUser,
    PendingUserAction,
}

impl InstallStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::AlreadyInstalled => "ALREADY INSTALLED",
            Self::Success => "SUCCESS",
            Self::Failed => "FAILED",
            Self::SkippedByUser => "SKIPPED",
            Self::PendingUserAction => "PENDING USER ACTION",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderInstallOutcome {
    pub provider_id: ProviderId,
    pub display_name: String,
    pub status: InstallStatus,
    pub message: String,
    pub installed_location: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallationReport {
    pub os_name: String,
    pub os_arch: String,
    pub outcomes: Vec<ProviderInstallOutcome>,
    pub app_launched: bool,
    pub app_launch_message: Option<String>,
}

impl InstallationReport {
    pub fn new(os_name: String, os_arch: String) -> Self {
        Self {
            os_name,
            os_arch,
            outcomes: Vec::new(),
            app_launched: false,
            app_launch_message: None,
        }
    }

    pub fn add_outcome(&mut self, outcome: ProviderInstallOutcome) {
        self.outcomes.push(outcome);
    }

    pub fn is_all_successful(&self) -> bool {
        self.outcomes.iter().all(|o| {
            matches!(
                o.status,
                InstallStatus::Success
                    | InstallStatus::AlreadyInstalled
                    | InstallStatus::PendingUserAction
            )
        })
    }

    pub fn format_summary(&self) -> String {
        let mut out = String::new();
        out.push_str("========================================\n");
        out.push_str("           INSTALLATION REPORT          \n");
        out.push_str("========================================\n\n");
        out.push_str(&format!(
            "Operating System: {} ({})\n\n",
            self.os_name, self.os_arch
        ));

        for outcome in &self.outcomes {
            out.push_str(&format!(
                "{:<16} [{:<20}] {}\n",
                outcome.display_name,
                outcome.status.as_str(),
                outcome.message
            ));
        }

        out.push_str("\n========================================\n");
        if self.app_launched {
            if let Some(msg) = &self.app_launch_message {
                out.push_str(&format!("AI-Hub: {msg}\n"));
            } else {
                out.push_str("AI-Hub: LAUNCHED SUCCESSFULLY\n");
            }
        } else if let Some(msg) = &self.app_launch_message {
            out.push_str(&format!("AI-Hub Launch: {msg}\n"));
        }
        out.push_str("========================================\n");

        out
    }

    pub fn format_cyberpunk(&self, theme: &crate::installer::ui::theme::TerminalTheme) -> String {
        use crate::installer::ui::theme::CYBER_GRADIENT;

        let mut out = String::new();
        let box_width = 70;

        let border_top = theme.gradient(&format!("╭{}╮", "─".repeat(box_width)), &CYBER_GRADIENT);
        let border_mid = theme.gradient(&format!("├{}┤", "─".repeat(box_width)), &CYBER_GRADIENT);
        let border_bot = theme.gradient(&format!("╰{}╯", "─".repeat(box_width)), &CYBER_GRADIENT);
        let v_border = theme.cyan("│");

        out.push('\n');
        out.push_str(&border_top);
        out.push('\n');

        // Header Title
        let title_str = "FINAL INSTALLATION REPORT";
        let pad_left = (box_width.saturating_sub(title_str.len())) / 2;
        let pad_right = box_width.saturating_sub(title_str.len() + pad_left);
        out.push_str(&format!(
            "{}{}{}{}{}\n",
            v_border,
            " ".repeat(pad_left),
            theme.gradient(title_str, &CYBER_GRADIENT),
            " ".repeat(pad_right),
            v_border
        ));
        out.push_str(&border_mid);
        out.push('\n');

        // System environment info
        let os_line = format!("  Environment: {} ({})", self.os_name, self.os_arch);
        let os_pad = box_width.saturating_sub(os_line.chars().count());
        out.push_str(&format!(
            "{}{}{}{}\n",
            v_border,
            theme.secondary(&os_line),
            " ".repeat(os_pad),
            v_border
        ));

        // Counts
        let mut count_success = 0;
        let mut count_already = 0;
        let mut count_failed = 0;
        let mut count_skipped = 0;

        for o in &self.outcomes {
            match o.status {
                InstallStatus::Success => count_success += 1,
                InstallStatus::AlreadyInstalled => count_already += 1,
                InstallStatus::Failed => count_failed += 1,
                InstallStatus::SkippedByUser | InstallStatus::PendingUserAction => {
                    count_skipped += 1
                }
            }
        }

        let summary_header = "  INSTALLATION SUMMARY:";
        let sum_pad = box_width.saturating_sub(summary_header.chars().count());
        out.push_str(&format!(
            "{}{}{}{}\n",
            v_border,
            theme.bold(&theme.cyan(summary_header)),
            " ".repeat(sum_pad),
            v_border
        ));

        let rows = [
            (
                "    Successfully installed: ",
                count_success,
                theme.green(&count_success.to_string()),
            ),
            (
                "    Already installed:      ",
                count_already,
                theme.secondary(&count_already.to_string()),
            ),
            (
                "    Failed:                 ",
                count_failed,
                if count_failed > 0 {
                    theme.red(&count_failed.to_string())
                } else {
                    theme.secondary("0")
                },
            ),
            (
                "    Skipped:                ",
                count_skipped,
                theme.amber(&count_skipped.to_string()),
            ),
        ];

        for (label, val, val_styled) in rows {
            let visible_len = label.chars().count() + val.to_string().len();
            let pad = box_width.saturating_sub(visible_len);
            out.push_str(&format!(
                "{}{}{}{}{}\n",
                v_border,
                theme.main(label),
                val_styled,
                " ".repeat(pad),
                v_border
            ));
        }

        out.push_str(&border_mid);
        out.push('\n');

        let details_header = "  PROVIDER DETAILS:";
        let det_pad = box_width.saturating_sub(details_header.chars().count());
        out.push_str(&format!(
            "{}{}{}{}\n",
            v_border,
            theme.bold(&theme.cyan(details_header)),
            " ".repeat(det_pad),
            v_border
        ));

        for outcome in &self.outcomes {
            let status_badge = match outcome.status {
                InstallStatus::Success => theme.green("[✓ SUCCESS]  "),
                InstallStatus::AlreadyInstalled => theme.cyan("[✓ INSTALLED]"),
                InstallStatus::Failed => theme.red("[✗ FAILED]   "),
                InstallStatus::SkippedByUser => theme.amber("[– SKIPPED]  "),
                InstallStatus::PendingUserAction => theme.amber("[! PENDING]  "),
            };

            let name_str = format!("{:<14}", outcome.display_name);
            let msg_chars: Vec<char> = outcome.message.chars().collect();
            let raw_msg = if msg_chars.len() > 36 {
                let truncated: String = msg_chars[..33].iter().collect();
                format!("{}...", truncated)
            } else {
                outcome.message.clone()
            };

            let line_content = format!(
                "    {} {} {}",
                theme.bold(&name_str),
                status_badge,
                theme.secondary(&raw_msg)
            );
            let visible_len = 4 + 14 + 1 + 13 + 1 + raw_msg.chars().count();
            let pad = box_width.saturating_sub(visible_len);
            out.push_str(&format!(
                "{}{}{}{}\n",
                v_border,
                line_content,
                " ".repeat(pad),
                v_border
            ));
        }

        out.push_str(&border_mid);
        out.push('\n');

        let launch_status = if self.app_launched {
            if let Some(msg) = &self.app_launch_message {
                format!("  AI-Hub Gateway: {}", msg)
            } else {
                "  AI-Hub Gateway: LAUNCHED SUCCESSFULLY".to_string()
            }
        } else if let Some(msg) = &self.app_launch_message {
            format!("  AI-Hub Gateway: {}", msg)
        } else {
            "  AI-Hub Gateway: Not launched".to_string()
        };

        let launch_chars: Vec<char> = launch_status.chars().collect();
        let safe_launch_status: String = if launch_chars.len() > box_width.saturating_sub(2) {
            let truncated: String = launch_chars[..box_width.saturating_sub(5)].iter().collect();
            format!("{}...", truncated)
        } else {
            launch_status
        };

        let launch_colored = if self.app_launched {
            theme.green(&safe_launch_status)
        } else {
            theme.secondary(&safe_launch_status)
        };
        let l_pad = box_width.saturating_sub(safe_launch_status.chars().count());
        out.push_str(&format!(
            "{}{}{}{}\n",
            v_border,
            launch_colored,
            " ".repeat(l_pad),
            v_border
        ));

        out.push_str(&border_bot);
        out.push('\n');

        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::provider::ProviderId;
    use crate::installer::ui::theme::TerminalTheme;

    #[test]
    fn test_report_cyberpunk_alignment() {
        let mut report = InstallationReport::new("Windows 11".to_string(), "x86_64".to_string());
        report.add_outcome(ProviderInstallOutcome {
            provider_id: ProviderId::ChatGPT,
            display_name: "ChatGPT".to_string(),
            status: InstallStatus::Success,
            message: "Installed via winget store package".to_string(),
            installed_location: None,
        });
        report.add_outcome(ProviderInstallOutcome {
            provider_id: ProviderId::Claude,
            display_name: "Claude".to_string(),
            status: InstallStatus::AlreadyInstalled,
            message: "Discovered existing binary".to_string(),
            installed_location: None,
        });
        report.app_launched = true;

        let theme = TerminalTheme::plain();
        let formatted = report.format_cyberpunk(&theme);

        for line in formatted.lines() {
            if line.contains('│') {
                assert!(line.starts_with('│') && line.ends_with('│'));
                assert_eq!(line.chars().count(), 70 + 2);
            }
        }
    }
}
