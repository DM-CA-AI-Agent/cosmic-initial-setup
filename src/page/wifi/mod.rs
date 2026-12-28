// Copyright 2025 System76 <info@system76.com>
// SPDX-License-Identifier: GPL-3.0-only

// TODO: Logic taken from cosmic-settings should be shared.

// Shared with COSMIC Settings, which uses more of it than this page does.
#[allow(dead_code, clippy::result_large_err)]
mod network_manager;
// Shared with COSMIC Settings, which uses more of it than this page does.
#[allow(dead_code)]
mod nm_secret_agent;

use crate::{fl, rt, ui};
use cosmic_gpui::{Button, ButtonKind, TextInput, TextInputEvent, switch, symbol};
use eyre::Context as _;
use futures::StreamExt;
use gpui::prelude::*;
use gpui::{
    AnyElement, Context, Entity, Focusable as _, IntoElement, Subscription, Window, div, px,
};
use network_manager::NetworkManagerState;
use network_manager::available_wifi::{AccessPoint, NetworkType};
use network_manager::current_networks::ActiveConnectionInfo;
use nm_secret_agent::SecretSender;
use secure_string::SecureString;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::process::Stdio;
use std::sync::Arc;
use tokio::sync::Mutex;

/// Check if any device in /sys/class/net has a DEVTYPE=wlan uevent defined.
pub fn device_exists() -> bool {
    let mut buffer = String::new();
    for device in std::fs::read_dir("/sys/class/net")
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
    {
        let device_path = device.path();
        let uevent_path = device_path.join("uevent");
        if !uevent_path.exists() {
            continue;
        }

        let Ok(mut uevent) = std::fs::File::open(&uevent_path) else {
            continue;
        };

        buffer.clear();
        if uevent.read_to_string(&mut buffer).is_err() {
            continue;
        }

        if buffer
            .lines()
            .any(|line| line.strip_prefix("DEVTYPE=") == Some("wlan"))
        {
            return true;
        }
    }

    false
}

pub struct Page {
    nm_state: Option<NmState>,
    watching: Option<tokio::task::JoinHandle<()>>,
    secret_tx: Option<tokio::sync::mpsc::Sender<nm_secret_agent::Request>>,
    dialog: Option<WiFiDialog>,
    /// The known network whose other actions are shown.
    more: Option<network_manager::Ssid>,
    connecting: BTreeSet<network_manager::Ssid>,
    ssid_to_uuid: BTreeMap<Box<str>, Box<str>>,
    password: Entity<TextInput>,
    identity: Entity<TextInput>,
    _input_events: Vec<Subscription>,
}

enum WiFiDialog {
    Forget(network_manager::Ssid),
    Password {
        ssid: network_manager::Ssid,
        /// Whether a user name is asked for as well.
        enterprise: bool,
        network_type: NetworkType,
        /// Where the secret agent waits for the password.
        tx: SecretSender,
    },
}

struct NmState {
    conn: nmrs::NetworkManager,
    sender: futures::channel::mpsc::UnboundedSender<network_manager::Request>,
    state: network_manager::NetworkManagerState,
}

/// Runs `future` on tokio and hands what it returns to the page.
fn then<T: Send + 'static>(
    cx: &mut Context<Page>,
    future: impl Future<Output = T> + Send + 'static,
    apply: impl FnOnce(&mut Page, T, &mut Context<Page>) + 'static,
) {
    let task = rt::spawn(future);
    cx.spawn(async move |page, cx| match task.await {
        Ok(value) => {
            let _ = page.update(cx, |page, cx| {
                apply(page, value, cx);
                cx.notify();
            });
        }
        Err(why) => tracing::error!(%why, "a Wi-Fi task failed"),
    })
    .detach();
}

impl Page {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let password = cx.new(|cx| TextInput::password(fl!("password"), cx));
        let identity = cx.new(|cx| TextInput::new(fl!("identity"), cx));
        let input_events = vec![
            cx.subscribe(&password, |page, _, event, cx| {
                if *event == TextInputEvent::Submitted {
                    page.connect_with_password(cx);
                }
            }),
            cx.subscribe(&identity, |_, _, _: &TextInputEvent, cx| cx.notify()),
        ];

        let (tx, rx) = tokio::sync::mpsc::channel(4);
        let (events_tx, mut events) = futures::channel::mpsc::channel(4);
        rt::spawn(nm_secret_agent::run(
            "com.system76.CosmicSettings.WiFi.NetworkManager.SecretAgent",
            rx,
            events_tx,
        ));
        cx.spawn(async move |page, cx| {
            while let Some(event) = events.next().await {
                let done = page.update(cx, |page, cx| {
                    page.secret_event(event, cx);
                    cx.notify();
                });
                if done.is_err() {
                    break;
                }
            }
        })
        .detach();

        then(
            cx,
            async {
                nmrs::NetworkManager::new()
                    .await
                    .context("failed to connect to NetworkManager")
            },
            |page, conn, cx| match conn {
                Ok(conn) => {
                    page.watch(conn.clone(), cx);
                    page.read_connection_settings(conn, cx);
                }
                Err(why) => tracing::error!("{why:?}"),
            },
        );

        Self {
            nm_state: None,
            watching: None,
            secret_tx: Some(tx),
            dialog: None,
            more: None,
            connecting: BTreeSet::new(),
            ssid_to_uuid: BTreeMap::new(),
            password,
            identity,
            _input_events: input_events,
        }
    }

    /// Follows NetworkManager for as long as the page lives.
    fn watch(&mut self, conn: nmrs::NetworkManager, cx: &mut Context<Self>) {
        if self.watching.is_some() {
            return;
        }
        let (tx, mut rx) = futures::channel::mpsc::channel(1);
        self.watching = Some(rt::spawn(network_manager::watch(conn, tx)));
        cx.spawn(async move |page, cx| {
            while let Some(event) = rx.next().await {
                let done = page.update(cx, |page, cx| {
                    page.network_event(event, cx);
                    cx.notify();
                });
                if done.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn read_connection_settings(&mut self, conn: nmrs::NetworkManager, cx: &mut Context<Self>) {
        then(
            cx,
            async move { network_manager::wifi_connection_settings(conn).await },
            |page, settings, _| match settings {
                Ok(settings) => page.ssid_to_uuid = settings,
                Err(why) => tracing::error!(%why, "failed to get connection settings"),
            },
        );
    }

    fn read_state(&mut self, cx: &mut Context<Self>) {
        let Some(conn) = self.nm_state.as_ref().map(|nm| nm.conn.clone()) else {
            return;
        };
        then(
            cx,
            async move { NetworkManagerState::new(&conn).await },
            |page, state, cx| match state {
                Ok(state) => {
                    page.update_state(state);
                    if let Some(conn) = page.nm_state.as_ref().map(|nm| nm.conn.clone()) {
                        page.read_connection_settings(conn, cx);
                    }
                }
                Err(why) => tracing::error!(%why, "failed to read the network state"),
            },
        );
    }

    fn update_state(&mut self, state: NetworkManagerState) {
        for active in &state.active_conns {
            if let ActiveConnectionInfo::WiFi { name, .. } = active {
                self.connecting.remove(name.as_str());
            }
        }
        if let Some(nm) = &mut self.nm_state {
            nm.state = state;
        }
    }

    fn ask_password(
        &mut self,
        ssid: network_manager::Ssid,
        network_type: NetworkType,
        tx: SecretSender,
        previous: &str,
        cx: &mut Context<Self>,
    ) {
        self.password.update(cx, |input, cx| {
            input.set_placeholder(fl!("password"), cx);
            input.set_revealed(false, cx);
            input.clear(cx);
            input.set_text(previous, cx);
        });
        self.identity
            .update(cx, |input, cx| input.set_placeholder(fl!("identity"), cx));
        self.dialog = Some(WiFiDialog::Password {
            ssid,
            enterprise: matches!(network_type, NetworkType::Eap),
            network_type,
            tx,
        });
        cx.notify();
    }

    fn network_event(&mut self, event: network_manager::Event, cx: &mut Context<Self>) {
        match event {
            network_manager::Event::RequestResponse {
                req,
                state,
                success,
            } => {
                if !success {
                    tracing::error!(request = ?req, "network-manager request failed");
                }

                match req {
                    network_manager::Request::Authenticate {
                        ssid, network_type, ..
                    } => {
                        self.connecting.remove(ssid.as_str());
                        if !success {
                            // Request to retry
                            let tx = Arc::new(Mutex::new(None));
                            self.ask_password(ssid.into(), network_type, tx, "", cx);
                        }
                    }

                    network_manager::Request::SelectAccessPoint(ssid, network_type, ..) => {
                        self.connecting.remove(ssid.as_ref());
                        if !(success || matches!(network_type, NetworkType::Open)) {
                            let tx = Arc::new(Mutex::new(None));
                            self.ask_password(ssid, network_type, tx, "", cx);
                        }
                    }

                    _ => (),
                }

                self.update_state(state);
            }
            network_manager::Event::ActiveConns
            | network_manager::Event::Devices
            | network_manager::Event::WiFiEnabled(_)
            | network_manager::Event::WirelessAccessPoints => self.read_state(cx),
            network_manager::Event::Init {
                conn,
                sender,
                state,
            } => {
                self.nm_state = Some(NmState {
                    conn,
                    sender,
                    state,
                });
            }
            network_manager::Event::WiFiCredentials { .. } => (),
        }
    }

    fn access_point(&self, ssid: &str) -> Option<&AccessPoint> {
        let state = &self.nm_state.as_ref()?.state;
        state
            .wireless_access_points
            .iter()
            .chain(state.known_access_points.iter())
            .find(|ap| ap.ssid.as_ref() == ssid)
    }

    fn secret_event(&mut self, event: nm_secret_agent::Event, cx: &mut Context<Self>) {
        match event {
            nm_secret_agent::Event::RequestSecret {
                uuid,
                name,
                description: _, // TODO do we want to display the description?
                previous,
                tx,
            } => {
                let ssid = self
                    .ssid_to_uuid
                    .iter()
                    .find_map(|(ssid, conn_uuid)| {
                        (conn_uuid.as_ref() == name.as_str())
                            .then(|| network_manager::Ssid::from(ssid.as_ref()))
                    })
                    .unwrap_or_default();
                let Some(network_type) = self.access_point(&ssid).map(|ap| ap.network_type) else {
                    tracing::error!(
                        %uuid,
                        %name,
                        "received secret request for unknown connection"
                    );
                    return;
                };
                self.ask_password(ssid, network_type, tx, previous.unsecure(), cx);
            }
            nm_secret_agent::Event::CancelGetSecrets { uuid: _, name: _ } => {
                if let Some(WiFiDialog::Password { ssid, .. }) = &self.dialog {
                    self.connecting.remove(ssid.as_ref());
                    self.close_dialog(cx);
                }
            }
            nm_secret_agent::Event::Failed(error) => {
                tracing::error!(%error, "secret agent failure");
                if let Some(WiFiDialog::Password { ssid, tx, .. }) = &mut self.dialog {
                    self.connecting.remove(ssid.as_ref());
                    *tx = Arc::new(Mutex::new(None));
                }
            }
        }
    }

    fn send(&self, request: network_manager::Request) {
        if let Some(nm) = &self.nm_state {
            _ = nm.sender.unbounded_send(request);
        }
    }

    fn connect(&mut self, ssid: network_manager::Ssid) {
        let Some(network_type) = self.access_point(&ssid).map(|ap| ap.network_type) else {
            return;
        };
        self.connecting.insert(ssid.clone());
        self.send(network_manager::Request::SelectAccessPoint(
            ssid,
            network_type,
            self.secret_tx.clone(),
            None,
        ));
    }

    fn close_dialog(&mut self, cx: &mut Context<Self>) {
        self.dialog = None;
        // Don't keep the password around.
        self.password.update(cx, |input, cx| input.clear(cx));
        self.identity.update(cx, |input, cx| input.clear(cx));
        cx.notify();
    }

    fn connect_with_password(&mut self, cx: &mut Context<Self>) {
        let password = SecureString::from(self.password.read(cx).text());
        let identity = self.identity.read(cx).text().to_string();
        let Some(WiFiDialog::Password {
            ssid,
            enterprise,
            network_type,
            tx,
        }) = self.dialog.take()
        else {
            return;
        };
        self.close_dialog(cx);
        self.connecting.insert(ssid.clone());
        let Some(sender) = self.nm_state.as_ref().map(|nm| nm.sender.clone()) else {
            return;
        };
        let secret_tx = self.secret_tx.clone();
        rt::spawn(async move {
            let mut guard = tx.lock().await;
            if let Some(tx) = guard.take() {
                _ = tx.send(password);
            } else {
                _ = sender.unbounded_send(network_manager::Request::Authenticate {
                    ssid: ssid.to_string(),
                    identity: enterprise.then_some(identity),
                    password,
                    network_type,
                    secret_tx,
                    interface: None,
                });
            }
        });
    }

    /// A network's line, with the buttons which act on it.
    fn network(
        &self,
        index: usize,
        network: &AccessPoint,
        is_connected: bool,
        is_known: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cosmic_gpui::CosmicTheme::get(cx);
        let on = cosmic_gpui::rgba(theme.background(false).component.on);
        let ssid = network.ssid.clone();
        // TODO: detect if access point is secured or not.
        let is_encrypted = true;

        let connect = if is_connected {
            fl!("wireless-page", "connected").into_any_element()
        } else if self.connecting.contains(&ssid) {
            fl!("wireless-page", "connecting").into_any_element()
        } else {
            let ssid = ssid.clone();
            Button::new(("connect", index), fl!("wireless-page", "connect"))
                .kind(ButtonKind::Text)
                .on_click(cx.listener(move |page, _, window, cx| {
                    if is_known || !is_encrypted {
                        page.connect(ssid.clone());
                    } else if let Some(kind) = page.access_point(&ssid).map(|ap| ap.network_type) {
                        let tx = Arc::new(Mutex::new(None));
                        page.ask_password(ssid.clone(), kind, tx, "", cx);
                        let input = if matches!(kind, NetworkType::Eap) {
                            &page.identity
                        } else {
                            &page.password
                        };
                        window.focus(&input.focus_handle(cx), cx);
                    }
                    cx.notify();
                }))
                .into_any_element()
        };

        let expanded = self.more.as_ref() == Some(&ssid);
        let more = is_known.then(|| {
            let ssid = ssid.clone();
            cosmic_gpui::icon_button(("more", index), "view-more-symbolic", "⋯", cx).on_click(
                cx.listener(move |page, _, _, cx| {
                    page.more = (!expanded).then(|| ssid.clone());
                    cx.notify();
                }),
            )
        });

        let actions = expanded.then(|| {
            let disconnect = is_connected.then(|| {
                let ssid = ssid.clone();
                Button::new("disconnect", fl!("wireless-page", "disconnect")).on_click(cx.listener(
                    move |page, _, _, cx| {
                        page.more = None;
                        page.connecting.remove(ssid.as_ref());
                        page.send(network_manager::Request::Disconnect(ssid.clone()));
                        cx.notify();
                    },
                ))
            });
            let settings = {
                let ssid = ssid.clone();
                Button::new("settings", fl!("settings")).on_click(cx.listener(
                    move |page, _, _, cx| {
                        page.more = None;
                        if let Some(uuid) = page.ssid_to_uuid.get(ssid.as_ref()).cloned() {
                            rt::spawn(async move { nm_edit_connection(uuid.as_ref()).await });
                        }
                        cx.notify();
                    },
                ))
            };
            let forget = {
                let ssid = ssid.clone();
                Button::new("forget", fl!("wireless-page", "forget")).on_click(cx.listener(
                    move |page, _, _, cx| {
                        page.more = None;
                        page.dialog = Some(WiFiDialog::Forget(ssid.clone()));
                        cx.notify();
                    },
                ))
            };
            div()
                .flex()
                .justify_end()
                .gap(px(8.0))
                .px(px(16.0))
                .pb(px(8.0))
                .children(disconnect)
                .child(settings)
                .child(forget)
        });

        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(16.0))
                    .py(px(8.0))
                    .child(symbol(wifi_icon(network.strength), "◦", on))
                    .children(is_encrypted.then(|| symbol("connection-secure-symbolic", "🔒", on)))
                    .child(div().flex_1().min_w_0().child(network.ssid.to_string()))
                    .child(connect)
                    .children(more),
            )
            .children(actions)
    }
}

impl super::Page for Page {
    fn title(&self) -> String {
        fl!("wireless-page")
    }

    fn optional(&self) -> bool {
        true
    }

    fn dialog(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let cancel = |cx: &mut Context<Self>| {
            Button::new("cancel", fl!("cancel"))
                .on_click(cx.listener(|page, _, _, cx| {
                    if let Some(WiFiDialog::Password { ssid, .. }) = &page.dialog {
                        page.connecting.remove(ssid.as_ref());
                    }
                    page.close_dialog(cx);
                }))
                .into_any_element()
        };
        match self.dialog.as_ref()? {
            WiFiDialog::Password { enterprise, .. } => {
                let inputs = div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .when(*enterprise, |inputs| inputs.child(self.identity.clone()))
                    .child(self.password.clone())
                    .into_any_element();
                let connect = Button::new("connect", fl!("wireless-page", "connect"))
                    .kind(ButtonKind::Suggested)
                    .on_click(cx.listener(|page, _, _, cx| page.connect_with_password(cx)))
                    .into_any_element();
                let actions = vec![cancel(cx), connect];
                Some(ui::dialog(
                    fl!("auth-dialog"),
                    fl!("auth-dialog", "wifi-description"),
                    Some(inputs),
                    actions,
                    cx,
                ))
            }
            WiFiDialog::Forget(ssid) => {
                let ssid = ssid.clone();
                let forget = Button::new("forget-network", fl!("wireless-page", "forget"))
                    .kind(ButtonKind::Destructive)
                    .on_click(cx.listener(move |page, _, _, cx| {
                        page.connecting.remove(ssid.as_ref());
                        page.send(network_manager::Request::Forget(ssid.clone()));
                        page.close_dialog(cx);
                    }))
                    .into_any_element();
                let actions = vec![cancel(cx), forget];
                Some(ui::dialog(
                    fl!("forget-dialog"),
                    fl!("forget-dialog", "description"),
                    None,
                    actions,
                    cx,
                ))
            }
        }
    }
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(NmState { state, .. }) = &self.nm_state else {
            return div().into_any_element();
        };
        let enabled = state.wifi_enabled;
        let airplane_mode = state.airplane_mode;

        // Separate the known networks from the others which are in range.
        let mut known = Vec::new();
        let mut visible = Vec::new();
        for network in state.wireless_access_points.iter() {
            let connected = is_connected(state, network);
            let is_known = state
                .known_access_points
                .iter()
                .map(|known| known.ssid.as_ref())
                .chain(state.active_conns.iter().filter_map(|active| {
                    if let ActiveConnectionInfo::WiFi { name, .. } = active {
                        Some(name.as_str())
                    } else {
                        None
                    }
                }))
                .any(|known| known == network.ssid.as_ref());
            let list = if is_known { &mut known } else { &mut visible };
            list.push((network.clone(), connected, is_known));
        }
        let none_found = !airplane_mode
            && state.known_access_points.is_empty()
            && state.wireless_access_points.is_empty();

        let toggle = switch("wifi", enabled, cx)
            .tab_index(0)
            .on_click(cx.listener(move |page, _, _, cx| {
                if enabled {
                    page.connecting.clear();
                }
                page.send(network_manager::Request::SetWiFi(!enabled));
                page.send(network_manager::Request::Reload);
                cx.notify();
            }));
        let mut view = ui::scrolling("wifi")
            .child(ui::description(fl!("wireless-page", "explain")))
            .child(ui::section(cx).child(ui::setting(fl!("wifi"), None, toggle)))
            .children(airplane_mode.then(|| ui::description(fl!("wireless-page", "airplane-mode"))))
            .children(none_found.then(|| ui::description(fl!("wireless-page", "no-networks"))));

        let mut index = 0;
        for (title, networks) in [
            (fl!("wireless-page", "known-networks"), known),
            (fl!("wireless-page", "visible-networks"), visible),
        ] {
            if networks.is_empty() {
                continue;
            }
            let mut section = ui::section(cx);
            for (network, connected, is_known) in &networks {
                section = section.child(self.network(index, network, *connected, *is_known, cx));
                index += 1;
            }
            view = view.child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .gap(px(8.0))
                    .child(cosmic_gpui::heading(title).px(px(16.0)))
                    .child(section),
            );
        }
        view.into_any_element()
    }
}

fn is_connected(state: &NetworkManagerState, network: &AccessPoint) -> bool {
    state.active_conns.iter().any(|active| {
        if let ActiveConnectionInfo::WiFi { name, .. } = active {
            *name == network.ssid.as_ref()
        } else {
            false
        }
    })
}

fn wifi_icon(strength: u8) -> &'static str {
    if strength < 25 {
        "network-wireless-signal-weak-symbolic"
    } else if strength < 50 {
        "network-wireless-signal-ok-symbolic"
    } else if strength < 75 {
        "network-wireless-signal-good-symbolic"
    } else {
        "network-wireless-signal-excellent-symbolic"
    }
}

async fn nm_edit_connection(uuid: &str) -> Result<(), String> {
    nm_connection_editor(&[&["--edit=", uuid].concat()]).await
}

async fn nm_connection_editor(args: &[&str]) -> Result<(), String> {
    tokio::process::Command::new("nm-connection-editor")
        .args(args)
        .stderr(Stdio::piped())
        .output()
        .await
        .map_err(|why| why.to_string())
        .and_then(|output| {
            if !output.status.success() {
                Err(String::from_utf8(output.stderr).unwrap_or_default())
            } else {
                Ok(())
            }
        })
}
