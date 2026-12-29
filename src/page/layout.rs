use gpui::prelude::*;
use gpui::{Context, IntoElement, ObjectFit, Window, div, img, px};
use kdl::{KdlDocument, KdlValue};
use std::collections::{BTreeMap, VecDeque};
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::{fl, ui};

struct Layout {
    id: i32,
    names: BTreeMap<String, String>,
    path: PathBuf,
    icon_path: PathBuf,
}

pub struct Page {
    locale: String,
    layouts: Vec<Layout>,
    selected: Option<usize>,
}

impl Page {
    pub fn new() -> Self {
        Self {
            locale: String::new(),
            layouts: read_layouts(),
            selected: None,
        }
    }

    fn name<'a>(&self, layout: &'a Layout) -> &'a str {
        layout
            .names
            .get(&self.locale)
            .or_else(|| {
                self.locale
                    .split('_')
                    .next()
                    .and_then(|short| layout.names.get(short))
            })
            .or_else(|| layout.names.get("en"))
            .map_or("", String::as_str)
    }
}

impl super::Page for Page {
    fn title(&self) -> String {
        fl!("layout-page")
    }

    fn skippable(&self) -> bool {
        true
    }

    fn open(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if let Ok(lang) = std::env::var("LANG") {
            self.locale = lang.split('.').next().unwrap_or("en").to_owned();
        }
        cx.notify();
    }
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tiles: Vec<_> = self
            .layouts
            .iter()
            .enumerate()
            .map(|(index, layout)| {
                // A box of its own, so that a picture of another shape can't
                // spill over the name below it.
                let picture = div().w(px(144.0)).h(px(81.0)).overflow_hidden().child(
                    img(layout.icon_path.clone())
                        .size_full()
                        .object_fit(ObjectFit::Contain),
                );
                ui::tile(
                    ("layout", index),
                    picture,
                    self.name(layout).to_string(),
                    self.selected == Some(index),
                    cx,
                )
                .on_click(cx.listener(move |page, _, _, cx| {
                    if let Some(layout) = page.layouts.get(index) {
                        page.selected = Some(index);
                        let path = layout.path.clone();
                        crate::rt::spawn(async move { apply_layout(&path) });
                    }
                    cx.notify();
                }))
            })
            .collect();
        ui::scrolling("layouts")
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .gap(px(24.0))
                    .children(tiles),
            )
            .child(ui::description(fl!("layout-page", "description")))
    }
}

fn read_layouts() -> Vec<Layout> {
    #[cfg(feature = "nixos")]
    let layouts_dir_path = "/run/current-system/sw/share/cosmic-layouts/";
    #[cfg(not(feature = "nixos"))]
    let layouts_dir_path = "/usr/share/cosmic-layouts/";
    let Ok(layouts_dir) = std::fs::read_dir(layouts_dir_path) else {
        return Vec::new();
    };

    let mut layouts = Vec::new();
    let mut buffer = String::new();
    for entry in layouts_dir.filter_map(Result::ok) {
        let path = entry.path();

        let metadata_path = path.join("layout.kdl");
        let Ok(mut metadata) = std::fs::File::open(&metadata_path) else {
            tracing::error!(?metadata_path, "failed to open layout file");
            continue;
        };

        buffer.clear();
        if metadata.read_to_string(&mut buffer).is_err() {
            tracing::error!(?metadata_path, "failed to read layout file");
            continue;
        }

        let document = match buffer.parse::<KdlDocument>() {
            Ok(document) => document,
            Err(why) => {
                tracing::error!(?metadata_path, ?why, "failed to parse layout file");
                continue;
            }
        };

        let mut names = BTreeMap::new();
        let mut id = -1;

        for node in document.nodes() {
            match node.name().value() {
                "name" => {
                    for entry in node.entries() {
                        let locale = entry.name().map_or("en", |ident| ident.value());
                        if let KdlValue::String(name) = entry.value() {
                            names.insert(locale.to_owned(), name.to_owned());
                        }
                    }
                }

                "id" => {
                    if let Some(KdlValue::Integer(value)) = node.get(0) {
                        id = *value as i32;
                    }
                }

                _ => (),
            }
        }

        let icon_path = path.join("icon.png");
        if !icon_path.exists() {
            tracing::error!(?metadata_path, "missing icon.png in layout dir");
            continue;
        }

        layouts.push(Layout {
            id,
            names,
            path,
            icon_path,
        })
    }

    layouts.sort_by_key(|layout| layout.id);
    layouts
}

fn copy_dir(src: &Path, dst: &Path) {
    let mut dirs_to_copy = VecDeque::new();
    dirs_to_copy.push_back((src.to_path_buf(), dst.to_path_buf()));

    while let Some((src_dir, dst_dir)) = dirs_to_copy.pop_front() {
        if let Err(why) = std::fs::create_dir_all(&dst_dir) {
            tracing::error!(?dst_dir, ?why, "failed to create dir");
            continue;
        }

        let Ok(dir) = src_dir.read_dir() else {
            tracing::error!(?src_dir, "failed to read dir");
            continue;
        };

        for entry in dir.filter_map(Result::ok) {
            let src_path = entry.path();
            let dst_path = dst_dir.join(entry.file_name());

            if let Ok(meta) = entry.metadata() {
                if meta.is_dir() {
                    dirs_to_copy.push_back((src_path, dst_path));
                } else if meta.is_file() {
                    // We read and then write the contents to not preserve any metadata.
                    let copy_result =
                        std::fs::read(&src_path).and_then(|data| std::fs::write(&dst_path, &data));
                    if let Err(why) = copy_result {
                        tracing::error!(?src_path, ?dst_path, ?why, "failed to copy file");
                    }
                }
            }
        }
    }
}

fn apply_layout(path: &Path) {
    let Ok(layout_dir) = path.read_dir() else {
        tracing::error!(?path, "failed to read layout directory");
        return;
    };

    for entry in layout_dir.filter_map(Result::ok) {
        let Ok(meta) = entry.metadata() else {
            continue;
        };

        if meta.is_dir() {
            let path = entry.path();
            let Some(config_name) = path.file_name() else {
                continue;
            };

            #[allow(deprecated)]
            let Some(home) = std::env::home_dir() else {
                continue;
            };
            let config_dest_path = home.join(".config/cosmic").join(config_name);

            // Delete any existing config
            _ = std::fs::remove_dir_all(&config_dest_path);

            // Copy layout to local config
            copy_dir(&path, &config_dest_path);
        }
    }

    #[cfg(not(feature = "nixos"))]
    let panel_process = "cosmic-panel";
    #[cfg(feature = "nixos")]
    let panel_process = ".cosmic-panel-wrapped";
    _ = std::process::Command::new("killall")
        .arg(panel_process)
        .status();
}
