// Copyright 2026 System76 <info@system76.com>
// SPDX-License-Identifier: GPL-3.0-only

use cosmic_gpui::{Button, switch};
use gpui::prelude::*;
use gpui::{Context, IntoElement, Window, div, px};
use pop_system_updater_zbus::client::ClientProxy;
use pop_system_updater_zbus::{Config, Interval, Schedule};

use crate::{fl, rt, ui};

#[derive(Default)]
pub struct Page {
    client: Option<ClientProxy<'static>>,
    config: Config,
}

impl Page {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let loaded = rt::spawn(async {
            let client = match rt::system_bus().await {
                Ok(conn) => ClientProxy::new(&conn).await,
                Err(why) => Err(why),
            };
            let config = pop_system_updater_zbus::config::load_system().await;
            (client, config)
        });
        cx.spawn(async move |page, cx| {
            let Ok((client, config)) = loaded.await else {
                return;
            };
            let _ = page.update(cx, |page, cx| {
                page.client = client
                    .inspect_err(|why| tracing::error!(%why, "DBus proxy connection failed"))
                    .ok();
                page.config = config;
                cx.notify();
            });
        })
        .detach();
        Self::default()
    }

    fn set_automatic(&mut self, enable: bool, cx: &mut Context<Self>) {
        self.config.auto_update = enable;
        if let Some(mut client) = self.client.clone() {
            rt::spawn(async move {
                _ = client.auto_update_set(enable).await;
            });
        }
        cx.notify();
    }

    fn set_schedule(&mut self, schedule: Schedule, cx: &mut Context<Self>) {
        self.config.schedule = Some(schedule.clone());
        if let Some(mut client) = self.client.clone() {
            rt::spawn(async move {
                _ = client.update_scheduling_set(schedule).await;
            });
        }
        cx.notify();
    }

    fn schedule(&self) -> Schedule {
        self.config
            .schedule
            .clone()
            .unwrap_or_else(Config::default_schedule)
    }

    /// An hour or minute with buttons to move it, wrapping at `count`.
    fn stepper(
        &self,
        id: &'static str,
        label: String,
        value: u8,
        count: u8,
        set: fn(&mut Schedule, u8),
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let button = |index: usize, name: &'static str, to: u8| {
            Button::new((id, index), name).on_click(cx.listener(move |page, _, _, cx| {
                let mut schedule = page.schedule();
                set(&mut schedule, to);
                page.set_schedule(schedule, cx);
            }))
        };
        let control = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(button(0, "−", (value + count - 1) % count))
            .child(div().w(px(32.0)).text_center().child(format!("{value:02}")))
            .child(button(1, "+", (value + 1) % count));
        ui::setting(label, None, control)
    }
}

impl super::Page for Page {
    fn title(&self) -> String {
        fl!("updates-page")
    }

    fn skippable(&self) -> bool {
        true
    }
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let auto = self.config.auto_update;
        let toggle = switch("automatic", auto, cx)
            .tab_index(0)
            .on_click(cx.listener(move |page, _, _, cx| page.set_automatic(!auto, cx)));
        let mut settings = ui::section(cx).child(ui::setting(
            fl!("updates-page", "automatic-toggle"),
            None,
            toggle,
        ));
        if auto {
            let schedule = self.schedule();
            let intervals = [
                (Interval::Monday, fl!("time-monday")),
                (Interval::Tuesday, fl!("time-tuesday")),
                (Interval::Wednesday, fl!("time-wednesday")),
                (Interval::Thursday, fl!("time-thursday")),
                (Interval::Friday, fl!("time-friday")),
                (Interval::Saturday, fl!("time-saturday")),
                (Interval::Sunday, fl!("time-sunday")),
                (Interval::Weekdays, fl!("time-weekdays")),
            ];
            let days = std::mem::discriminant(&schedule.interval);
            let days =
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.0))
                    .px(px(16.0))
                    .py(px(8.0))
                    .children(intervals.into_iter().enumerate().map(
                        |(index, (interval, name))| {
                            let selected = std::mem::discriminant(&interval) == days;
                            let mut to = schedule.clone();
                            to.interval = interval;
                            Button::new(("day", index), name)
                                .selected(selected)
                                .on_click(cx.listener(move |page, _, _, cx| {
                                    page.set_schedule(to.clone(), cx)
                                }))
                        },
                    ));
            settings = settings
                .child(div().px(px(16.0)).child(fl!("updates-page", "schedule")))
                .child(days)
                .child(self.stepper(
                    "hour",
                    fl!("time-hour"),
                    schedule.hour,
                    24,
                    |schedule, hour| schedule.hour = hour,
                    cx,
                ))
                .child(self.stepper(
                    "minute",
                    fl!("time-minute"),
                    schedule.minute,
                    60,
                    |schedule, minute| schedule.minute = minute,
                    cx,
                ));
        }
        ui::scrolling("updates").child(settings)
    }
}
