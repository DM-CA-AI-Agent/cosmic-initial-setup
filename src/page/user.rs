// Copyright 2025 System76 <info@system76.com>
// SPDX-License-Identifier: GPL-3.0-only

use crate::{fl, rt, ui};
use cosmic_gpui::{CosmicTheme, TextInput, TextInputEvent, icon_button, lookup_icon, rgba};
use gpui::prelude::*;
use gpui::{
    Context, Div, Entity, IntoElement, ObjectFit, PathPromptOptions, SharedString, Subscription,
    Task, Window, div, img, px,
};
use pwhash::{bcrypt, md5_crypt, sha256_crypt, sha512_crypt};
use regex::Regex;
use std::collections::HashMap;
use std::fs::File;
use std::future::Future;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use zbus_polkit::policykit1::CheckAuthorizationFlags;

const DEFAULT_ICON_FILE: &str = "/usr/share/pixmaps/faces/pop-robot.png";
const USERS_ADMIN_POLKIT_POLICY_ID: &str = "com.system76.CosmicSettings.Users.Admin";

pub struct Page {
    profile_icon_path: PathBuf,
    full_name: Entity<TextInput>,
    username: Entity<TextInput>,
    password: Entity<TextInput>,
    password_confirm: Entity<TextInput>,
    /// The username as last accepted.
    accepted: String,
    complete: bool,
    _events: Vec<Subscription>,
}

impl Page {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let full_name = cx.new(|cx| TextInput::new("", cx));
        let username = cx.new(|cx| TextInput::new("", cx));
        let password = cx.new(|cx| TextInput::password("", cx));
        let password_confirm = cx.new(|cx| TextInput::password("", cx));
        let changed = |event: &TextInputEvent| *event == TextInputEvent::Changed;
        let events = vec![
            cx.subscribe(&full_name, move |page, full_name, event, cx| {
                if changed(event) {
                    // Generate username based on the full name.
                    let username: String = full_name
                        .read(cx)
                        .text()
                        .chars()
                        .filter(|char| char.is_ascii_alphabetic())
                        .map(|char| char.to_ascii_lowercase())
                        .take(31)
                        .collect();
                    page.username
                        .update(cx, |input, cx| input.set_text(&username, cx));
                    cx.notify();
                }
            }),
            cx.subscribe(&username, move |page, username, event, cx| {
                if changed(event) {
                    let value = username.read(cx).text().to_string();
                    if value.is_empty() || username_valid(&value) {
                        page.accepted = value;
                    } else if value != page.accepted {
                        // Take back what a username can't hold.
                        let accepted = page.accepted.clone();
                        username.update(cx, |input, cx| input.set_text(&accepted, cx));
                    }
                    page.check(cx);
                }
            }),
            cx.subscribe(&password, move |page, _, event, cx| {
                if changed(event) {
                    page.check(cx);
                }
            }),
            cx.subscribe(&password_confirm, move |page, _, event, cx| {
                if changed(event) {
                    page.check(cx);
                }
            }),
        ];
        Self {
            profile_icon_path: DEFAULT_ICON_FILE.into(),
            full_name,
            username,
            password,
            password_confirm,
            accepted: String::new(),
            complete: false,
            _events: events,
        }
    }

    fn check(&mut self, cx: &mut Context<Self>) {
        self.complete = password_valid(
            self.password.read(cx).text(),
            self.password_confirm.read(cx).text(),
        ) && username_valid(self.username.read(cx).text());
        cx.notify();
    }

    fn choose_icon(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(fl!("create-account-page", "dialog-add").into()),
        });
        cx.spawn_in(window, async move |page, cx| {
            let path = match chosen.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                Ok(Ok(None)) | Err(_) => None,
                Ok(Err(why)) => {
                    tracing::error!(?why, "failed to get image file");
                    None
                }
            };
            if let Some(path) = path {
                let _ = page.update(cx, |page, cx| {
                    page.profile_icon_path = path;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// A text field under its name.
    fn field(label: String, input: &Entity<TextInput>) -> Div {
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(4.0))
            .child(label)
            .child(input.clone())
    }

    /// A password field, with a button to show what was typed.
    fn secret(
        &self,
        id: &'static str,
        label: String,
        input: &Entity<TextInput>,
        cx: &mut Context<Self>,
    ) -> Div {
        let revealed = input.read(cx).is_revealed();
        let target = input.clone();
        let button = icon_button(id, "image-red-eye-symbolic", "👁", cx).on_click(cx.listener(
            move |_, _, _, cx| {
                target.update(cx, |input, cx| input.set_revealed(!revealed, cx));
                cx.notify();
            },
        ));
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(4.0))
            .child(SharedString::from(label))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(div().flex_1().min_w_0().child(input.clone()))
                    .child(button),
            )
    }
}

impl super::Page for Page {
    fn title(&self) -> String {
        fl!("create-account-page")
    }

    fn completed(&self) -> bool {
        // Kept up to date as the fields change.
        self.complete
    }

    fn apply(&mut self, cx: &mut Context<Self>) -> Option<Task<Result<(), String>>> {
        let username = self.username.read(cx).text().to_string();
        let full_name = self.full_name.read(cx).text().to_string();
        let password = self.password.read(cx).text().to_string();
        let icon_file = self
            .profile_icon_path
            .to_str()
            .unwrap_or(DEFAULT_ICON_FILE)
            .to_owned();
        let created = rt::spawn(create_user(username, full_name, password, icon_file));
        Some(cx.background_spawn(async move {
            created
                .await
                .map_err(|why| why.to_string())
                .and_then(|result| result)
        }))
    }
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = CosmicTheme::get(cx);
        let on = rgba(theme.background(false).on);
        let picture = if self.profile_icon_path.exists() {
            Some(
                img(self.profile_icon_path.clone())
                    .size(px(96.0))
                    .rounded_full()
                    .object_fit(ObjectFit::Cover)
                    .into_any_element(),
            )
        } else {
            lookup_icon("system-users-symbolic").map(|path| cosmic_gpui::icon(path, px(96.0), on))
        };
        let avatar = div()
            .id("avatar")
            .tab_index(0)
            .flex()
            .flex_none()
            .justify_center()
            .items_center()
            .size(px(104.0))
            .mx_auto()
            .rounded_full()
            .border_2()
            .border_color(rgba(theme.background(false).divider))
            .cursor_pointer()
            .children(picture)
            .on_click(cx.listener(|page, _, window, cx| page.choose_icon(window, cx)));
        ui::scrolling("account")
            .child(avatar)
            .child(Self::field(
                fl!("create-account-page", "full-name"),
                &self.full_name,
            ))
            .child(
                Self::field(fl!("create-account-page", "user-name"), &self.username).child(
                    cosmic_gpui::caption(fl!("create-account-page", "user-name-note")),
                ),
            )
            .child(self.secret("show-password", fl!("password"), &self.password, cx))
            .child(self.secret(
                "show-confirmation",
                fl!("password-confirm"),
                &self.password_confirm,
                cx,
            ))
    }
}

/// Makes the account of the person setting the computer up.
async fn create_user(
    username: String,
    full_name: String,
    password: String,
    icon_file: String,
) -> Result<(), String> {
    let failed = |what: &str, why: &dyn std::fmt::Display| {
        tracing::error!(%why, "{what}");
        format!("{what}: {why}")
    };
    let is_admin = true;
    let conn = rt::system_bus()
        .await
        .map_err(|why| failed("failed to create user account", &why))?;
    let accounts = accounts_zbus::AccountsProxy::new(&conn)
        .await
        .map_err(|why| failed("failed to create user account", &why))?;

    let user_object_path = request_permission_on_denial(&conn, || {
        accounts.create_user(&username, &full_name, if is_admin { 1 } else { 0 })
    })
    .await
    .map_err(|why| failed("failed to create user account", &why))?;

    let password_hashed = hash_password(&password);
    let user = accounts_zbus::UserProxy::new(&conn, user_object_path)
        .await
        .map_err(|why| failed("failed to get user by object path", &why))?;
    user.set_password(&password_hashed, "")
        .await
        .map_err(|why| failed("failed to set the password", &why))?;
    _ = user.set_icon_file(&icon_file).await;
    _ = user.set_account_type(1).await;

    // Ask the greeter to move account files to the new user's home directory.
    if let Ok(mut client) = crate::greeter::GreeterProxy::new(&conn).await {
        _ = client.initial_setup_end(username).await;
    }
    Ok(())
}

async fn check_authorization(conn: &zbus::Connection) -> eyre::Result<()> {
    let proxy = zbus_polkit::policykit1::AuthorityProxy::new(conn).await?;
    let subject = zbus_polkit::policykit1::Subject::new_for_pid(std::process::id(), None, None)?;
    proxy
        .check_authorization(
            &subject,
            USERS_ADMIN_POLKIT_POLICY_ID,
            &HashMap::new(),
            CheckAuthorizationFlags::ALLOW_USER_INTERACTION,
            "",
        )
        .await?;
    Ok(())
}

async fn request_permission_on_denial<T, Fun, Fut>(
    conn: &zbus::Connection,
    action: Fun,
) -> zbus::Result<T>
where
    Fun: Fn() -> Fut,
    Fut: Future<Output = zbus::Result<T>>,
{
    match action().await {
        Ok(value) => Ok(value),
        Err(why) => {
            if permission_was_denied(&why) {
                _ = check_authorization(conn).await;
                action().await
            } else {
                Err(why)
            }
        }
    }
}

fn permission_was_denied(result: &zbus::Error) -> bool {
    matches!(result, zbus::Error::MethodError(name, _, _) if name.as_str() == "org.freedesktop.Accounts.Error.PermissionDenied")
}

// TODO: Should we allow deprecated methods?
fn hash_password(password_plain: &str) -> String {
    match get_encrypt_method().as_str() {
        "SHA512" => sha512_crypt::hash(password_plain).unwrap(),
        #[allow(deprecated)]
        "SHA256" => sha256_crypt::hash(password_plain).unwrap(),
        #[allow(deprecated)]
        "MD5" => md5_crypt::hash(password_plain).unwrap(),
        _ => bcrypt::hash(password_plain).unwrap(),
    }
}

// TODO: In the future loading in the whole login.defs file into an object might be handy?
// For now, just grabbing what we need
fn get_encrypt_method() -> String {
    let mut value = String::new();
    let login_defs = if let Ok(file) = File::open("/etc/login.defs") {
        file
    } else {
        return value;
    };
    let reader = BufReader::new(login_defs);

    for line in reader.lines() {
        if let Ok(line) = line
            && !line.trim().is_empty()
            && let Some(index) = line.find(|c: char| c.is_whitespace())
        {
            let key = line[0..index].trim();
            if key == "ENCRYPT_METHOD" {
                value = line[(index + 1)..].trim().to_string();
            }
        }
    }
    value
}

fn username_valid(username: &str) -> bool {
    Regex::new("^[a-z][a-z0-9-]{0,30}$")
        .unwrap()
        .is_match(username)
}

fn password_valid(password: &str, password_confirm: &str) -> bool {
    password == password_confirm && !password.is_empty() && !password_confirm.is_empty()
}
