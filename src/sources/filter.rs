use crate::config::models::TagFilterMode;

/// Normalize a tag string for case-insensitive matching across Ghost and Quartz.
///
/// Ghost internal tags have names like `#no-ai` and slugs like `hash-no-ai`.
/// Quartz tags may appear with or without a leading `#` (e.g. `ai-index` or `#ai-index`).
pub fn normalize_tag(raw: &str) -> String {
    let trimmed = raw.trim().to_ascii_lowercase();
    if let Some(rest) = trimmed.strip_prefix("hash-") {
        format!("#{rest}")
    } else {
        trimmed
    }
}

/// Returns `true` if a document carrying `doc_tags` should be indexed under
/// the given per-source `mode` and configured `rules`.
///
/// - `Exclude`: index everything except documents matching any rule tag.
///   Empty `rules` indexes everything.
/// - `Include`: index **only** documents matching at least one rule tag.
///   Empty `rules` excludes everything (explicit opt-in semantics).
pub fn should_index(mode: TagFilterMode, rules: &[String], doc_tags: &[String]) -> bool {
    let normalized_rules: Vec<String> = rules
        .iter()
        .map(|r| normalize_tag(r))
        .filter(|r| !r.is_empty())
        .collect();

    let matches_any = doc_tags.iter().any(|tag| {
        let norm_tag = normalize_tag(tag);
        if norm_tag.is_empty() {
            return false;
        }
        let bare_tag = norm_tag.strip_prefix('#').unwrap_or(&norm_tag);
        normalized_rules.iter().any(|rule| {
            if rule.starts_with('#') {
                // Hidden-tag rule matches `#tag`, `hash-tag`, or bare `tag` if user omitted `#`.
                norm_tag == *rule || bare_tag == &rule[1..]
            } else {
                norm_tag == *rule || bare_tag == rule.as_str()
            }
        })
    });

    match mode {
        TagFilterMode::Exclude => !matches_any,
        TagFilterMode::Include => matches_any,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exclude_mode_skips_matching_hidden_tag() {
        let rules = vec!["#no-ai".to_string()];
        assert!(!should_index(
            TagFilterMode::Exclude,
            &rules,
            &["Homelab".to_string(), "#no-ai".to_string()]
        ));
        assert!(!should_index(
            TagFilterMode::Exclude,
            &rules,
            &["hash-no-ai".to_string()]
        ));
        assert!(!should_index(
            TagFilterMode::Exclude,
            &rules,
            &["#NO-AI".to_string()]
        ));
        assert!(should_index(
            TagFilterMode::Exclude,
            &rules,
            &["Homelab".to_string(), "Rust".to_string()]
        ));
    }

    #[test]
    fn exclude_mode_with_empty_rules_indexes_all() {
        assert!(should_index(TagFilterMode::Exclude, &[], &[]));
        assert!(should_index(
            TagFilterMode::Exclude,
            &[],
            &["anything".to_string()]
        ));
    }

    #[test]
    fn include_mode_only_indexes_matching_tags() {
        let rules = vec!["#ai-index".to_string()];
        assert!(should_index(
            TagFilterMode::Include,
            &rules,
            &["notes".to_string(), "ai-index".to_string()]
        ));
        assert!(should_index(
            TagFilterMode::Include,
            &rules,
            &["hash-ai-index".to_string()]
        ));
        assert!(!should_index(
            TagFilterMode::Include,
            &rules,
            &["notes".to_string()]
        ));
        assert!(!should_index(TagFilterMode::Include, &rules, &[]));
    }

    #[test]
    fn include_mode_with_empty_rules_indexes_nothing() {
        assert!(!should_index(
            TagFilterMode::Include,
            &[],
            &["#ai-index".to_string()]
        ));
    }

    #[test]
    fn multiple_rules_match_any() {
        let rules = vec!["#no-ai".to_string(), "private".to_string()];
        assert!(!should_index(
            TagFilterMode::Exclude,
            &rules,
            &["Private".to_string()]
        ));
        assert!(!should_index(
            TagFilterMode::Exclude,
            &rules,
            &["#no-ai".to_string()]
        ));
        assert!(should_index(
            TagFilterMode::Exclude,
            &rules,
            &["public".to_string()]
        ));
    }
}
