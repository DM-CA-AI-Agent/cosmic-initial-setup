use std::cmp;

use cosmic_comp_config::{KeyboardConfig, XkbConfig};
use cosmic_config::{ConfigGet, ConfigSet};
use cosmic_gpui::{TextInput, TextInputEvent};
use gpui::prelude::*;
use gpui::{Context, Entity, Focusable as _, IntoElement, Subscription, Window};
use slotmap::{DefaultKey, SlotMap};

use crate::{fl, ui};

pub type Locale = String;
pub type Variant = String;
pub type Description = String;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LayoutSource {
    Base,
    Extra,
}

pub struct Page {
    search: Entity<TextInput>,
    _search_events: Subscription,
    selected_opt: Option<DefaultKey>,
    config: Option<cosmic_config::Config>,
    xkb: XkbConfig,
    keyboard_config: KeyboardConfig,
    keyboard_layouts: SlotMap<DefaultKey, (Locale, Variant, Description, LayoutSource)>,
    active_layouts: Vec<DefaultKey>,
}

impl Page {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| TextInput::new(fl!("type-to-search"), cx));
        let search_events = cx.subscribe(&search, |page, _, event, cx| {
            if *event == TextInputEvent::Changed {
                page.selected_opt = None;
                cx.notify();
            }
        });
        let config = cosmic_config::Config::new("com.system76.CosmicComp", 1)
            .inspect_err(|why| tracing::error!(?why, "failed to open the compositor's settings"))
            .ok();
        let mut page = Self {
            search,
            _search_events: search_events,
            selected_opt: None,
            keyboard_layouts: SlotMap::new(),
            active_layouts: Vec::new(),
            xkb: XkbConfig::default(),
            keyboard_config: KeyboardConfig::default(),
            config,
        };
        page.read_layouts();
        page
    }

    fn select(&mut self, selected: DefaultKey) {
        self.selected_opt = Some(selected);
        self.active_layouts = vec![selected];
        self.update_xkb_config();
    }

    fn update_xkb_config(&mut self) {
        fn update_xkb_config(
            config: &cosmic_config::Config,
            xkb: &mut XkbConfig,
            active_layouts: &mut dyn Iterator<Item = (&str, &str)>,
        ) -> Result<(), cosmic_config::Error> {
            let mut new_layout = String::new();
            let mut new_variant = String::new();

            for (locale, variant) in active_layouts {
                new_layout.push_str(locale);
                new_layout.push(',');
                new_variant.push_str(variant);
                new_variant.push(',');
            }

            let _excess_comma = new_layout.pop();
            let _excess_comma = new_variant.pop();

            xkb.layout = new_layout;
            xkb.variant = new_variant;

            config.set("xkb_config", xkb)
        }

        let Some(config) = &self.config else {
            return;
        };
        let result = update_xkb_config(
            config,
            &mut self.xkb,
            &mut self
                .active_layouts
                .iter()
                .filter_map(|id| self.keyboard_layouts.get(*id))
                .map(|(locale, variant, _description, _source)| {
                    (locale.as_str(), variant.as_str())
                }),
        );

        if let Err(why) = result {
            tracing::error!(?why, "Failed to set config 'xkb_config'");
        }
    }

    fn read_layouts(&mut self) {
        let Some(config) = &self.config else {
            return;
        };
        self.xkb = config.get("xkb_config").unwrap_or_else(|why| {
            if why.is_err() {
                tracing::error!(?why, "Failed to read xkb_config");
            }

            XkbConfig::default()
        });

        self.keyboard_config = config.get("keyboard_config").unwrap_or_else(|why| {
            if why.is_err() {
                tracing::error!(?why, "Failed to read keyboard_config");
            }

            KeyboardConfig::default()
        });

        match (
            xkb_data::keyboard_layouts(),
            xkb_data::extra_keyboard_layouts(),
        ) {
            (Ok(base_layouts), Ok(extra_layouts)) => {
                self.active_layouts.clear();
                self.keyboard_layouts.clear();

                let mut sorted_layouts = base_layouts
                    .layouts()
                    .iter()
                    .map(|layout| (layout, LayoutSource::Base))
                    .chain(
                        extra_layouts
                            .layouts()
                            .iter()
                            .map(|layout| (layout, LayoutSource::Extra)),
                    )
                    .collect::<Vec<_>>();

                sorted_layouts.sort_unstable_by(|(a, _), (b, _)| {
                    match (a.name(), b.name()) {
                        // Place US at the top of the list as it's the default
                        ("us", _) => cmp::Ordering::Less,
                        (_, "us") => cmp::Ordering::Greater,
                        // Place custom at the bottom
                        ("custom", _) => cmp::Ordering::Greater,
                        (_, "custom") => cmp::Ordering::Less,
                        // Compare everything else by description because it looks nicer (e.g. all
                        // English grouped together)
                        _ => a
                            .description()
                            .partial_cmp(b.description())
                            .expect("`str` is always comparable"),
                    }
                });

                for (layout, source) in sorted_layouts {
                    self.keyboard_layouts.insert((
                        layout.name().to_owned(),
                        String::new(),
                        gettextrs::dgettext("xkeyboard-config", layout.description()),
                        source.clone(),
                    ));

                    if let Some(variants) = layout.variants().map(|variants| {
                        variants.iter().map(|variant| {
                            (
                                layout.name().to_owned(),
                                variant.name().to_owned(),
                                gettextrs::dgettext("xkeyboard-config", variant.description()),
                                source.clone(),
                            )
                        })
                    }) {
                        let mut variants: Vec<_> = variants.collect();
                        variants.sort_unstable_by(|(_, _, desc_a, _), (_, _, desc_b, _)| {
                            desc_a
                                .partial_cmp(desc_b)
                                .expect("`str` is always comparable")
                        });

                        for (layout_name, name, description, source) in variants {
                            self.keyboard_layouts
                                .insert((layout_name, name, description, source));
                        }
                    }
                }

                // Xkb layouts currently enabled.
                let layouts = if self.xkb.layout.is_empty() {
                    "us"
                } else {
                    &self.xkb.layout
                }
                .split_terminator(',');

                // Xkb variants for each layout. Repeat empty strings in case there's more layouts than variants.
                let variants = self
                    .xkb
                    .variant
                    .split_terminator(',')
                    .chain(std::iter::repeat(""));

                for (layout, variant) in layouts.zip(variants) {
                    for (id, (xkb_layout, xkb_variant, _desc, _source)) in &self.keyboard_layouts {
                        if layout == xkb_layout && variant == xkb_variant {
                            self.active_layouts.push(id);
                            break;
                        }
                    }
                }

                self.selected_opt = self.active_layouts.first().cloned();
            }
            (Err(why), _) | (_, Err(why)) => {
                tracing::error!(?why, "failed to get keyboard layouts");
            }
        }
    }
}

impl super::Page for Page {
    fn title(&self) -> String {
        fl!("keyboard-layout-page")
    }

    fn completed(&self) -> bool {
        self.selected_opt.is_some()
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
        let search = self.search.read(cx).text().to_lowercase();
        let rows: Vec<_> = self
            .keyboard_layouts
            .iter()
            .filter(|(_, (_, _, description, _))| description.to_lowercase().contains(&search))
            .enumerate()
            .map(|(row, (id, (_, variant, description, _)))| {
                ui::choice(
                    ("layout", row),
                    description.clone(),
                    (!variant.is_empty()).then(|| variant.clone().into()),
                    Some(id) == self.selected_opt,
                    cx,
                )
                .on_click(cx.listener(move |page, _, _, cx| {
                    page.select(id);
                    cx.notify();
                }))
            })
            .collect();
        ui::searched(
            Some(&self.search),
            ui::scrolling("layouts").child(ui::section(cx).children(rows)),
        )
    }
}
