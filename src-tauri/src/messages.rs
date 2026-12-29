use crate::config::ConfigManager;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Locale {
    #[default]
    En,
    Ja,
}

impl Locale {
    /// Resolves a UI language tag (`"ja"`, `"ja-JP"`, `"en-US"`, `"en-GB"`, etc.) into `Locale`.
    pub fn from_language_tag(tag: &str) -> Self {
        let normalized = tag.trim().to_ascii_lowercase();
        if normalized == "ja" || normalized.starts_with("ja-") || normalized.starts_with("ja_") {
            Self::Ja
        } else {
            Self::En
        }
    }
}

pub fn current_locale(config_manager: &ConfigManager) -> Locale {
    Locale::from_language_tag(&config_manager.load().general.language)
}

pub const fn pick<'a>(locale: Locale, en: &'a str, ja: &'a str) -> &'a str {
    match locale {
        Locale::En => en,
        Locale::Ja => ja,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_locale_from_language_tag() {
        assert_eq!(Locale::from_language_tag("ja"), Locale::Ja);
        assert_eq!(Locale::from_language_tag("ja-JP"), Locale::Ja);
        assert_eq!(Locale::from_language_tag(" JA "), Locale::Ja);
        assert_eq!(Locale::from_language_tag("en-US"), Locale::En);
        assert_eq!(Locale::from_language_tag("en-GB"), Locale::En);
        assert_eq!(Locale::from_language_tag(""), Locale::En);
        assert_eq!(Locale::from_language_tag("fr-FR"), Locale::En);
    }

    #[test]
    fn test_pick() {
        assert_eq!(pick(Locale::En, "hello", "こんにちは"), "hello");
        assert_eq!(pick(Locale::Ja, "hello", "こんにちは"), "こんにちは");
    }
}
