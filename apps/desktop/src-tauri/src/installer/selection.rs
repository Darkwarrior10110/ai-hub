use super::catalog::InstallerCatalog;
use crate::domain::provider::ProviderId;
use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UserSelection {
    All,
    Selected(Vec<ProviderId>),
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelectionError {
    EmptyInput,
    InvalidEntry(String),
    IndexOutOfRange(usize),
}

impl std::fmt::Display for SelectionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EmptyInput => write!(f, "Selection cannot be empty. Please enter provider numbers, 'all', or 'q' to cancel."),
            Self::InvalidEntry(s) => write!(f, "Invalid selection entry: '{s}'. Expected number, provider ID, or 'all'."),
            Self::IndexOutOfRange(idx) => write!(f, "Provider index {idx} is out of range."),
        }
    }
}

impl std::error::Error for SelectionError {}

pub fn parse_user_selection(
    input: &str,
    catalog: &InstallerCatalog,
) -> Result<UserSelection, SelectionError> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(SelectionError::EmptyInput);
    }

    let lower = trimmed.to_lowercase();
    if matches!(lower.as_str(), "q" | "quit" | "cancel" | "exit") {
        return Ok(UserSelection::Cancel);
    }

    // "all" option or entering the (catalog.len() + 1) option
    let all_idx = catalog.len() + 1;
    if lower == "all" || lower == all_idx.to_string() {
        let all_ids = catalog.list().iter().map(|s| s.id).collect();
        return Ok(UserSelection::Selected(all_ids));
    }

    // Split by commas, semicolons, or whitespace
    let tokens: Vec<&str> = trimmed
        .split(|c: char| c == ',' || c == ';' || c.is_whitespace())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();

    if tokens.is_empty() {
        return Err(SelectionError::EmptyInput);
    }

    let mut selected_ids = Vec::new();
    let mut seen = HashSet::new();

    for token in tokens {
        let token_lower = token.to_lowercase();

        if matches!(token_lower.as_str(), "q" | "quit" | "cancel" | "exit") {
            return Ok(UserSelection::Cancel);
        }

        if token_lower == "all" || token == all_idx.to_string() {
            let all_ids = catalog.list().iter().map(|s| s.id).collect();
            return Ok(UserSelection::Selected(all_ids));
        }

        // Try numeric index (1-based)
        if let Ok(num) = token.parse::<usize>() {
            if num == 0 || num > catalog.len() {
                return Err(SelectionError::IndexOutOfRange(num));
            }
            let spec = catalog
                .get_by_index(num - 1)
                .ok_or(SelectionError::IndexOutOfRange(num))?;
            if seen.insert(spec.id) {
                selected_ids.push(spec.id);
            }
        } else {
            // Try provider slug / name
            let found = catalog.list().iter().find(|s| {
                s.id.as_str().eq_ignore_ascii_case(&token_lower)
                    || s.display_name.eq_ignore_ascii_case(&token_lower)
            });

            if let Some(spec) = found {
                if seen.insert(spec.id) {
                    selected_ids.push(spec.id);
                }
            } else {
                return Err(SelectionError::InvalidEntry(token.to_string()));
            }
        }
    }

    if selected_ids.is_empty() {
        return Err(SelectionError::EmptyInput);
    }

    Ok(UserSelection::Selected(selected_ids))
}
