//! A small drawing of the desktop in a theme's colours.

use cosmic_gpui::rgba;
use cosmic_theme::Theme as CosmicTheme;
use gpui::prelude::*;
use gpui::{Div, Rgba, div, px};

#[derive(Clone, Copy)]
struct Colors {
    base: Rgba,
    divider: Rgba,
    primary_container: Rgba,
    primary_widget: Rgba,
    secondary_widget: Rgba,
    on: Rgba,
    accent: Rgba,
}

impl Colors {
    fn new(theme: &CosmicTheme) -> Self {
        Self {
            base: opaque(rgba(theme.bg_color())),
            divider: opaque(rgba(theme.bg_divider())),
            primary_container: opaque(rgba(theme.primary_container_color())),
            primary_widget: opaque(rgba(theme.primary_component_color())),
            secondary_widget: opaque(rgba(theme.secondary_component_color())),
            on: opaque(rgba(theme.on_bg_color())),
            accent: opaque(rgba(theme.accent_color())),
        }
    }
}

fn opaque(color: Rgba) -> Rgba {
    Rgba { a: 1.0, ..color }
}

fn block(color: Rgba, radius: f32) -> Div {
    div().flex_none().bg(color).rounded(px(radius))
}

fn card_row(color: Rgba) -> Div {
    div()
        .flex()
        .gap(px(4.0))
        .children((0..3).map(|_| block(color, 2.0).flex_1().h(px(16.0))))
}

pub fn view(theme: &CosmicTheme) -> Div {
    let colors = Colors::new(theme);
    let marked = |index| if index == 1 { colors.accent } else { colors.on };

    let sidebar = block(colors.secondary_widget, 2.0)
        .flex()
        .flex_col()
        .gap(px(4.0))
        .w(px(26.0))
        .h_full()
        .px(px(3.0))
        .py(px(3.0))
        .children((0..5).map(|index| block(marked(index), 1.25).w(px(20.0)).h(px(2.5))));
    let main = div()
        .flex()
        .flex_col()
        .flex_1()
        .gap(px(4.0))
        .px(px(4.0))
        .py(px(3.0))
        .child(card_row(colors.primary_widget))
        .child(card_row(colors.primary_widget));
    let content = block(colors.divider, 0.0)
        .w_full()
        .h(px(64.0))
        .p(px(2.0))
        .child(
            block(colors.primary_container, 4.0)
                .flex()
                .gap(px(2.0))
                .size_full()
                .p(px(2.0))
                .child(sidebar)
                .child(main),
        );
    let dots = div()
        .flex()
        .justify_center()
        .items_center()
        .gap(px(5.0))
        .h(px(6.0))
        .children((0..4).map(|index| block(marked(index), 2.5).size(px(5.0))));

    block(colors.base, 6.0)
        .flex()
        .flex_col()
        .gap(px(1.0))
        .w(px(144.0))
        .h(px(81.0))
        .pt(px(6.0))
        .border_1()
        .border_color(colors.divider)
        .overflow_hidden()
        .child(content)
        .child(dots)
}
