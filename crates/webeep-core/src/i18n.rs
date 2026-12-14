//! The subset of i18next the original app used: namespaced JSON bundles, `_one`/`_other`
//! plural suffixes, `{{name}}` interpolation with i18next's default HTML escaping, and
//! fallback to English.

use std::sync::LazyLock;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A UI language. The original only shipped Italian and English.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    It,
    #[default]
    En,
}

impl Language {
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Self::It => "it",
            Self::En => "en",
        }
    }

    /// The default for a fresh install: Italian if the system region is Italy.
    #[must_use]
    pub fn from_country_code(country: Option<&str>) -> Self {
        if country.is_some_and(|c| c.eq_ignore_ascii_case("IT")) {
            Self::It
        } else {
            Self::En
        }
    }
}

/// A translation namespace, one JSON file per language.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Namespace {
    Client,
    Notifications,
    Tray,
}

struct Bundle {
    client: Value,
    notifications: Value,
    tray: Value,
}

impl Bundle {
    fn parse(client: &str, notifications: &str, tray: &str) -> Self {
        let parse = |s: &str| serde_json::from_str(s).expect("bundled locale is valid JSON");
        Self {
            client: parse(client),
            notifications: parse(notifications),
            tray: parse(tray),
        }
    }

    fn namespace(&self, ns: Namespace) -> &Value {
        match ns {
            Namespace::Client => &self.client,
            Namespace::Notifications => &self.notifications,
            Namespace::Tray => &self.tray,
        }
    }
}

static EN: LazyLock<Bundle> = LazyLock::new(|| {
    Bundle::parse(
        include_str!("../locales/en/client.json"),
        include_str!("../locales/en/notifications.json"),
        include_str!("../locales/en/tray.json"),
    )
});
static IT: LazyLock<Bundle> = LazyLock::new(|| {
    Bundle::parse(
        include_str!("../locales/it/client.json"),
        include_str!("../locales/it/notifications.json"),
        include_str!("../locales/it/tray.json"),
    )
});

/// Translates keys for one language.
#[derive(Debug, Clone, Copy)]
pub struct Translator {
    pub language: Language,
}

impl Translator {
    #[must_use]
    pub fn new(language: Language) -> Self {
        Self { language }
    }

    /// Plain lookup, e.g. `t(Namespace::Client, "settings.logout")`.
    #[must_use]
    pub fn t(&self, ns: Namespace, key: &str) -> String {
        self.t_with(ns, key, None, &[])
    }

    /// Plural-aware lookup: `key_one` when `count == 1`, `key_other` otherwise, falling
    /// back to `key` itself. `{{count}}` is interpolated.
    #[must_use]
    pub fn t_count(&self, ns: Namespace, key: &str, count: i64) -> String {
        self.t_with(ns, key, Some(count), &[])
    }

    /// Full lookup with interpolation variables. Values are HTML-escaped, as i18next does by
    /// default (`escapeValue: true`); `count` is a number and never needs escaping.
    #[must_use]
    pub fn t_with(
        &self,
        ns: Namespace,
        key: &str,
        count: Option<i64>,
        vars: &[(&str, &str)],
    ) -> String {
        let template = self
            .lookup(self.language, ns, key, count)
            .or_else(|| self.lookup(Language::En, ns, key, count))
            .unwrap_or_else(|| key.to_owned());
        interpolate(&template, count, vars)
    }

    fn lookup(
        &self,
        language: Language,
        ns: Namespace,
        key: &str,
        count: Option<i64>,
    ) -> Option<String> {
        let bundle = match language {
            Language::It => &*IT,
            Language::En => &*EN,
        };
        let root = bundle.namespace(ns);
        if let Some(count) = count {
            let suffix = if count == 1 { "_one" } else { "_other" };
            if let Some(found) = resolve(root, &format!("{key}{suffix}")) {
                return Some(found);
            }
        }
        resolve(root, key)
    }
}

fn resolve(root: &Value, key: &str) -> Option<String> {
    let mut node = root;
    for part in key.split('.') {
        node = node.get(part)?;
    }
    node.as_str().map(str::to_owned)
}

fn interpolate(template: &str, count: Option<i64>, vars: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else {
            out.push_str(&rest[start..]);
            return out;
        };
        let name = after[..end].trim();
        if name == "count" {
            match count {
                Some(count) => out.push_str(&count.to_string()),
                None => out.push_str(&rest[start..start + 2 + end + 2]),
            }
        } else if let Some((_, value)) = vars.iter().find(|(k, _)| *k == name) {
            out.push_str(&escape_html(value));
        } else {
            out.push_str(&rest[start..start + 2 + end + 2]);
        }
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    out
}

/// i18next's default `escape` function.
fn escape_html(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            '/' => out.push_str("&#x2F;"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plural_and_interpolation() {
        let en = Translator::new(Language::En);
        assert_eq!(
            en.t_count(Namespace::Client, "mainView.readableTime.minute", 1),
            "One minute ago"
        );
        assert_eq!(
            en.t_count(Namespace::Client, "mainView.readableTime.minute", 5),
            "5 minutes ago"
        );
        let it = Translator::new(Language::It);
        assert_eq!(
            it.t_count(Namespace::Client, "syncSettings.ai.hour", 2),
            "2 ore"
        );
        assert_eq!(
            it.t(Namespace::Client, "syncSettings.ai.week"),
            "1 settimana"
        );
    }

    #[test]
    fn variables_are_escaped_like_i18next() {
        let en = Translator::new(Language::En);
        let body = en.t_with(
            Namespace::Notifications,
            "newFiles.body.singleFile",
            None,
            &[("filename", "a&b.pdf"), ("coursename", "C")],
        );
        assert_eq!(body, "a&amp;b.pdf has been downloaded in C");
    }

    #[test]
    fn missing_keys_fall_back() {
        let it = Translator::new(Language::It);
        assert_eq!(it.t(Namespace::Client, "no.such.key"), "no.such.key");
    }
}
