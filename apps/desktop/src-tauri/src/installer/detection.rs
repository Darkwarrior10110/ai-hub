use super::catalog::InstallerProviderSpec;
use crate::domain::provider::ProviderId;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DetectionState {
    Installed,
    NotInstalled,
    DetectionUncertain,
    DetectionFailed,
}

impl DetectionState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Installed => "ALREADY INSTALLED",
            Self::NotInstalled => "NOT INSTALLED",
            Self::DetectionUncertain => "DETECTION UNCERTAIN",
            Self::DetectionFailed => "DETECTION FAILED",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetectionReport {
    pub provider_id: ProviderId,
    pub state: DetectionState,
    pub details: String,
    pub executable_path: Option<String>,
    pub package_id: Option<String>,
}

pub trait ProviderDetector: Send + Sync {
    fn detect(&self, spec: &InstallerProviderSpec) -> DetectionReport;

    fn detect_all(&self, specs: &[InstallerProviderSpec]) -> Vec<DetectionReport> {
        specs.iter().map(|spec| self.detect(spec)).collect()
    }
}
