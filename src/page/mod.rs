use gpui::{AnyElement, AnyView, App, AppContext as _, Context, Entity, Render, Task, Window};

use crate::Setup;

pub mod a11y;
pub mod appearance;
pub mod keyboard;
pub mod language;
pub mod layout;
pub mod location;
pub mod picture;
#[cfg(feature = "pop-os")]
pub mod updates;
pub mod user;
pub mod wifi;

pub enum AppMode {
    NewInstall {
        create_user: bool,
    },
    /// Transitioned from GNOME.
    GnomeTransition,
}

pub trait Page: Render + Sized {
    fn title(&self) -> String;

    fn width(&self) -> f32 {
        640.0
    }

    /// Whether what the page asks for has been given.
    fn completed(&self) -> bool {
        true
    }

    fn optional(&self) -> bool {
        false
    }

    fn skippable(&self) -> bool {
        false
    }

    /// The page has come into view.
    fn open(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}

    /// What is left to do when setup finishes.
    fn apply(&mut self, _cx: &mut Context<Self>) -> Option<Task<Result<(), String>>> {
        None
    }

    /// Drawn over the whole window.
    fn dialog(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> Option<AnyElement> {
        None
    }
}

/// A [`Page`] of any kind.
pub trait Handle {
    fn title(&self, cx: &App) -> String;
    fn width(&self, cx: &App) -> f32;
    fn completed(&self, cx: &App) -> bool;
    fn optional(&self, cx: &App) -> bool;
    fn skippable(&self, cx: &App) -> bool;
    fn view(&self) -> AnyView;
    fn open(&self, window: &mut Window, cx: &mut App);
    fn apply(&self, cx: &mut App) -> Option<Task<Result<(), String>>>;
    fn dialog(&self, window: &mut Window, cx: &mut App) -> Option<AnyElement>;
}

impl<T: Page> Handle for Entity<T> {
    fn title(&self, cx: &App) -> String {
        self.read(cx).title()
    }

    fn width(&self, cx: &App) -> f32 {
        self.read(cx).width()
    }

    fn completed(&self, cx: &App) -> bool {
        self.read(cx).completed()
    }

    fn optional(&self, cx: &App) -> bool {
        self.read(cx).optional()
    }

    fn skippable(&self, cx: &App) -> bool {
        self.read(cx).skippable()
    }

    fn view(&self) -> AnyView {
        self.clone().into()
    }

    fn open(&self, window: &mut Window, cx: &mut App) {
        self.update(cx, |page, cx| page.open(window, cx));
    }

    fn apply(&self, cx: &mut App) -> Option<Task<Result<(), String>>> {
        self.update(cx, |page, cx| page.apply(cx))
    }

    fn dialog(&self, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
        self.update(cx, |page, cx| page.dialog(window, cx))
    }
}

/// Makes a page, and redraws the window around it whenever it changes.
fn add<T: Page>(
    pages: &mut Vec<Box<dyn Handle>>,
    window: &mut Window,
    cx: &mut Context<Setup>,
    new: impl FnOnce(&mut Window, &mut Context<T>) -> T,
) {
    let page = cx.new(|cx| new(window, cx));
    cx.observe(&page, |_, _, cx| cx.notify()).detach();
    pages.push(Box::new(page));
}

pub fn pages(mode: AppMode, window: &mut Window, cx: &mut Context<Setup>) -> Vec<Box<dyn Handle>> {
    let mut pages = Vec::new();
    add(&mut pages, window, cx, |_, cx| a11y::Page::new(cx));

    if let AppMode::NewInstall { create_user } = mode {
        if wifi::device_exists() {
            add(&mut pages, window, cx, |_, cx| wifi::Page::new(cx));
        }

        #[cfg(not(feature = "nixos"))]
        add(&mut pages, window, cx, |_, cx| language::Page::new(cx));

        add(&mut pages, window, cx, |_, cx| keyboard::Page::new(cx));

        if create_user {
            add(&mut pages, window, cx, |_, cx| user::Page::new(cx));
        }

        #[cfg(not(feature = "nixos"))]
        add(&mut pages, window, cx, |_, cx| location::Page::new(cx));

        #[cfg(feature = "pop-os")]
        add(&mut pages, window, cx, |_, cx| updates::Page::new(cx));
    }

    add(&mut pages, window, cx, |_, _| appearance::Page::new());
    add(&mut pages, window, cx, |_, _| layout::Page::new());

    if matches!(mode, AppMode::GnomeTransition) {
        add(&mut pages, window, cx, |_, _| picture::Page::new_apps());
    }

    add(&mut pages, window, cx, |_, _| picture::Page::workflow());
    add(&mut pages, window, cx, |_, _| {
        picture::Page::new_shortcuts()
    });
    add(&mut pages, window, cx, |_, _| picture::Page::launcher());

    pages
}
