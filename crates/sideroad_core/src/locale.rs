//! Language of the messages returned by Apple's servers.

use std::sync::RwLock;

const DEFAULT_LOCALE: &str = "en_US";

static LOCALE: RwLock<String> = RwLock::new(String::new());

/// Sets the locale sent to Apple, such as `fr_FR`, so that Apple writes its
/// error messages in this language. Defaults to `en_US`.
///
/// Ignores locales with other characters than letters, digits and `_`.
pub fn set_locale(locale: &str) {
    if locale.is_empty()
        || !locale
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return;
    }
    *LOCALE.write().unwrap() = locale.to_string();
}

/// Locale such as `fr_FR`, for `X-Apple-Locale`.
pub(crate) fn locale() -> String {
    let locale = LOCALE.read().unwrap();
    if locale.is_empty() {
        DEFAULT_LOCALE.to_string()
    } else {
        locale.clone()
    }
}

/// Language tag such as `fr-FR`, for `Accept-Language`.
pub(crate) fn language_tag() -> String {
    locale().replace('_', "-")
}
