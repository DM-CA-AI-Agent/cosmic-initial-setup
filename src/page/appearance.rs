mod preview;

use cosmic_config::{Config, ConfigGet, ConfigSet, CosmicConfigEntry};
use cosmic_gpui::{CosmicTheme as Look, rgba, switch};
use cosmic_theme::{Theme as CosmicTheme, ThemeBuilder, ThemeMode};
use cosmic_theme_bundle_config::bundle::{self, Part};
use gpui::prelude::*;
use gpui::{Context, HighlightStyle, IntoElement, StyledText, Window, div, px};

use crate::{fl, ui};

struct Theme {
    name: String,
    builder: ThemeBuilder,
    theme: CosmicTheme,
    is_dark: bool,
    slug: Option<String>,
}

fn load_theme(bundle: bundle::Bundle) -> Option<Theme> {
    let theme_config = Config::system(
        &bundle::bundle_id(&bundle.slug, Part::Theme),
        Part::Theme.version(),
    )
    .ok()?;
    let builder_config = Config::system(
        &bundle::bundle_id(&bundle.slug, Part::Builder),
        Part::Builder.version(),
    )
    .ok()?;
    let theme = theme_config.get::<CosmicTheme>("base").ok()?;
    let builder = builder_config.get::<ThemeBuilder>("base").ok()?;
    let is_dark = theme.is_dark;
    Some(Theme {
        name: theme.name.clone(),
        builder,
        theme,
        is_dark,
        slug: Some(bundle.slug),
    })
}

fn live_frosted_glass(is_dark: bool) -> bool {
    let config = if is_dark {
        CosmicTheme::dark_config()
    } else {
        CosmicTheme::light_config()
    };
    config
        .ok()
        .and_then(|config| config.get::<bool>("frosted_windows").ok())
        .unwrap_or(false)
}

pub struct Page {
    theme_mode_config: Option<Config>,
    light_theme_config: Option<Config>,
    light_theme_builder_config: Option<Config>,
    dark_theme_config: Option<Config>,
    dark_theme_builder_config: Option<Config>,
    themes: Vec<Theme>,
    selected: usize,
    frosted_glass: bool,
}

impl Page {
    pub fn new() -> Self {
        let theme_mode_config = match ThemeMode::config() {
            Ok(config) => Some(config),
            Err(err) => {
                tracing::warn!(err = err.to_string(), "failed to get theme mode config");
                None
            }
        };

        let themes: Vec<_> = bundle::system_bundles()
            .unwrap_or_default()
            .into_iter()
            .filter(|bundle| {
                matches!(
                    bundle.slug.as_str(),
                    "cosmic-dark"
                        | "cosmic-light"
                        | "dunes-dark"
                        | "dunes-light"
                        | "mirror-grove-dark"
                        | "mirror-grove-light"
                )
            })
            .filter_map(load_theme)
            .collect();

        let theme_mode = ThemeMode::default();
        let frosted_glass = live_frosted_glass(theme_mode.is_dark);
        let live_name = if theme_mode.is_dark {
            CosmicTheme::dark_config()
                .ok()
                .and_then(|config| config.get::<String>("name").ok())
        } else {
            CosmicTheme::light_config()
                .ok()
                .and_then(|config| config.get::<String>("name").ok())
        };
        let selected = live_name
            .and_then(|name| themes.iter().position(|theme| theme.name == name))
            .or_else(|| {
                themes
                    .iter()
                    .position(|theme| theme.is_dark == theme_mode.is_dark)
            })
            .unwrap_or(0);

        Self {
            theme_mode_config,
            dark_theme_config: CosmicTheme::dark_config().ok(),
            dark_theme_builder_config: ThemeBuilder::dark_config().ok(),
            light_theme_config: CosmicTheme::light_config().ok(),
            light_theme_builder_config: ThemeBuilder::light_config().ok(),
            themes,
            selected,
            frosted_glass,
        }
    }

    /// Writes the theme, which this app and the rest of the desktop then take up.
    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(selected_theme) = self.themes.get_mut(index) else {
            return;
        };

        selected_theme.builder.frosted_applets = self.frosted_glass;
        selected_theme.builder.frosted_panel = self.frosted_glass;
        selected_theme.builder.frosted_system_interface = self.frosted_glass;
        selected_theme.builder.frosted_windows = self.frosted_glass;

        let theme = selected_theme.builder.clone().build();
        self.selected = index;

        let (builder_config, theme_config) = if selected_theme.is_dark {
            (
                self.dark_theme_builder_config.as_ref(),
                self.dark_theme_config.as_ref(),
            )
        } else {
            (
                self.light_theme_builder_config.as_ref(),
                self.light_theme_config.as_ref(),
            )
        };

        if let Some(builder_config) = builder_config {
            _ = selected_theme.builder.write_entry(builder_config);
        }

        if let Some(theme_config) = theme_config {
            _ = theme.write_entry(theme_config);
        }

        selected_theme.theme = theme.clone();

        if let Some(theme_mode_config) = &self.theme_mode_config
            && let Err(why) = theme_mode_config.set("is_dark", selected_theme.is_dark)
        {
            tracing::warn!(why = why.to_string(), "failed to set theme mode");
        }

        if let Some(slug) = &selected_theme.slug
            && let Err(why) =
                bundle::apply_background(slug, bundle::Mode::from_is_dark(selected_theme.is_dark))
        {
            tracing::warn!(why = why.to_string(), "failed to apply bundle background");
        }
        cx.notify();
    }
}

impl super::Page for Page {
    fn title(&self) -> String {
        fl!("appearance-page")
    }

    fn skippable(&self) -> bool {
        true
    }
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tiles: Vec<_> = self
            .themes
            .iter()
            .enumerate()
            .map(|(index, theme)| {
                ui::tile(
                    ("theme", index),
                    preview::view(&theme.theme),
                    theme.name.clone(),
                    index == self.selected,
                    cx,
                )
                .on_click(cx.listener(move |page, _, _, cx| page.select(index, cx)))
            })
            .collect();
        let frosted = switch("frosted", self.frosted_glass, cx)
            .tab_index(0)
            .on_click(cx.listener(|page, _, _, cx| {
                page.frosted_glass = !page.frosted_glass;
                page.select(page.selected, cx);
                cx.notify();
            }));
        let effects = ui::section(cx).child(ui::setting(
            fl!("appearance-page", "frosted-glass"),
            Some(fl!("appearance-page", "frosted-description").into()),
            frosted,
        ));
        let accent = rgba(Look::get(cx).accent_text_color());
        // One run of text, so that a long translation wraps as a sentence.
        let label = fl!("appearance-page", "tip");
        let highlight = HighlightStyle {
            color: Some(accent.into()),
            ..Default::default()
        };
        let tip = div().w_full().flex_none().text_center().child(
            StyledText::new(format!("{label} {}", fl!("appearance-page", "effects-tip")))
                .with_highlights([(0..label.len(), highlight)]),
        );
        ui::scrolling("appearance")
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .flex_none()
                    .justify_center()
                    .gap(px(24.0))
                    .children(tiles),
            )
            .child(cosmic_gpui::heading(fl!("appearance-page", "effects")).px(px(16.0)))
            .child(effects)
            .child(tip)
    }
}
