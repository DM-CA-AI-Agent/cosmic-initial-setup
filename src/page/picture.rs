//! The pages which only explain something, with a picture.

use gpui::prelude::*;
use gpui::{Context, IntoElement, ObjectFit, div, img, px};

use crate::{fl, ui};

pub struct Page {
    title: fn() -> String,
    description: fn() -> String,
    picture: &'static str,
}

impl Page {
    pub fn launcher() -> Self {
        Self {
            title: || fl!("launcher-page"),
            description: || fl!("launcher-page", "description"),
            picture: "launcher.svg",
        }
    }

    pub fn new_apps() -> Self {
        Self {
            title: || fl!("new-apps-page"),
            description: || fl!("new-apps-page", "description"),
            picture: "new-apps.svg",
        }
    }

    pub fn new_shortcuts() -> Self {
        Self {
            title: || fl!("new-shortcuts-page"),
            description: || fl!("new-shortcuts-page", "description"),
            picture: "new-shortcuts.svg",
        }
    }

    pub fn workflow() -> Self {
        Self {
            title: || fl!("workflow-page"),
            description: || fl!("workflow-page", "description"),
            picture: "workspaces.svg",
        }
    }
}

impl super::Page for Page {
    fn title(&self) -> String {
        (self.title)()
    }

    fn skippable(&self) -> bool {
        true
    }
}

impl Render for Page {
    fn render(&mut self, _: &mut gpui::Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(px(16.0))
            .child(ui::description((self.description)()))
            .child(
                img(self.picture)
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .object_fit(ObjectFit::Contain),
            )
    }
}
