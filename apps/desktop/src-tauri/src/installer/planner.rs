use super::{
    catalog::{InstallerCatalog, InstallerProviderSpec},
    detection::{DetectionReport, DetectionState},
};
use crate::domain::provider::ProviderId;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlannedAction {
    SkipAlreadyInstalled,
    Install,
    PromptUncertain,
    ReportDetectionFailed,
}

impl PlannedAction {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::SkipAlreadyInstalled => "SKIP",
            Self::Install => "INSTALL",
            Self::PromptUncertain => "CONFIRM (UNCERTAIN)",
            Self::ReportDetectionFailed => "BLOCKED (DETECTION FAILED)",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlannedItem {
    pub provider_id: ProviderId,
    pub display_name: String,
    pub action: PlannedAction,
    pub detection: DetectionReport,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallationPlan {
    pub items: Vec<PlannedItem>,
}

impl InstallationPlan {
    pub fn build(
        selected_ids: &[ProviderId],
        catalog: &InstallerCatalog,
        detections: &[DetectionReport],
    ) -> Self {
        let mut items = Vec::new();
        let mut seen = std::collections::HashSet::new();

        for &id in selected_ids {
            if !seen.insert(id) {
                continue;
            }
            let spec: Option<&InstallerProviderSpec> = catalog.get(id);
            let display_name = spec
                .map(|s| s.display_name.clone())
                .unwrap_or_else(|| id.as_str().to_string());

            let detection = detections
                .iter()
                .find(|d| d.provider_id == id)
                .cloned()
                .unwrap_or_else(|| DetectionReport {
                    provider_id: id,
                    state: DetectionState::DetectionFailed,
                    details: "Detection report missing".to_string(),
                    executable_path: None,
                    package_id: None,
                });

            let action = match detection.state {
                DetectionState::Installed => PlannedAction::SkipAlreadyInstalled,
                DetectionState::NotInstalled => PlannedAction::Install,
                DetectionState::DetectionUncertain => PlannedAction::PromptUncertain,
                DetectionState::DetectionFailed => PlannedAction::ReportDetectionFailed,
            };

            items.push(PlannedItem {
                provider_id: id,
                display_name,
                action,
                detection,
            });
        }

        Self { items }
    }

    pub fn to_install(&self) -> Vec<&PlannedItem> {
        self.items
            .iter()
            .filter(|i| i.action == PlannedAction::Install)
            .collect()
    }

    pub fn to_skip(&self) -> Vec<&PlannedItem> {
        self.items
            .iter()
            .filter(|i| i.action == PlannedAction::SkipAlreadyInstalled)
            .collect()
    }

    pub fn uncertain(&self) -> Vec<&PlannedItem> {
        self.items
            .iter()
            .filter(|i| i.action == PlannedAction::PromptUncertain)
            .collect()
    }

    pub fn failed(&self) -> Vec<&PlannedItem> {
        self.items
            .iter()
            .filter(|i| i.action == PlannedAction::ReportDetectionFailed)
            .collect()
    }

    pub fn resolve_uncertain(&mut self, id: ProviderId, proceed_install: bool) {
        if let Some(item) = self.items.iter_mut().find(|i| i.provider_id == id) {
            if item.action == PlannedAction::PromptUncertain {
                if proceed_install {
                    item.action = PlannedAction::Install;
                } else {
                    item.action = PlannedAction::SkipAlreadyInstalled;
                }
            }
        }
    }
}
