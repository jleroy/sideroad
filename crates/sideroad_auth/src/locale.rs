use std::fmt;

/// Locale sent to Apple, such as `fr_FR`, so that Apple writes its messages
/// in this language.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Locale(String);

impl Locale {
    /// `None` if empty or with other characters than ASCII letters, digits
    /// and `_`, which could break the headers.
    pub fn new(locale: &str) -> Option<Self> {
        let valid = !locale.is_empty()
            && locale
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_');
        valid.then(|| Self(locale.to_owned()))
    }

    /// Language tag such as `fr-FR`, for `Accept-Language`.
    pub fn language_tag(&self) -> String {
        self.0.replace('_', "-")
    }
}

impl Default for Locale {
    fn default() -> Self {
        Self("en_US".to_owned())
    }
}

impl fmt::Display for Locale {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_plain_locales() {
        let locale = Locale::new("fr_FR").unwrap();
        assert_eq!(locale.to_string(), "fr_FR");
        assert_eq!(locale.language_tag(), "fr-FR");
    }

    #[test]
    fn refuses_other_characters() {
        assert_eq!(Locale::new(""), None);
        assert_eq!(Locale::new("fr FR"), None);
        assert_eq!(Locale::new("fr\r\nX: y"), None);
    }

    #[test]
    fn defaults_to_american_english() {
        assert_eq!(Locale::default().to_string(), "en_US");
    }
}
