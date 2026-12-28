use cosmic_config::ConfigSet;
use cosmic_gpui::{TextInput, TextInputEvent};
use eyre::Context as _;
use gpui::prelude::*;
use gpui::{Context, Entity, Focusable as _, IntoElement, Subscription, Window};
use slotmap::{DefaultKey, Key, SlotMap};
use std::collections::BTreeSet;

use crate::{fl, rt, ui};

struct PageRefresh {
    config: Option<cosmic_config::Config>,
    available_languages: SlotMap<DefaultKey, SystemLocale>,
    selected: DefaultKey,
}

pub struct Page {
    selected: DefaultKey,
    search: Entity<TextInput>,
    _search_events: Subscription,
    config: Option<cosmic_config::Config>,
    available_languages: SlotMap<DefaultKey, SystemLocale>,
}

impl Page {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| TextInput::new(fl!("type-to-search"), cx));
        let search_events = cx.subscribe(&search, |page, _, event, cx| {
            // Enter takes the first language found.
            if *event == TextInputEvent::Submitted
                && !page.search.read(cx).text().is_empty()
                && let Some(&(first, _)) = page.found(cx).first()
            {
                page.select(first, cx);
            }
            cx.notify();
        });

        let refresh = rt::spawn(refresh());
        cx.spawn(async move |page, cx| {
            let refreshed = match refresh.await {
                Ok(Ok(refreshed)) => refreshed,
                Ok(Err(why)) => {
                    tracing::error!(?why, "failed to get locales from the system");
                    return;
                }
                Err(why) => {
                    tracing::error!(?why, "failed to get locales from the system");
                    return;
                }
            };
            let _ = page.update(cx, |page, cx| {
                page.config = refreshed.config;
                page.available_languages = refreshed.available_languages;
                page.selected = refreshed.selected;
                cx.notify();
            });
        })
        .detach();

        Self {
            selected: DefaultKey::null(),
            search,
            _search_events: search_events,
            config: None,
            available_languages: SlotMap::default(),
        }
    }

    fn found(&self, cx: &gpui::App) -> Vec<(DefaultKey, &str)> {
        //TODO: better search method (fuzzy search?)
        let search = self.search.read(cx).text().to_lowercase();
        self.available_languages
            .iter()
            .filter(|(_, locale)| locale.display_name.to_lowercase().contains(&search))
            .map(|(id, locale)| (id, &*locale.display_name))
            .take(100)
            .collect()
    }

    fn select(&mut self, selected: DefaultKey, cx: &mut Context<Self>) {
        if let Some(locale) = self.available_languages.get(selected) {
            let lang = locale.lang_code.clone();
            rt::spawn(async move {
                if let Err(why) = set_locale(lang.clone(), lang).await {
                    tracing::error!(?why, "failed to set locale via D-Bus");
                }
            });

            if let Some(config) = self.config.as_mut() {
                _ = config.set("system_locales", vec![locale.lang_code.clone()]);
            }

            crate::localize::set_locale(&locale.lang_code);
            // The rest of the window is in the new language too.
            cx.refresh_windows();
        }

        self.selected = selected;
        cx.notify();
    }
}

impl super::Page for Page {
    fn title(&self) -> String {
        fl!("select-language-page")
    }

    fn completed(&self) -> bool {
        !self.selected.is_null()
    }

    fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |search, cx| {
            search.set_placeholder(fl!("type-to-search"), cx)
        });
        window.focus(&self.search.focus_handle(cx), cx);
    }
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows: Vec<_> = self
            .found(cx)
            .into_iter()
            .enumerate()
            .map(|(row, (id, name))| {
                ui::choice(
                    ("language", row),
                    name.to_string(),
                    None,
                    id == self.selected,
                    cx,
                )
                .on_click(cx.listener(move |page, _, _, cx| page.select(id, cx)))
            })
            .collect();
        ui::searched(
            Some(&self.search),
            ui::scrolling("languages").child(ui::section(cx).children(rows)),
        )
    }
}

async fn refresh() -> eyre::Result<PageRefresh> {
    let registry = locales_rs::Registry::new().wrap_err("failed to get locale registry")?;

    let config = cosmic_config::Config::new("com.system76.CosmicSettings", 1).ok();

    let mut available_languages_set = BTreeSet::new();

    // Use 'locale -a' instead of 'localectl list-locales' for OpenRC compatibility
    let output_result = tokio::process::Command::new("locale")
        .arg("-a")
        .output()
        .await;

    let locale_list = match output_result {
        Ok(output) => {
            let output_str = String::from_utf8(output.stdout).unwrap_or_default();
            parse_locale_output(&output_str)
        }
        Err(why) => {
            tracing::error!(?why, "failed to list available locales using 'locale -a'");
            Vec::new()
        }
    };

    let mut available_languages = SlotMap::new();
    let mut selected = DefaultKey::null();

    let current_lang = std::env::var("LANG").ok();
    if let Some(lang) = current_lang.as_ref()
        && let Some(locale) = registry.locale(lang)
    {
        selected = available_languages.insert(localized_locale(&locale, lang.clone()));
    }

    for line in locale_list {
        if Some(line.as_str()) == current_lang.as_deref() {
            continue;
        }

        if let Some(locale) = registry.locale(&line) {
            available_languages_set.insert(localized_locale(&locale, line));
        }
    }

    for language in available_languages_set {
        available_languages.insert(language);
    }

    Ok(PageRefresh {
        config,
        available_languages,
        selected,
    })
}

/// Sets the system locale using D-Bus instead of localectl for OpenRC compatibility.
pub async fn set_locale(lang: String, region: String) -> eyre::Result<()> {
    tracing::debug!("setting locale lang={lang}, region={region}");

    let conn = rt::system_bus()
        .await
        .wrap_err("no connection to the system bus")?;
    let proxy = locale1_zbus::locale1Proxy::new(&conn)
        .await
        .wrap_err("failed to create locale1 D-Bus proxy")?;

    let locale_settings = build_locale_settings(&lang, &region);
    let locale_strs: Vec<&str> = locale_settings.iter().map(|s| s.as_str()).collect();

    proxy
        .set_locale(&locale_strs, true)
        .await
        .wrap_err("failed to set locale via D-Bus")?;

    tracing::debug!("successfully set locale via D-Bus");
    Ok(())
}

fn localized_iso_codes(locale: &locales_rs::Locale) -> (String, String) {
    let mut language = gettextrs::dgettext("iso_639", &locale.language.display_name);
    let country = gettextrs::dgettext("iso_3166", &locale.territory.display_name);

    // Ensure language is title-cased.
    let mut chars = language.chars();
    if let Some(c) = chars.next() {
        language = c.to_uppercase().collect::<String>() + chars.as_str();
    }

    (language, country)
}

fn localized_locale(locale: &locales_rs::Locale, lang_code: String) -> SystemLocale {
    let (language, country) = localized_iso_codes(locale);

    SystemLocale {
        lang_code,
        display_name: format!("{language} ({country})"),
    }
}

#[derive(Clone, Debug)]
pub struct SystemLocale {
    lang_code: String,
    display_name: String,
}

impl Eq for SystemLocale {}

impl Ord for SystemLocale {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.display_name.cmp(&other.display_name)
    }
}

impl PartialOrd for SystemLocale {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for SystemLocale {
    fn eq(&self, other: &Self) -> bool {
        self.display_name == other.display_name
    }
}

/// Parses the output from `locale -a` command and returns a vector of locale strings.
/// Filters out C and POSIX pseudo-locales and accepts only UTF-8 encoded locales.
fn parse_locale_output(output: &str) -> Vec<String> {
    // Regex to match C or POSIX exactly, or followed by a dot (any encoding variant)
    let pseudo_locale_re = regex::Regex::new(r"^(C|POSIX)(\.|$)").unwrap();

    // Regex to match UTF-8 encoding (case insensitive) with optional modifier
    // Matches .utf8 or .utf-8 at end of string, optionally followed by @modifier
    let utf8_re = regex::Regex::new(r"(?i)\.(utf-?8)(@.*)?$").unwrap();

    output
        .lines()
        .map(|line| line.trim())
        .filter(|line| !pseudo_locale_re.is_match(line))
        .filter(|line| utf8_re.is_match(line))
        .map(|line| line.to_string())
        .collect()
}

/// Builds the locale settings array for D-Bus SetLocale call.
/// Sets LANG to the language parameter and all LC_* variables to the region parameter.
fn build_locale_settings(lang: &str, region: &str) -> Vec<String> {
    vec![
        format!("LANG={}", lang),
        format!("LC_ADDRESS={}", region),
        format!("LC_IDENTIFICATION={}", region),
        format!("LC_MEASUREMENT={}", region),
        format!("LC_MONETARY={}", region),
        format!("LC_NAME={}", region),
        format!("LC_NUMERIC={}", region),
        format!("LC_PAPER={}", region),
        format!("LC_TELEPHONE={}", region),
        format!("LC_TIME={}", region),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_locale_output_filters_c_utf8() {
        let output = "C.UTF-8\nen_US.utf8\nde_DE.utf8\n";
        let result = parse_locale_output(output);
        assert!(!result.contains(&"C.UTF-8".to_string()));
        assert_eq!(result.len(), 2);
    }

    #[test]
    fn test_parse_locale_output_handles_empty_input() {
        let output = "";
        let result = parse_locale_output(output);
        assert_eq!(result.len(), 0);
    }

    #[test]
    fn test_parse_locale_output_preserves_locale_strings() {
        let output = "en_US.utf8\nde_DE.utf8\nfr_FR.utf8\n";
        let result = parse_locale_output(output);
        assert_eq!(result.len(), 3);
        assert!(result.contains(&"en_US.utf8".to_string()));
    }

    #[test]
    fn test_build_locale_settings_includes_all_lc_variables() {
        let lang = "en_US.UTF-8";
        let region = "de_DE.UTF-8";
        let settings = build_locale_settings(lang, region);

        assert_eq!(settings.len(), 10);
        assert!(settings.contains(&format!("LANG={}", lang)));
        assert!(settings.contains(&format!("LC_ADDRESS={}", region)));
        assert!(settings.contains(&format!("LC_IDENTIFICATION={}", region)));
        assert!(settings.contains(&format!("LC_MEASUREMENT={}", region)));
        assert!(settings.contains(&format!("LC_MONETARY={}", region)));
        assert!(settings.contains(&format!("LC_NAME={}", region)));
        assert!(settings.contains(&format!("LC_NUMERIC={}", region)));
        assert!(settings.contains(&format!("LC_PAPER={}", region)));
        assert!(settings.contains(&format!("LC_TELEPHONE={}", region)));
        assert!(settings.contains(&format!("LC_TIME={}", region)));
    }

    #[test]
    fn test_build_locale_settings_uses_correct_values() {
        let lang = "fr_FR.UTF-8";
        let region = "en_GB.UTF-8";
        let settings = build_locale_settings(lang, region);

        assert!(settings.iter().any(|s| s == "LANG=fr_FR.UTF-8"));
        assert!(settings.iter().any(|s| s == "LC_TIME=en_GB.UTF-8"));
    }

    #[test]
    fn test_parse_locale_output_filters_any_c_posix_variant() {
        let output = "C\nC.utf8\nC.UTF-8\nPOSIX\nPOSIX.utf8\nC.iso88591\nen_US.utf8\n";
        let result = parse_locale_output(output);

        // Should filter out all C and POSIX variants
        assert!(!result.contains(&"C".to_string()));
        assert!(!result.contains(&"C.utf8".to_string()));
        assert!(!result.contains(&"C.UTF-8".to_string()));
        assert!(!result.contains(&"POSIX".to_string()));
        assert!(!result.contains(&"POSIX.utf8".to_string()));
        assert!(!result.contains(&"C.iso88591".to_string()));

        // Should keep real locales
        assert!(result.contains(&"en_US.utf8".to_string()));
        assert_eq!(result.len(), 1);
    }

    #[test]
    fn test_parse_locale_output_accepts_only_utf8_locales() {
        let output = "en_US.utf8\nen_US.UTF-8\nde_DE.iso88591\nfr_FR\nes_ES.utf8\n";
        let result = parse_locale_output(output);

        // Should accept UTF-8 encoded locales (case insensitive)
        assert!(result.contains(&"en_US.utf8".to_string()));
        assert!(result.contains(&"en_US.UTF-8".to_string()));
        assert!(result.contains(&"es_ES.utf8".to_string()));

        // Should reject non-UTF-8 encodings
        assert!(!result.contains(&"de_DE.iso88591".to_string()));

        // Should reject locales without explicit encoding
        assert!(!result.contains(&"fr_FR".to_string()));

        assert_eq!(result.len(), 3);
    }

    #[test]
    fn test_parse_locale_output_comprehensive_filtering() {
        // Test comprehensive scenario matching cosmic-settings PR #1961
        let output = concat!(
            "C\n",
            "C.utf8\n",
            "C.UTF-8\n",
            "POSIX\n",
            "POSIX.utf8\n",
            "C.iso88591\n",
            "en_US.utf8\n",
            "en_US.UTF-8\n",
            "de_DE.utf8\n",
            "fr_FR.UTF-8\n",
            "es_ES.iso88591\n",
            "ca_ES.utf8@valencia\n", // Locale with modifier
            "ar_IN\n",               // No encoding specified
            "\n",                    // Empty line
        );
        let result = parse_locale_output(output);

        // Should filter all C and POSIX variants
        assert!(!result.iter().any(|s| s.starts_with("C")));
        assert!(!result.iter().any(|s| s.starts_with("POSIX")));

        // Should accept UTF-8 locales (case insensitive)
        assert!(result.contains(&"en_US.utf8".to_string()));
        assert!(result.contains(&"en_US.UTF-8".to_string()));
        assert!(result.contains(&"de_DE.utf8".to_string()));
        assert!(result.contains(&"fr_FR.UTF-8".to_string()));

        // Should accept UTF-8 locales with modifiers
        assert!(result.contains(&"ca_ES.utf8@valencia".to_string()));

        // Should reject non-UTF-8 encodings and locales without encoding
        assert!(!result.contains(&"es_ES.iso88591".to_string()));
        assert!(!result.contains(&"ar_IN".to_string()));

        // Should handle empty lines
        assert!(!result.contains(&"".to_string()));

        assert_eq!(result.len(), 5);
    }

    #[test]
    fn test_parse_locale_output_filters_pseudo_locales() {
        let output = "C\nC.utf8\nC.UTF-8\nPOSIX\nen_US.utf8\nde_DE.UTF-8\n";
        let result = parse_locale_output(output);

        // Should filter out all C and POSIX variants
        assert!(!result.contains(&"C".to_string()));
        assert!(!result.contains(&"C.utf8".to_string()));
        assert!(!result.contains(&"C.UTF-8".to_string()));
        assert!(!result.contains(&"POSIX".to_string()));

        // Should keep actual locales
        assert!(result.contains(&"en_US.utf8".to_string()));
        assert!(result.contains(&"de_DE.UTF-8".to_string()));
        assert_eq!(result.len(), 2);
    }

    #[test]
    fn test_parse_locale_output_handles_whitespace() {
        let output = " en_US.utf8 \n\t de_DE.UTF-8\t\n fr_FR.utf8 \n";
        let result = parse_locale_output(output);

        // Should handle leading/trailing whitespace
        assert!(result.contains(&"en_US.utf8".to_string()));
        assert!(result.contains(&"de_DE.UTF-8".to_string()));
        assert!(result.contains(&"fr_FR.utf8".to_string()));
        assert_eq!(result.len(), 3);
    }

    #[test]
    fn test_parse_locale_output_handles_empty_lines() {
        let output = "en_US.utf8\n\n\nde_DE.UTF-8\n\n";
        let result = parse_locale_output(output);

        // Should skip empty lines
        assert!(result.contains(&"en_US.utf8".to_string()));
        assert!(result.contains(&"de_DE.UTF-8".to_string()));
        assert_eq!(result.len(), 2);
    }

    #[test]
    fn test_parse_locale_output_catalan_not_filtered_as_pseudo() {
        let output = "C\nca_ES.UTF-8\nca_ES.utf8\ncs_CZ.UTF-8\nen_US.utf8\n";
        let result = parse_locale_output(output);

        // Should filter out C but not Catalan (ca_*) or Czech (cs_*)
        assert!(!result.contains(&"C".to_string()));
        assert!(result.contains(&"ca_ES.UTF-8".to_string()));
        assert!(result.contains(&"ca_ES.utf8".to_string()));
        assert!(result.contains(&"cs_CZ.UTF-8".to_string()));
        assert_eq!(result.len(), 4);
    }

    #[test]
    fn test_parse_locale_output_handles_locale_modifiers() {
        let output = "en_US.UTF-8@euro\nca_ES.UTF-8@valencia\nde_DE.utf8\n";
        let result = parse_locale_output(output);

        // Locales with modifiers should be accepted
        assert!(result.contains(&"en_US.UTF-8@euro".to_string()));
        assert!(result.contains(&"ca_ES.UTF-8@valencia".to_string()));
        assert!(result.contains(&"de_DE.utf8".to_string()));
        assert_eq!(result.len(), 3);
    }

    #[test]
    fn test_parse_locale_output_case_variations() {
        let output = "en_US.UTF-8\nen_US.utf-8\nen_US.utf8\nen_US.UTF8\nde_DE.Utf8\n";
        let result = parse_locale_output(output);

        // All case variations should be accepted (case-insensitive regex)
        assert!(result.contains(&"en_US.UTF-8".to_string()));
        assert!(result.contains(&"en_US.utf-8".to_string()));
        assert!(result.contains(&"en_US.utf8".to_string()));
        assert!(result.contains(&"en_US.UTF8".to_string()));
        assert!(result.contains(&"de_DE.Utf8".to_string()));
        assert_eq!(result.len(), 5);
    }
}
