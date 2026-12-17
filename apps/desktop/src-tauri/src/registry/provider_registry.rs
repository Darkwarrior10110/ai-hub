use crate::domain::{
    error::RuntimeError,
    provider::{ProviderDefinition, ProviderId, SupportedPlatform},
};
use std::collections::HashMap;

#[derive(Debug, Clone)]
pub struct ProviderRegistry {
    providers: HashMap<ProviderId, ProviderDefinition>,
}

impl Default for ProviderRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl ProviderRegistry {
    pub fn new() -> Self {
        let mut registry = Self {
            providers: HashMap::new(),
        };
        registry.register_default_catalog();
        registry
    }

    fn register_default_catalog(&mut self) {
        // 1. ChatGPT
        self.register(ProviderDefinition {
            id: ProviderId::ChatGPT,
            name: "ChatGPT".to_string(),
            description: "OpenAI ChatGPT desktop application".to_string(),
            vendor: "OpenAI".to_string(),
            accent_color: "#10a37f".to_string(),
            supported_platforms: vec![
                SupportedPlatform::Linux,
                SupportedPlatform::Windows,
                SupportedPlatform::MacOS,
            ],
            candidate_snap_names: vec![
                "chatgpt-desktop-linux".to_string(),
                "chatgpt-desktop".to_string(),
                "chatgpt".to_string(),
            ],
            candidate_desktop_ids: vec![
                "chatgpt-desktop-linux_chatgpt-desktop-linux.desktop".to_string(),
                "chatgpt-desktop_chatgpt-desktop.desktop".to_string(),
                "chatgpt.desktop".to_string(),
            ],
            candidate_executables: vec![
                "/snap/bin/chatgpt-desktop".to_string(),
                "chatgpt-desktop".to_string(),
                "chatgpt".to_string(),
            ],
            candidate_windows_executables: vec![
                "ChatGPT.exe".to_string(),
                "chatgpt.exe".to_string(),
                "ChatGPT Classic.exe".to_string(),
                "chatgpt-classic.exe".to_string(),
            ],
            main_windows_executables: vec![
                "ChatGPT.exe".to_string(),
                "chatgpt.exe".to_string(),
                "ChatGPT Classic.exe".to_string(),
                "chatgpt-classic.exe".to_string(),
            ],
            candidate_windows_registry_keys: vec![
                "ChatGPT".to_string(),
                "OpenAI ChatGPT".to_string(),
                "ChatGPT Classic".to_string(),
            ],
        });

        // 2. Gemini
        self.register(ProviderDefinition {
            id: ProviderId::Gemini,
            name: "Gemini".to_string(),
            description: "Google Gemini desktop application".to_string(),
            vendor: "Google".to_string(),
            accent_color: "#4285f4".to_string(),
            supported_platforms: vec![
                SupportedPlatform::Linux,
                SupportedPlatform::Windows,
                SupportedPlatform::MacOS,
            ],
            candidate_snap_names: vec!["gemini-desktop".to_string(), "gemini".to_string()],
            candidate_desktop_ids: vec![
                "gemini-desktop_gemini-desktop.desktop".to_string(),
                "gemini.desktop".to_string(),
            ],
            candidate_executables: vec![
                "/snap/bin/gemini-desktop".to_string(),
                "gemini-desktop".to_string(),
                "gemini".to_string(),
            ],
            candidate_windows_executables: vec![
                "gemini-desktop.exe".to_string(),
                "gemini.exe".to_string(),
                "Gemini.exe".to_string(),
                "GeminiAppLauncher.exe".to_string(),
            ],
            main_windows_executables: vec![
                "gemini-desktop.exe".to_string(),
                "gemini.exe".to_string(),
                "Gemini.exe".to_string(),
                "GeminiAppLauncher.exe".to_string(),
            ],
            candidate_windows_registry_keys: vec![
                "gemini-desktop".to_string(),
                "Gemini".to_string(),
                "Google Gemini".to_string(),
            ],
        });

        // 3. Claude
        self.register(ProviderDefinition {
            id: ProviderId::Claude,
            name: "Claude".to_string(),
            description: "Anthropic Claude desktop application".to_string(),
            vendor: "Anthropic".to_string(),
            accent_color: "#d97706".to_string(),
            supported_platforms: vec![
                SupportedPlatform::Linux,
                SupportedPlatform::Windows,
                SupportedPlatform::MacOS,
            ],
            candidate_snap_names: vec!["claude-desktop".to_string(), "claude".to_string()],
            candidate_desktop_ids: vec![
                "com.anthropic.Claude.desktop".to_string(),
                "claude-desktop.desktop".to_string(),
                "claude.desktop".to_string(),
            ],
            candidate_executables: vec!["claude-desktop".to_string(), "claude".to_string()],
            candidate_windows_executables: vec![
                "Claude.exe".to_string(),
                "claude.exe".to_string(),
                "claude-desktop-msstore.exe".to_string(),
            ],
            main_windows_executables: vec![
                "Claude.exe".to_string(),
                "claude.exe".to_string(),
                "claude-desktop-msstore.exe".to_string(),
            ],
            candidate_windows_registry_keys: vec![
                "Claude".to_string(),
                "Anthropic Claude".to_string(),
                "AnthropicPBC.Claude".to_string(),
            ],
        });

        // 4. Grok
        self.register(ProviderDefinition {
            id: ProviderId::Grok,
            name: "Grok".to_string(),
            description: "xAI Grok desktop application".to_string(),
            vendor: "xAI".to_string(),
            accent_color: "#1d9bf0".to_string(),
            supported_platforms: vec![
                SupportedPlatform::Linux,
                SupportedPlatform::Windows,
                SupportedPlatform::MacOS,
            ],
            candidate_snap_names: vec!["grok-desktop".to_string(), "grok".to_string()],
            candidate_desktop_ids: vec![
                "grok-desktop_grok-desktop.desktop".to_string(),
                "grok-desktop.desktop".to_string(),
                "grok.desktop".to_string(),
            ],
            candidate_executables: vec!["grok-desktop".to_string(), "grok".to_string()],
            candidate_windows_executables: vec![
                "grok-desktop.exe".to_string(),
                "grok.exe".to_string(),
                "Grok.exe".to_string(),
            ],
            main_windows_executables: vec![
                "grok-desktop.exe".to_string(),
                "grok.exe".to_string(),
                "Grok.exe".to_string(),
            ],
            candidate_windows_registry_keys: vec!["grok-desktop".to_string(), "Grok".to_string()],
        });

        // 5. Perplexity
        self.register(ProviderDefinition {
            id: ProviderId::Perplexity,
            name: "Perplexity".to_string(),
            description: "Perplexity AI desktop application".to_string(),
            vendor: "Perplexity AI".to_string(),
            accent_color: "#20b2aa".to_string(),
            supported_platforms: vec![
                SupportedPlatform::Linux,
                SupportedPlatform::Windows,
                SupportedPlatform::MacOS,
            ],
            candidate_snap_names: vec!["perplexity-desktop".to_string(), "perplexity".to_string()],
            candidate_desktop_ids: vec![
                "perplexity-desktop_perplexity-desktop.desktop".to_string(),
                "perplexity-desktop.desktop".to_string(),
                "perplexity.desktop".to_string(),
            ],
            candidate_executables: vec!["perplexity-desktop".to_string(), "perplexity".to_string()],
            candidate_windows_executables: vec![
                "Perplexity.exe".to_string(),
                "perplexity.exe".to_string(),
                "comet.exe".to_string(),
            ],
            main_windows_executables: vec![
                "Perplexity.exe".to_string(),
                "perplexity.exe".to_string(),
                "comet.exe".to_string(),
            ],
            candidate_windows_registry_keys: vec![
                "Perplexity".to_string(),
                "Perplexity AI".to_string(),
                "Comet".to_string(),
            ],
        });

        // 6. Kimi
        self.register(ProviderDefinition {
            id: ProviderId::Kimi,
            name: "Kimi".to_string(),
            description: "Moonshot AI Kimi desktop application".to_string(),
            vendor: "Moonshot AI".to_string(),
            accent_color: "#7c3aed".to_string(),
            supported_platforms: vec![
                SupportedPlatform::Linux,
                SupportedPlatform::Windows,
                SupportedPlatform::MacOS,
            ],
            candidate_snap_names: vec!["kimi-desktop".to_string(), "kimi".to_string()],
            candidate_desktop_ids: vec![
                "ai-hub-kimi.desktop".to_string(),
                "kimi-desktop-linux.desktop".to_string(),
                "Kimi.desktop".to_string(),
                "kimi-desktop.desktop".to_string(),
                "kimi.desktop".to_string(),
            ],
            candidate_executables: vec!["kimi-desktop".to_string(), "kimi".to_string()],
            candidate_windows_executables: vec![
                "kimi-desktop.exe".to_string(),
                "kimi.exe".to_string(),
                "Kimi.exe".to_string(),
            ],
            main_windows_executables: vec![
                "kimi-desktop.exe".to_string(),
                "kimi.exe".to_string(),
                "Kimi.exe".to_string(),
            ],
            candidate_windows_registry_keys: vec![
                "kimi-desktop".to_string(),
                "Kimi".to_string(),
                "Kimi Assistant".to_string(),
                "Moonshot AI".to_string(),
            ],
        });
    }

    pub fn register(&mut self, definition: ProviderDefinition) {
        self.providers.insert(definition.id, definition);
    }

    pub fn get(&self, id: ProviderId) -> Result<&ProviderDefinition, RuntimeError> {
        self.providers.get(&id).ok_or_else(|| {
            RuntimeError::ProviderNotFound(format!("Provider {} not found in catalog", id.as_str()))
        })
    }

    pub fn list(&self) -> Vec<ProviderDefinition> {
        // Return in canonical order
        ProviderId::ALL
            .iter()
            .filter_map(|id| self.providers.get(id).cloned())
            .collect()
    }

    pub fn len(&self) -> usize {
        self.providers.len()
    }

    pub fn is_empty(&self) -> bool {
        self.providers.is_empty()
    }
}
