// SPDX-License-Identifier: GPL-3.0-only

//! Pieces the pages are built from.

use cosmic_gpui::{CosmicTheme, TextInput, radius, rgba, symbol};
use gpui::prelude::*;
use gpui::{
    AnyElement, App, Div, ElementId, Entity, FontWeight, SharedString, Stateful, deferred, div, px,
};

/// A line of explanation under a title or a list.
pub fn description(text: impl Into<SharedString>) -> Div {
    cosmic_gpui::body(text).w_full().flex_none().text_center()
}

/// A rounded panel which lines are listed in.
pub fn section(cx: &App) -> Div {
    let theme = CosmicTheme::get(cx);
    let component = &theme.background(false).component;
    div()
        .flex()
        .flex_col()
        .flex_none()
        .py(px(4.0))
        .rounded(radius(theme.radius_s()))
        .bg(rgba(component.base))
        .text_color(rgba(component.on))
}

/// A column which scrolls when its lines don't fit.
pub fn scrolling(id: impl Into<ElementId>) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .gap(px(16.0))
        .overflow_y_scroll()
}

/// A setting, with what changes it at the end of the line.
pub fn setting(
    title: impl Into<SharedString>,
    detail: Option<SharedString>,
    control: impl IntoElement,
) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(12.0))
        .px(px(16.0))
        .py(px(8.0))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(title.into())
                .children(detail.map(cosmic_gpui::caption)),
        )
        .child(control)
}

/// A line of a list which one thing is chosen from.
pub fn choice(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    detail: Option<SharedString>,
    selected: bool,
    cx: &App,
) -> Stateful<Div> {
    let theme = CosmicTheme::get(cx);
    let hover = rgba(theme.background(false).component.hover);
    let accent = rgba(theme.accent_text_color());
    let ring = rgba(theme.accent_color());
    div()
        .id(id)
        .tab_index(0)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(12.0))
        .px(px(16.0))
        .py(px(8.0))
        .border_2()
        .border_color(gpui::transparent_black())
        .focus_visible(move |s| s.border_color(ring))
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .when(selected, |row| {
            row.text_color(accent).font_weight(FontWeight::BOLD)
        })
        .child(div().flex_1().min_w_0().child(label.into()))
        .children(detail.map(cosmic_gpui::caption))
        .child(div().w(px(16.0)).flex_none().when(selected, |mark| {
            mark.child(symbol("object-select-symbolic", "✓", accent))
        }))
}

/// A picture to choose, with its name under it.
pub fn tile(
    id: impl Into<ElementId>,
    picture: impl IntoElement,
    name: impl Into<SharedString>,
    selected: bool,
    cx: &App,
) -> Stateful<Div> {
    let theme = CosmicTheme::get(cx);
    let accent = rgba(theme.accent_color());
    let hover = rgba(theme.background(false).divider);
    let corner = radius(theme.radius_s());
    div()
        .id(id)
        .tab_index(0)
        .flex()
        .flex_col()
        .flex_none()
        .items_center()
        .gap(px(8.0))
        .cursor_pointer()
        .child(
            div()
                .p(px(2.0))
                .border_2()
                .border_color(if selected {
                    accent
                } else {
                    gpui::transparent_black().into()
                })
                .rounded(corner)
                .hover(move |s| s.bg(hover))
                .child(picture),
        )
        .child(name.into())
}

/// A search field over the list it narrows.
pub fn searched(input: Option<&Entity<TextInput>>, list: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .gap(px(16.0))
        .children(input.cloned())
        .child(list)
}

/// A dialog over the whole window.
pub fn dialog(
    title: impl Into<SharedString>,
    body: impl Into<SharedString>,
    control: Option<AnyElement>,
    actions: Vec<AnyElement>,
    cx: &App,
) -> AnyElement {
    let theme = CosmicTheme::get(cx);
    let layer = theme.primary(false);
    let panel = div()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .w(px(440.0))
        .max_w_full()
        .m(px(16.0))
        .p(px(24.0))
        .rounded(radius(theme.radius_m()))
        .border_1()
        .border_color(rgba(layer.divider))
        .bg(rgba(layer.base))
        .text_color(rgba(layer.on))
        .child(cosmic_gpui::title4(title))
        .child(body.into())
        .children(control)
        .child(div().flex().justify_end().gap(px(8.0)).children(actions));
    deferred(
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::black().opacity(0.5))
            // Keeps clicks away from the page behind.
            .occlude()
            .child(panel),
    )
    .into_any_element()
}
