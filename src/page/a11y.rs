use cosmic_gpui::{Button, switch, symbol};
use cosmic_randr_shell::OutputKey;
use cosmic_services::accessibility::{self, AccessibilityEvent, AccessibilityRequest};
use futures::StreamExt;
use futures::channel::mpsc;
use gpui::prelude::*;
use gpui::{Context, IntoElement, Window, div, px};

use crate::{fl, rt, ui};

/// Scales go from 50% to 300% in steps of 25%.
const SCALE_STEPS: usize = 11;

pub struct Page {
    list: cosmic_randr_shell::List,
    /// The displays, by name.
    displays: Vec<OutputKey>,
    display: usize,
    magnifier_enabled: bool,
    reader_enabled: bool,
    scale: usize,
    interface_adjusted_scale: u32,
    magnifier: Option<accessibility::Sender>,
    screen_reader: Option<mpsc::UnboundedSender<bool>>,
}

impl Page {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut page = Self {
            list: cosmic_randr_shell::List::default(),
            displays: Vec::new(),
            display: 0,
            magnifier_enabled: false,
            reader_enabled: false,
            scale: 2,
            interface_adjusted_scale: 0,
            magnifier: None,
            screen_reader: None,
        };
        page.follow_magnifier(cx);
        page.follow_screen_reader(cx);
        page.read_displays(cx);
        page
    }

    fn follow_magnifier(&mut self, cx: &mut Context<Self>) {
        let mut events = match accessibility::compositor(1) {
            Ok((sender, events)) => {
                self.magnifier = Some(sender);
                events
            }
            Err(err) => {
                tracing::warn!(
                    ?err,
                    "Failed to spawn wayland connection for accessibility page"
                );
                return;
            }
        };
        cx.spawn(async move |page, cx| {
            while let Some(event) = events.next().await {
                if let AccessibilityEvent::Magnifier(value) = event {
                    let done = page.update(cx, |page, cx| {
                        page.magnifier_enabled = value;
                        cx.notify();
                    });
                    if done.is_err() {
                        break;
                    }
                }
            }
        })
        .detach();
    }

    fn follow_screen_reader(&mut self, cx: &mut Context<Self>) {
        let (states, mut changes) = mpsc::unbounded();
        let (sender, requests) = mpsc::unbounded();
        // Setup begins with the screen reader on, so that it can be heard by
        // those who can't see the switch.
        let _ = sender.unbounded_send(true);
        self.screen_reader = Some(sender);
        rt::spawn(async move {
            if let Err(err) = accessibility::screen_reader(states, requests).await {
                tracing::error!(?err, "screen reader dbus error");
            }
        });
        cx.spawn(async move |page, cx| {
            while let Some(enabled) = changes.next().await {
                let done = page.update(cx, |page, cx| {
                    page.reader_enabled = enabled;
                    cx.notify();
                });
                if done.is_err() {
                    return;
                }
            }
            // The screen reader can't be reached.
            let _ = page.update(cx, |page, cx| {
                page.screen_reader = None;
                page.reader_enabled = false;
                cx.notify();
            });
        })
        .detach();
    }

    fn read_displays(&mut self, cx: &mut Context<Self>) {
        let list = rt::spawn(cosmic_randr_shell::list());
        cx.spawn(async move |page, cx| {
            let list = match list.await {
                Ok(Ok(list)) => list,
                Ok(Err(why)) => {
                    tracing::debug!("error fetching displays: {}", why);
                    return;
                }
                Err(why) => {
                    tracing::debug!("error fetching displays: {}", why);
                    return;
                }
            };
            let _ = page.update(cx, |page, cx| {
                let mut displays: Vec<_> = list.outputs.iter().map(|(key, _)| key).collect();
                displays.sort_by(|a, b| list.outputs[*a].name.cmp(&list.outputs[*b].name));
                page.list = list;
                page.displays = displays;
                page.set_active_display(0);
                cx.notify();
            });
        })
        .detach();
    }

    fn set_active_display(&mut self, display: usize) {
        let Some(output) = self
            .displays
            .get(display)
            .and_then(|key| self.list.outputs.get(*key))
        else {
            return;
        };

        let scale_u32 = ((output.scale * 100.0) as u32).min(300);
        self.scale = (scale_u32 / 25).checked_sub(2).unwrap_or(2) as usize;
        self.interface_adjusted_scale = ((scale_u32 % 25).min(20) as f32 / 5.0).round() as u32 * 5;
        self.display = display;
    }

    /// Set the scale of the chosen display.
    fn set_scale(&mut self, option: usize, scale_adjust: u32) {
        tracing::debug!("setting scale {option} with {scale_adjust}");
        let Some(&output_id) = self.displays.get(self.display) else {
            return;
        };
        self.scale = option;
        self.interface_adjusted_scale = scale_adjust;

        let Some(output) = self.list.outputs.get_mut(output_id) else {
            return;
        };
        let Some(current) = output.current else {
            return;
        };
        let current = &self.list.modes[current];
        let scale = (option * 25 + 50) as u32 + self.interface_adjusted_scale.min(20);
        output.scale = f64::from(scale) / 100.0;

        let mut command = tokio::process::Command::new("cosmic-randr");
        command
            .arg("mode")
            .arg("--scale")
            .arg(format!("{}.{:02}", scale / 100, scale % 100))
            .arg("--refresh")
            .arg(format!(
                "{}.{:03}",
                current.refresh_rate / 1000,
                current.refresh_rate % 1000
            ))
            .arg(output.name.as_str())
            .arg(current.size.0.to_string())
            .arg(current.size.1.to_string());

        rt::spawn(async move {
            tracing::debug!("running command: {command:?}");
            match command.status().await {
                Ok(status) if status.success() => {}
                Ok(status) => tracing::warn!("cosmic-randr failed: {status}"),
                Err(why) => tracing::warn!("failed to run cosmic-randr: {why}"),
            }
        });
    }

    /// A value with buttons to lower and raise it.
    fn stepper(
        &self,
        id: &'static str,
        value: String,
        lower: Option<(usize, u32)>,
        raise: Option<(usize, u32)>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let button = |name: &'static str, label: &'static str, to: Option<(usize, u32)>| {
            Button::new((name, usize::from(label == "+")), label)
                .disabled(to.is_none())
                .on_click(cx.listener(move |page, _, _, cx| {
                    if let Some((scale, adjust)) = to {
                        page.set_scale(scale, adjust);
                        cx.notify();
                    }
                }))
        };
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(button(id, "−", lower))
            .child(div().w(px(56.0)).text_center().child(value))
            .child(button(id, "+", raise))
    }
}

impl super::Page for Page {
    fn title(&self) -> String {
        fl!("accessibility-page")
    }
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let success = cosmic_gpui::rgba(cosmic_gpui::CosmicTheme::get(cx).success_text_color());
        let reader = switch("screen-reader", self.reader_enabled, cx)
            .tab_index(0)
            .on_click(cx.listener(|page, _, _, cx| {
                let enabled = !page.reader_enabled;
                if let Some(sender) = &page.screen_reader
                    && sender.unbounded_send(enabled).is_ok()
                {
                    page.reader_enabled = enabled;
                }
                cx.notify();
            }));
        let magnifier = switch("magnifier", self.magnifier_enabled, cx)
            .tab_index(0)
            .on_click(cx.listener(|page, _, _, _| {
                if let Some(sender) = &page.magnifier {
                    let enabled = !page.magnifier_enabled;
                    tracing::debug!("toggling magnifier to {enabled}");
                    let _ = sender.send(AccessibilityRequest::Magnifier(enabled));
                }
            }));
        let reader = ui::setting(
            fl!("accessibility-page", "screen-reader"),
            Some("Super + Alt + S".into()),
            div()
                .flex()
                .items_center()
                .gap(px(12.0))
                .when(self.reader_enabled, |row| {
                    row.child(symbol("audio-speakers-symbolic", "🔊", success))
                })
                .child(reader),
        );
        let switches = ui::section(cx).child(reader).child(ui::setting(
            fl!("accessibility-page", "magnifier"),
            Some(fl!("accessibility-page", "magnifier-description").into()),
            magnifier,
        ));

        let (scale, adjust) = (self.scale, self.interface_adjusted_scale);
        let percent = scale * 25 + 50;
        let display = ui::section(cx)
            .child(ui::setting(
                fl!("accessibility-page", "scale"),
                None,
                self.stepper(
                    "scale",
                    format!("{percent}%"),
                    scale.checked_sub(1).map(|scale| (scale, 0)),
                    (scale + 1 < SCALE_STEPS).then_some((scale + 1, 0)),
                    cx,
                ),
            ))
            .child(ui::setting(
                fl!("accessibility-page", "scale-options"),
                None,
                self.stepper(
                    "scale-options",
                    format!("{adjust}%"),
                    adjust.checked_sub(5).map(|adjust| (scale, adjust)),
                    (adjust < 20).then_some((scale, adjust + 5)),
                    cx,
                ),
            ));

        let tabs = (self.displays.len() > 1).then(|| {
            div().flex().justify_center().gap(px(8.0)).children(
                self.displays.iter().enumerate().map(|(index, key)| {
                    let name = self
                        .list
                        .outputs
                        .get(*key)
                        .map_or_else(String::new, |output| output.name.clone());
                    Button::new(("display", index), name)
                        .selected(index == self.display)
                        .on_click(cx.listener(move |page, _, _, cx| {
                            page.set_active_display(index);
                            cx.notify();
                        }))
                }),
            )
        });

        let heading = tabs.is_none().then(|| {
            cosmic_gpui::heading(fl!("accessibility-page", "display-scaling")).px(px(16.0))
        });
        ui::scrolling("accessibility")
            .child(switches)
            .children(tabs)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .gap(px(8.0))
                    .children(heading)
                    .child(display),
            )
    }
}
