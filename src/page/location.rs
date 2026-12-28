use cosmic_config::cosmic_config_derive::CosmicConfigEntry;
use cosmic_config::{Config, ConfigSet, CosmicConfigEntry};
use cosmic_gpui::{TextInput, TextInputEvent};
use gpui::prelude::*;
use gpui::{Context, Entity, Focusable as _, IntoElement, Subscription, Window, px};
use serde::{Deserialize, Serialize};

use crate::{fl, rt, ui};

static CITIES: &[u8] = include_bytes!("../../res/cities.bitcode-v0-6");

const CONFIG_NAME: &str = "com.system76.CosmicInitialSetup";

#[derive(Default, Debug, Clone, Serialize, Deserialize, PartialEq, CosmicConfigEntry)]
pub struct LocationState {
    pub city_name: String,
    pub timezone: String,
    pub latitude: f64,
    pub longitude: f64,
}

impl LocationState {
    pub fn version() -> u64 {
        1
    }

    pub fn state() -> Result<Config, cosmic_config::Error> {
        Config::new_state(CONFIG_NAME, Self::version())
    }
}

pub struct Page {
    cities: Vec<geonames::City>,
    selected_opt: Option<usize>,
    search: Entity<TextInput>,
    _search_events: Subscription,
    config: Option<Config>,
}

impl Page {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let cities = match geonames::bitcode::decode(CITIES) {
            Ok(ok) => ok,
            Err(err) => {
                tracing::warn!(err = err.to_string(), "failed to decode cities");
                Vec::new()
            }
        };
        let config = LocationState::state().ok();
        let search = cx.new(|cx| {
            TextInput::new(
                fl!(
                    "timezone-and-location-page",
                    "search-the-closest-major-city"
                ),
                cx,
            )
        });
        let search_events = cx.subscribe(&search, |page, _, event, cx| {
            match event {
                TextInputEvent::Changed => page.selected_opt = None,
                // Enter takes the first city found.
                TextInputEvent::Submitted => {
                    if page.selected_opt.is_none()
                        && !page.search.read(cx).text().is_empty()
                        && let Some(&(first, ..)) = page.found(cx).first()
                    {
                        page.select(first);
                    }
                }
            }
            cx.notify();
        });
        Self {
            cities,
            selected_opt: None,
            search,
            _search_events: search_events,
            config,
        }
    }

    /// The cities which match the search, each with the name it matched by and
    /// the usual name if that is another.
    fn found(&self, cx: &gpui::App) -> Vec<(usize, &str, Option<&str>)> {
        //TODO: better search method (fuzzy search?), show alternate names
        let search = self.search.read(cx).text().to_lowercase();
        let matches = |name: &str| name.to_lowercase().contains(&search);
        self.cities
            .iter()
            .enumerate()
            .filter_map(|(i, city)| {
                if search.is_empty() || matches(&city.name) {
                    return Some((i, &*city.name, None));
                }
                city.alternate_names
                    .iter()
                    .find(|name| matches(name))
                    .map(|name| (i, &**name, Some(&*city.name)))
            })
            .take(100)
            .collect()
    }

    fn select(&mut self, selected: usize) {
        self.selected_opt = Some(selected);
        if let Some(city) = self.cities.get(selected) {
            let timezone = city.timezone.clone();

            if let Some(ref config) = self.config {
                let location_state = LocationState {
                    city_name: city.name.to_string(),
                    timezone: city.timezone.to_string(),
                    latitude: city.latitude,
                    longitude: city.longitude,
                };

                if let Err(err) = config.set("selected_location", &location_state) {
                    tracing::warn!(err = err.to_string(), "failed to save location state");
                }
            }

            rt::spawn(async move {
                _ = tokio::process::Command::new("timedatectl")
                    .args(["set-timezone", &timezone])
                    .status()
                    .await;
            });
        }
    }
}

impl super::Page for Page {
    fn title(&self) -> String {
        fl!("timezone-and-location-page")
    }

    fn completed(&self) -> bool {
        self.selected_opt.is_some()
    }

    fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |search, cx| {
            search.set_placeholder(
                fl!(
                    "timezone-and-location-page",
                    "search-the-closest-major-city"
                ),
                cx,
            )
        });
        window.focus(&self.search.focus_handle(cx), cx);
    }
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows: Vec<_> = self
            .found(cx)
            .into_iter()
            .map(|(index, name, usual)| {
                let name = match usual {
                    Some(usual) => format!("{name} ({usual})"),
                    None => name.to_string(),
                };
                ui::choice(
                    ("city", index),
                    name,
                    Some(self.cities[index].timezone.clone().into()),
                    self.selected_opt == Some(index),
                    cx,
                )
                .on_click(cx.listener(move |page, _, _, cx| {
                    page.select(index);
                    cx.notify();
                }))
            })
            .collect();
        ui::searched(
            Some(&self.search),
            ui::scrolling("cities")
                .gap(px(8.0))
                .child(ui::section(cx).children(rows)),
        )
        .child(ui::description(fl!(
            "timezone-and-location-page",
            "geonames-attribution"
        )))
    }
}
