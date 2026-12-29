// Copyright 2023 System76 <info@system76.com>
// SPDX-License-Identifier: GPL-3.0-only

use cosmic_gpui::{Button, ButtonKind, CosmicTheme, Mode, rgba, window_frame};
use gpui::prelude::*;
use gpui::{
    App, AssetSource, Bounds, Context, FocusHandle, IntoElement, KeyBinding, QuitMode,
    SharedString, Window, WindowBounds, WindowDecorations, WindowOptions, actions, div, px, size,
};
use std::borrow::Cow;
use std::path::Path;
use tracing_subscriber::prelude::*;

mod greeter;
mod localize;
mod page;
mod rt;
mod ui;

const APP_ID: &str = "com.system76.CosmicInitialSetup";
const COSMIC_SETUP_DONE_PATH: &str = ".config/cosmic-initial-setup-done";
const GNOME_SETUP_DONE_PATH: &str = ".config/gnome-initial-setup-done";

actions!(initial_setup, [FocusNext, FocusPrevious]);

/// The pictures shown on the pages which only explain something.
struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        let bytes: &[u8] = match path {
            "launcher.svg" => include_bytes!("../res/launcher.svg"),
            "new-apps.svg" => include_bytes!("../res/new-apps.svg"),
            "new-shortcuts.svg" => include_bytes!("../res/new-shortcuts.svg"),
            "workspaces.svg" => include_bytes!("../res/workspaces.svg"),
            _ => return Ok(None),
        };
        Ok(Some(Cow::Borrowed(bytes)))
    }

    fn list(&self, _: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

struct Setup {
    pages: Vec<Box<dyn page::Handle>>,
    index: usize,
    oem_mode: bool,
    /// The settings are being applied, after which the app closes.
    finishing: bool,
    error: Option<String>,
    focus: FocusHandle,
}

impl Setup {
    fn new(mode: page::AppMode, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let oem_mode = matches!(mode, page::AppMode::NewInstall { create_user: true });
        let pages = page::pages(mode, window, cx);
        let focus = cx.focus_handle();
        let mut setup = Self {
            pages,
            index: 0,
            oem_mode,
            finishing: false,
            error: None,
            focus,
        };
        setup.open(0, window, cx);
        setup
    }

    fn open(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index >= self.pages.len() {
            return;
        }
        self.index = index;
        self.error = None;
        // The page takes the focus again if it has somewhere to type.
        window.focus(&self.focus, cx);
        self.pages[index].open(window, cx);
        cx.notify();
    }

    fn finish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.finishing {
            return;
        }
        self.finishing = true;
        self.error = None;
        let mut tasks = Vec::new();
        for page in &self.pages {
            if page.completed(cx) {
                tasks.extend(page.apply(cx));
            }
        }
        let oem_mode = self.oem_mode;
        cx.spawn_in(window, async move |setup, cx| {
            for task in tasks {
                if let Err(why) = task.await {
                    // Stay, rather than log out of a system with no account.
                    let _ = setup.update(cx, |setup, cx| {
                        setup.finishing = false;
                        setup.error = Some(why);
                        cx.notify();
                    });
                    return;
                }
            }
            rt::spawn(async move {
                #[allow(deprecated)]
                if let Some(home) = std::env::home_dir() {
                    _ = std::fs::File::create(home.join(COSMIC_SETUP_DONE_PATH));
                }
                if oem_mode {
                    // Automatically log out from the OEM mode after tasks are finished.
                    _ = tokio::process::Command::new("loginctl")
                        .args(["terminate-user", "cosmic-initial-setup"])
                        .status()
                        .await;
                }
            })
            .await
            .ok();
            let _ = cx.update(|_, cx| cx.quit());
        })
        .detach();
        cx.notify();
    }
}

impl Render for Setup {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let index = self.index;
        let page = &self.pages[index];
        let (title, width) = (page.title(cx), page.width(cx));
        let completed = page.completed(cx) && !self.finishing;
        let (optional, skippable) = (page.optional(cx), page.skippable(cx));
        let view = page.view();
        let dialog = page.dialog(window, cx);
        let theme = CosmicTheme::get(cx);
        let error_color = rgba(theme.destructive_button.base);

        let skip = if optional {
            Some(
                Button::new("skip", fl!("skip"))
                    .kind(ButtonKind::Text)
                    .on_click(
                        cx.listener(move |setup, _, window, cx| setup.open(index + 1, window, cx)),
                    ),
            )
        } else if skippable {
            Some(
                Button::new("skip-all", fl!("skip-setup-and-close"))
                    .kind(ButtonKind::Text)
                    .on_click(cx.listener(|setup, _, window, cx| setup.finish(window, cx))),
            )
        } else {
            None
        };
        let back = index.checked_sub(1).map(|previous| {
            Button::new("back", fl!("back"))
                .on_click(cx.listener(move |setup, _, window, cx| setup.open(previous, window, cx)))
        });
        let forward = if index + 1 < self.pages.len() {
            Button::new("next", fl!("next")).on_click(
                cx.listener(move |setup, _, window, cx| setup.open(index + 1, window, cx)),
            )
        } else {
            Button::new("finish", fl!("finish"))
                .on_click(cx.listener(|setup, _, window, cx| setup.finish(window, cx)))
        }
        .kind(ButtonKind::Suggested)
        .disabled(!completed);

        let body = div()
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .w(px(width))
            .max_w_full()
            .py(px(32.0))
            .gap(px(24.0))
            .child(
                cosmic_gpui::title3(title)
                    .w_full()
                    .flex_none()
                    .text_center(),
            )
            .child(div().flex_1().min_h_0().flex().flex_col().child(view))
            .children(
                self.error
                    .clone()
                    .map(|error| div().text_color(error_color).text_center().child(error)),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.0))
                    .children(skip)
                    .child(div().flex_1())
                    .children(back)
                    .child(forward),
            );

        window_frame(cx)
            .key_context("Setup")
            .track_focus(&self.focus)
            .on_action(cx.listener(|_, _: &FocusNext, window, cx| window.focus_next(cx)))
            .on_action(cx.listener(|_, _: &FocusPrevious, window, cx| window.focus_prev(cx)))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .justify_center()
                    .px(px(16.0))
                    .child(body),
            )
            .children(dialog)
    }
}

fn main() {
    if let Some(file_path) = option_env!("DISABLE_IF_EXISTS")
        && Path::new(file_path).exists()
    {
        return;
    }

    #[allow(deprecated)]
    let Some(home_dir) = std::env::home_dir() else {
        eprintln!("cosmic-initial-setup: there is no home directory");
        std::process::exit(1);
    };

    if home_dir.join(COSMIC_SETUP_DONE_PATH).exists() {
        return;
    }

    let log_level = std::env::var("RUST_LOG")
        .ok()
        .and_then(|level| level.parse::<tracing::Level>().ok())
        .unwrap_or(tracing::Level::INFO);

    let log_format = tracing_subscriber::fmt::format()
        .pretty()
        .without_time()
        .with_line_number(true)
        .with_file(true)
        .with_target(false)
        .with_thread_names(true);

    let log_filter = tracing_subscriber::fmt::Layer::default()
        .with_writer(std::io::stderr)
        .event_format(log_format)
        .with_filter(tracing_subscriber::filter::filter_fn(move |metadata| {
            if metadata.level() == &tracing::Level::INFO {
                return metadata.target() == "cosmic_initial_setup";
            }

            metadata.level() <= &log_level
        }));

    tracing_subscriber::registry().with(log_filter).init();

    localize::localize();

    // Decide which pages to display.
    let mode = if home_dir.join(GNOME_SETUP_DONE_PATH).exists() {
        page::AppMode::GnomeTransition
    } else {
        // If being run by the cosmic-initial-setup user, we are in OEM mode.
        page::AppMode::NewInstall {
            create_user: pwd::Passwd::current_user()
                .is_some_and(|current_user| current_user.name == "cosmic-initial-setup"),
        }
    };

    gpui_platform::application()
        .with_assets(Assets)
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx: &mut App| {
            CosmicTheme::set_mode(Mode::System, cx);
            CosmicTheme::follow_changes(cx);
            cx.bind_keys([
                KeyBinding::new("tab", FocusNext, None),
                KeyBinding::new("shift-tab", FocusPrevious, None),
            ]);

            let bounds = Bounds::centered(None, size(px(900.0), px(650.0)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(360.0), px(300.0))),
                window_decorations: Some(WindowDecorations::Client),
                app_id: Some(APP_ID.into()),
                titlebar: None,
                ..Default::default()
            };
            let opened = cx.open_window(options, |window, cx| {
                cx.new(|cx| Setup::new(mode, window, cx))
            });
            // Without a window there is nothing to close, so quit instead of lingering.
            cx.spawn(async move |cx| {
                if let Err(error) = opened.await {
                    tracing::error!("failed to open the window: {error:#}");
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
            cx.activate(true);
        });
}
