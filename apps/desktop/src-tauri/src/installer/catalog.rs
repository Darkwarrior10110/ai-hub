use crate::domain::provider::ProviderId;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum InstallSource {
    MicrosoftStore {
        product_id: String,
        store_url: String,
    },
    DirectDownload {
        url: String,
        allowed_hosts: Vec<String>,
        expected_filename: String,
        publisher_name: Option<String>,
        is_third_party: bool,
    },
    PageResolvedDownload {
        page_url: String,
        allowed_hosts: Vec<String>,
        publisher_name: String,
    },
    LinuxPackage {
        package_name: String,
        method: String,
    },
}

impl InstallSource {
    pub fn allowed_hosts(&self) -> &[String] {
        match self {
            Self::DirectDownload { allowed_hosts, .. } => allowed_hosts,
            Self::PageResolvedDownload { allowed_hosts, .. } => allowed_hosts,
            _ => &[],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallerProviderSpec {
    pub id: ProviderId,
    pub display_name: String,
    pub vendor: String,
    pub description: String,
    pub windows_source: Option<InstallSource>,
    pub linux_source: Option<InstallSource>,
    pub candidate_executables: Vec<String>,
    pub candidate_registry_keys: Vec<String>,
    pub candidate_store_package_names: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct InstallerCatalog {
    specs: Vec<InstallerProviderSpec>,
}

impl Default for InstallerCatalog {
    fn default() -> Self {
        Self::new()
    }
}

impl InstallerCatalog {
    pub fn new() -> Self {
        Self {
            specs: vec![
                // 1. ChatGPT
                InstallerProviderSpec {
                    id: ProviderId::ChatGPT,
                    display_name: "ChatGPT".to_string(),
                    vendor: "OpenAI".to_string(),
                    description: "Official OpenAI ChatGPT desktop application".to_string(),
                    windows_source: Some(InstallSource::MicrosoftStore {
                        product_id: "9NT1R1C2HH7J".to_string(),
                        store_url: "https://apps.microsoft.com/detail/9NT1R1C2HH7J?hl=en-us&gl=US&ocid=pdpshare".to_string(),
                    }),
                    linux_source: Some(InstallSource::LinuxPackage {
                        package_name: "chatgpt-desktop-linux".to_string(),
                        method: "snap".to_string(),
                    }),
                    candidate_executables: vec![
                        "ChatGPT.exe".to_string(),
                        "chatgpt.exe".to_string(),
                        "ChatGPT Classic.exe".to_string(),
                        "chatgpt-classic.exe".to_string(),
                    ],
                    candidate_registry_keys: vec![
                        "ChatGPT".to_string(),
                        "OpenAI ChatGPT".to_string(),
                        "OpenAI.ChatGPT".to_string(),
                        "ChatGPT Classic".to_string(),
                    ],
                    candidate_store_package_names: vec![
                        "OpenAI.ChatGPT-Desktop".to_string(),
                    ],
                },
                // 2. Claude
                InstallerProviderSpec {
                    id: ProviderId::Claude,
                    display_name: "Claude".to_string(),
                    vendor: "Anthropic, PBC".to_string(),
                    description: "Official Anthropic Claude desktop application".to_string(),
                    windows_source: Some(InstallSource::MicrosoftStore {
                        product_id: "9P6K58THS811".to_string(),
                        store_url: "https://apps.microsoft.com/detail/9P6K58THS811?hl=en-us&gl=US&ocid=pdpshare".to_string(),
                    }),
                    linux_source: Some(InstallSource::LinuxPackage {
                        package_name: "claude-desktop".to_string(),
                        method: "apt".to_string(),
                    }),
                    candidate_executables: vec![
                        "Claude.exe".to_string(),
                        "claude.exe".to_string(),
                        "claude-desktop-msstore.exe".to_string(),
                    ],
                    candidate_registry_keys: vec![
                        "Claude".to_string(),
                        "Anthropic Claude".to_string(),
                        "AnthropicPBC.Claude".to_string(),
                    ],
                    candidate_store_package_names: vec![
                        "AnthropicPBC.Claude".to_string(),
                        "Claude".to_string(),
                    ],
                },
                // 3. Gemini
                InstallerProviderSpec {
                    id: ProviderId::Gemini,
                    display_name: "Gemini".to_string(),
                    vendor: "Google".to_string(),
                    description: "Official Google Gemini desktop application".to_string(),
                    windows_source: Some(InstallSource::PageResolvedDownload {
                        page_url: "https://gemini.google/download/windows/".to_string(),
                        allowed_hosts: vec![
                            "gemini.google".to_string(),
                            "dl.google.com".to_string(),
                            "google.com".to_string(),
                        ],
                        publisher_name: "Google LLC".to_string(),
                    }),
                    linux_source: Some(InstallSource::LinuxPackage {
                        package_name: "gemini-desktop".to_string(),
                        method: "snap".to_string(),
                    }),
                    candidate_executables: vec![
                        "Gemini.exe".to_string(),
                        "gemini.exe".to_string(),
                        "gemini-desktop.exe".to_string(),
                        "GeminiAppLauncher.exe".to_string(),
                    ],
                    candidate_registry_keys: vec![
                        "Gemini".to_string(),
                        "Google Gemini".to_string(),
                        "gemini-desktop".to_string(),
                    ],
                    candidate_store_package_names: vec![],
                },
                // 4. Grok
                InstallerProviderSpec {
                    id: ProviderId::Grok,
                    display_name: "Grok".to_string(),
                    vendor: "AnRkey (Third-party distribution)".to_string(),
                    description: "Grok Desktop application (community distribution by AnRkey)".to_string(),
                    windows_source: Some(InstallSource::DirectDownload {
                        url: "https://github.com/AnRkey/Grok-Desktop/releases/download/v1.3.0/Grok-Desktop_Installer-v1.3.0.exe".to_string(),
                        allowed_hosts: vec![
                            "github.com".to_string(),
                            "objects.githubusercontent.com".to_string(),
                            "github-releases.githubusercontent.com".to_string(),
                            "release-assets.githubusercontent.com".to_string(),
                        ],
                        expected_filename: "Grok-Desktop_Installer-v1.3.0.exe".to_string(),
                        publisher_name: Some("AnRkey".to_string()),
                        is_third_party: true,
                    }),
                    linux_source: Some(InstallSource::LinuxPackage {
                        package_name: "grok-desktop".to_string(),
                        method: "snap:edge".to_string(),
                    }),
                    candidate_executables: vec![
                        "Grok.exe".to_string(),
                        "grok.exe".to_string(),
                        "grok-desktop.exe".to_string(),
                    ],
                    candidate_registry_keys: vec![
                        "Grok".to_string(),
                        "Grok Desktop".to_string(),
                        "grok-desktop".to_string(),
                    ],
                    candidate_store_package_names: vec![],
                },
                // 5. Perplexity
                InstallerProviderSpec {
                    id: ProviderId::Perplexity,
                    display_name: "Perplexity".to_string(),
                    vendor: "Perplexity AI".to_string(),
                    description: "Official Perplexity AI desktop application".to_string(),
                    windows_source: Some(InstallSource::MicrosoftStore {
                        product_id: "9P9XG917PWCJ".to_string(),
                        store_url: "https://apps.microsoft.com/detail/9P9XG917PWCJ?hl=en-us&gl=US&ocid=pdpshare".to_string(),
                    }),
                    linux_source: Some(InstallSource::LinuxPackage {
                        package_name: "perplexity-desktop".to_string(),
                        method: "snap".to_string(),
                    }),
                    candidate_executables: vec![
                        "Perplexity.exe".to_string(),
                        "perplexity.exe".to_string(),
                    ],
                    candidate_registry_keys: vec![
                        "Perplexity".to_string(),
                        "Perplexity AI".to_string(),
                        "Perplexity Comet".to_string(),
                    ],
                    candidate_store_package_names: vec![
                        "PerplexityAI.Perplexity".to_string(),
                        "Perplexity".to_string(),
                    ],
                },
                // 6. Kimi
                InstallerProviderSpec {
                    id: ProviderId::Kimi,
                    display_name: "Kimi".to_string(),
                    vendor: "Moonshot AI".to_string(),
                    description: "Official Moonshot AI Kimi desktop application".to_string(),
                    windows_source: Some(InstallSource::MicrosoftStore {
                        product_id: "XPDDSNJVV005GV".to_string(),
                        store_url: "https://apps.microsoft.com/detail/XPDDSNJVV005GV?hl=en-us&gl=US&ocid=pdpshare".to_string(),
                    }),
                    linux_source: Some(InstallSource::DirectDownload {
                        url: "https://github.com/bigjoe420/kimi-desktop-linux/releases/download/v0.1.4/Kimi_0.1.4_amd64.AppImage".to_string(),
                        allowed_hosts: vec![
                            "github.com".to_string(),
                            "objects.githubusercontent.com".to_string(),
                            "github-releases.githubusercontent.com".to_string(),
                            "release-assets.githubusercontent.com".to_string(),
                        ],
                        expected_filename: "Kimi_0.1.4_amd64.AppImage".to_string(),
                        publisher_name: Some("bigjoe420".to_string()),
                        is_third_party: true,
                    }),
                    candidate_executables: vec![
                        "kimi.exe".to_string(),
                        "Kimi.exe".to_string(),
                        "kimi-desktop.exe".to_string(),
                    ],
                    candidate_registry_keys: vec![
                        "Kimi".to_string(),
                        "Kimi Assistant".to_string(),
                        "Moonshot AI".to_string(),
                        "kimi-desktop".to_string(),
                    ],
                    candidate_store_package_names: vec![
                        "MoonshotAI.Kimi".to_string(),
                        "KimiAssistant".to_string(),
                        "XPDDSNJVV005GV".to_string(),
                    ],
                },
            ],
        }
    }

    pub fn list(&self) -> &[InstallerProviderSpec] {
        &self.specs
    }

    pub fn get(&self, id: ProviderId) -> Option<&InstallerProviderSpec> {
        self.specs.iter().find(|s| s.id == id)
    }

    pub fn get_by_index(&self, index: usize) -> Option<&InstallerProviderSpec> {
        self.specs.get(index)
    }

    pub fn len(&self) -> usize {
        self.specs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.specs.is_empty()
    }
}
