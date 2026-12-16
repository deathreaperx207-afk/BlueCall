//! KDE system tray integration through the StatusNotifierItem protocol.
//!
//! The tray is the only visible part of BlueCall while it idles. A left
//! click opens or hides the dialer; the menu shows the connection state and
//! offers settings, autostart and quit.

use ksni::menu::{CheckmarkItem, Disposition, StandardItem};
use ksni::{
    Category, Icon as SniIcon, MenuItem, OfflineReason, Status, ToolTip, Tray, TrayMethods,
};
use std::time::Duration;

use tokio::sync::mpsc;
use tracing::{debug, warn};

use crate::bus::{emit, EventSender};
use crate::core::backoff::Backoff;
use crate::core::event::{DialerTab, Event};
use crate::ui::icons::{Icon, Rgba};

/// What the tray shows; rebuilt from the application state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TraySnapshot {
    pub status: String,
    pub phone: Option<String>,
    pub hfp: String,
    pub pbap: String,
    /// A call is ringing: the tray asks for attention.
    pub attention: bool,
    pub autostart: bool,
}

impl Default for TraySnapshot {
    fn default() -> Self {
        Self {
            status: "Starting…".to_string(),
            phone: None,
            hfp: "Unknown".to_string(),
            pbap: "Unknown".to_string(),
            attention: false,
            autostart: true,
        }
    }
}

/// Sends state updates to the tray service.
#[derive(Clone)]
pub struct TrayHandle {
    tx: mpsc::UnboundedSender<TraySnapshot>,
}

impl TrayHandle {
    pub fn update(&self, snapshot: TraySnapshot) {
        let _ = self.tx.send(snapshot);
    }
}

struct BlueCallTray {
    events: EventSender,
    snapshot: TraySnapshot,
}

fn sni_icon(attention: bool) -> Vec<SniIcon> {
    let tile = if attention {
        Rgba::GREEN
    } else {
        Rgba(0.10, 0.10, 0.10, 1.0)
    };
    let (width, height, data) = Icon::Phone.to_argb(64, Rgba::WHITE, Some(tile));
    vec![SniIcon {
        width,
        height,
        data,
    }]
}

fn standard(
    label: &str,
    enabled: bool,
    events: &EventSender,
    event: impl Fn() -> Event + Send + 'static,
) -> MenuItem<BlueCallTray> {
    let events = events.clone();
    MenuItem::Standard(StandardItem {
        label: label.to_string(),
        enabled,
        visible: true,
        icon_name: String::new(),
        icon_data: Vec::new(),
        shortcut: Vec::new(),
        disposition: Disposition::Normal,
        activate: Box::new(move |_| emit(&events, event())),
    })
}

impl Tray for BlueCallTray {
    fn id(&self) -> String {
        "bluecall".to_string()
    }

    fn title(&self) -> String {
        "BlueCall".to_string()
    }

    fn category(&self) -> Category {
        Category::Communications
    }

    fn status(&self) -> Status {
        if self.snapshot.attention {
            Status::NeedsAttention
        } else {
            Status::Active
        }
    }

    fn icon_name(&self) -> String {
        "bluecall".to_string()
    }

    fn icon_pixmap(&self) -> Vec<SniIcon> {
        sni_icon(false)
    }

    fn attention_icon_name(&self) -> String {
        "bluecall-attention".to_string()
    }

    fn attention_icon_pixmap(&self) -> Vec<SniIcon> {
        sni_icon(true)
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            icon_name: "bluecall".to_string(),
            icon_pixmap: sni_icon(false),
            title: "BlueCall".to_string(),
            description: self.snapshot.status.clone(),
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        emit(&self.events, Event::DialerToggleRequested);
    }

    fn watcher_online(&self) {
        debug!("system tray is available");
    }

    fn watcher_offline(&self, reason: OfflineReason) -> bool {
        // Keep the service: the item re-registers when the tray returns.
        debug!(?reason, "system tray is not available");
        true
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let phone = self
            .snapshot
            .phone
            .clone()
            .unwrap_or_else(|| "None selected".to_string());
        vec![
            standard("Open BlueCall", true, &self.events, || Event::DialerShown {
                tab: Some(DialerTab::Keypad),
            }),
            MenuItem::Separator,
            standard(&format!("Phone: {phone}"), false, &self.events, || {
                Event::DialerShown { tab: None }
            }),
            standard(
                &format!("Bluetooth: {}", self.snapshot.status),
                false,
                &self.events,
                || Event::DialerShown { tab: None },
            ),
            standard(
                &format!("HFP: {}", self.snapshot.hfp),
                false,
                &self.events,
                || Event::DialerShown { tab: None },
            ),
            standard(
                &format!("PBAP: {}", self.snapshot.pbap),
                false,
                &self.events,
                || Event::DialerShown { tab: None },
            ),
            MenuItem::Separator,
            standard("Settings", true, &self.events, || Event::DialerShown {
                tab: Some(DialerTab::Settings),
            }),
            MenuItem::Checkmark(CheckmarkItem {
                label: "Start on login".to_string(),
                enabled: true,
                visible: true,
                checked: self.snapshot.autostart,
                icon_name: String::new(),
                icon_data: Vec::new(),
                shortcut: Vec::new(),
                disposition: Disposition::Normal,
                activate: Box::new({
                    let events = self.events.clone();
                    move |_| emit(&events, Event::AutostartToggled)
                }),
            }),
            MenuItem::Separator,
            standard("Quit", true, &self.events, || Event::QuitRequested),
        ]
    }
}

/// Starts the tray service.
///
/// BlueCall usually starts with the session, often before Plasma's system
/// tray exists. The item therefore registers as soon as a
/// StatusNotifierWatcher appears, and comes back by itself when the tray is
/// restarted. Only a missing session bus makes the start fail; that is
/// retried with a growing delay.
pub fn spawn(events: EventSender) -> TrayHandle {
    let (tx, mut rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        let mut snapshot = TraySnapshot::default();
        let mut backoff = Backoff::new(Duration::from_secs(2), Duration::from_secs(60));
        let handle = loop {
            let tray = BlueCallTray {
                events: events.clone(),
                snapshot: snapshot.clone(),
            };
            match tray.assume_sni_available(true).spawn().await {
                Ok(handle) => break handle,
                Err(err) => {
                    let delay = backoff.next_delay();
                    warn!(%err, retry_in = ?delay, "cannot start the system tray item");
                    let wait = tokio::time::sleep(delay);
                    tokio::pin!(wait);
                    loop {
                        tokio::select! {
                            _ = &mut wait => break,
                            // Keep the newest state for the next attempt.
                            update = rx.recv() => match update {
                                Some(update) => snapshot = update,
                                None => return,
                            },
                        }
                    }
                }
            }
        };
        while let Some(snapshot) = rx.recv().await {
            handle.update(|tray| tray.snapshot = snapshot).await;
        }
    });
    TrayHandle { tx }
}
