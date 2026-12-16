//! StatusNotifierItem (org.kde.StatusNotifierItem) tray icon + registration
//! with org.kde.StatusNotifierWatcher. Pure zbus — no libappindicator.

pub mod dbusmenu;

use dbusmenu::{MenuEvent, MenuShared};
use futures_lite::StreamExt;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use zbus::zvariant::Value;
use zbus::{Connection, Message, MessageStream};

pub const WATCHER: &str = "org.kde.StatusNotifierWatcher";
pub const WATCHER_PATH: &str = "/StatusNotifierWatcher";

#[derive(Debug, Clone, Default)]
pub struct TrayView {
    pub status_line: String,
    pub phone_line: String,
    pub tooltip_title: String,
    pub tooltip_body: String,
    pub attention: bool,
    pub autostart: bool,
}

#[derive(Default)]
struct TrayData {
    view: TrayView,
    registered: bool,
}

pub struct TrayShared {
    conn: Connection,
    data: Mutex<TrayData>,
    menu: MenuShared,
}

impl TrayShared {
    fn icon_name(view: &TrayView) -> &'static str {
        if view.attention {
            "bluecall-tray-active"
        } else {
            "bluecall-tray"
        }
    }

    /// Push a new view: updates menu + properties and emits the right signals.
    pub async fn update(&self, new_view: TrayView) {
        let (view, revision, attention_changed, icon_changed) = {
            let mut guard = self.data.lock().expect("tray lock");
            let attention_changed = guard.view.attention != new_view.attention;
            let icon_changed = Self::icon_name(&guard.view) != Self::icon_name(&new_view)
                || guard.view.tooltip_title != new_view.tooltip_title
                || guard.view.tooltip_body != new_view.tooltip_body;
            guard.view = new_view;
            let revision = guard.view_revision();
            (guard.view.clone(), revision, attention_changed, icon_changed)
        };

        // Keep the menu in sync.
        if self.menu.update(|m| {
            m.status_line = view.status_line.clone();
            m.phone_line = view.phone_line.clone();
            m.autostart = view.autostart;
        }) {
            dbusmenu::emit_layout_updated(&self.conn, revision).await;
        }

        // Property change signals (Plasma reads both).
        let icon = Self::icon_name(&view);
        let mut changed: HashMap<String, Value> = HashMap::new();
        changed.insert("IconName".to_string(), Value::new(icon));
        changed.insert(
            "ToolTip".to_string(),
            Value::new((
                icon,
                (0i32, 0i32, Vec::<u8>::new()),
                view.tooltip_title.clone(),
                view.tooltip_body.clone(),
            )),
        );
        changed.insert(
            "Status".to_string(),
            Value::new(if view.attention { "NeedsAttention" } else { "Active" }),
        );
        let _ = self
            .conn
            .emit_signal(
                None::<&str>,
                crate::SNI_ITEM_PATH,
                "org.freedesktop.DBus.Properties",
                "PropertiesChanged",
                &("org.kde.StatusNotifierItem", changed, Vec::<String>::new()),
            )
            .await;
        if icon_changed {
            let _ = self
                .conn
                .emit_signal(
                    None::<&str>,
                    crate::SNI_ITEM_PATH,
                    "org.kde.StatusNotifierItem",
                    "NewIcon",
                    &(),
                )
                .await;
            let _ = self
                .conn
                .emit_signal(
                    None::<&str>,
                    crate::SNI_ITEM_PATH,
                    "org.kde.StatusNotifierItem",
                    "NewToolTip",
                    &(),
                )
                .await;
        }
        if attention_changed {
            let _ = self
                .conn
                .emit_signal(
                    None::<&str>,
                    crate::SNI_ITEM_PATH,
                    "org.kde.StatusNotifierItem",
                    "NewStatus",
                    &(if view.attention { "NeedsAttention" } else { "Active" },),
                )
                .await;
        }
    }
}

impl TrayData {
    fn view_revision(&self) -> u32 {
        // revision just needs to increase; use a cheap counter from data pointer
        use std::sync::atomic::{AtomicU32, Ordering};
        static REV: AtomicU32 = AtomicU32::new(1);
        REV.fetch_add(1, Ordering::Relaxed)
    }
}

/// Interface served at /StatusNotifierItem.
struct SniIface {
    shared: Arc<TrayShared>,
}

#[dbus_interface(name = "org.kde.StatusNotifierItem")]
impl SniIface {
    #[dbus_property(name = "Category")]
    async fn category(&self) -> String {
        "ApplicationStatus".into()
    }

    #[dbus_property(name = "Id")]
    async fn id(&self) -> String {
        "bluecall".into()
    }

    #[dbus_property(name = "Title")]
    async fn title(&self) -> String {
        "BlueCall".into()
    }

    #[dbus_property(name = "Status")]
    async fn status(&self) -> String {
        if self.shared.data.lock().expect("tray lock").view.attention {
            "NeedsAttention".into()
        } else {
            "Active".into()
        }
    }

    #[dbus_property(name = "WindowId")]
    async fn window_id(&self) -> i32 {
        0
    }

    #[dbus_property(name = "IconThemePath")]
    async fn icon_theme_path(&self) -> String {
        String::new()
    }

    #[dbus_property(name = "Menu")]
    async fn menu(&self) -> zbus::zvariant::ObjectPath<'static> {
        zbus::zvariant::ObjectPath::try_from(crate::DBUSMENU_PATH)
            .expect("static path is valid")
    }

    #[dbus_property(name = "ItemIsMenu")]
    async fn item_is_menu(&self) -> bool {
        true
    }

    #[dbus_property(name = "IconName")]
    async fn icon_name(&self) -> String {
        TrayShared::icon_name(&self.shared.data.lock().expect("tray lock").view).to_string()
    }

    #[dbus_property(name = "IconPixmap")]
    async fn icon_pixmap(&self) -> Vec<(i32, i32, Vec<u8>)> {
        vec![crate::tray::icons::tray_argb32()]
    }

    #[dbus_property(name = "AttentionIconName")]
    async fn attention_icon_name(&self) -> String {
        String::new()
    }

    #[dbus_property(name = "AttentionIconPixmap")]
    async fn attention_icon_pixmap(&self) -> Vec<(i32, i32, Vec<u8>)> {
        Vec::new()
    }

    #[dbus_property(name = "AttentionMovieName")]
    async fn attention_movie_name(&self) -> String {
        String::new()
    }

    #[dbus_property(name = "OverlayIconName")]
    async fn overlay_icon_name(&self) -> String {
        String::new()
    }

    #[dbus_property(name = "OverlayIconPixmap")]
    async fn overlay_icon_pixmap(&self) -> Vec<(i32, i32, Vec<u8>)> {
        Vec::new()
    }

    #[dbus_property(name = "ToolTip")]
    async fn tooltip(
        &self,
    ) -> (
        String,
        (i32, i32, Vec<u8>),
        String,
        String,
    ) {
        let view = &self.shared.data.lock().expect("tray lock").view;
        (
            TrayShared::icon_name(view).to_string(),
            (0, 0, Vec::new()),
            view.tooltip_title.clone(),
            view.tooltip_body.clone(),
        )
    }

    #[dbus_interface(name = "ContextMenu")]
    async fn context_menu(&self, _x: i32, _y: i32) {
        // Plasma shows the Menu itself for ItemIsMenu items; nothing to do.
    }

    #[dbus_interface(name = "Activate")]
    async fn activate(&self, _x: i32, _y: i32) {
        let _ = self.shared.menu.tx.send(MenuEvent::OpenSettings);
    }

    #[dbus_interface(name = "SecondaryActivate")]
    async fn secondary_activate(&self, _x: i32, _y: i32) {
        let _ = self.shared.menu.tx.send(MenuEvent::TestNotification);
    }

    #[dbus_interface(name = "Scroll")]
    async fn scroll(&self, _delta: i32, _orientation: String) {}
}

/// Embedded icon assets (pixmap fallback if the theme icon is not installed).
pub mod icons {
    /// 64×64 ARGB32 tray icon, generated at build time from assets.
    pub fn tray_argb32() -> (i32, i32, Vec<u8>) {
        let (w, h, rgba) = crate::assets::tray_rgba();
        let mut argb = Vec::with_capacity((w * h * 4) as usize);
        for px in rgba.chunks_exact(4) {
            let (r, g, b, a) = (px[0], px[1], px[2], px[3]);
            // ARGB32 little-endian byte order: B, G, R, A (premultiplied).
            let (r, g, b, a) = (
                (r as u32 * a as u32 / 255) as u8,
                (g as u32 * a as u32 / 255) as u8,
                (b as u32 * a as u32 / 255) as u8,
                a,
            );
            argb.extend_from_slice(&[b, g, r, a]);
        }
        (w as i32, h as i32, argb)
    }
}

/// Menu events forwarded to the orchestrator as `Command`s.
pub type MenuTx = tokio::sync::mpsc::UnboundedSender<MenuEvent>;

/// Start the tray: serve interfaces, then register with the watcher (retrying
/// until a host appears, and re-registering when Plasma restarts).
pub async fn run(conn: Connection, app_tx: tokio::sync::mpsc::UnboundedSender<MenuEvent>) -> Arc<TrayShared> {
    let menu_shared = MenuShared::new(app_tx);
    let shared = Arc::new(TrayShared {
        conn: conn.clone(),
        data: Mutex::new(TrayData::default()),
        menu: menu_shared,
    });

    // Serve SNI + dbusmenu.
    {
        let os = conn.object_server();
        let iface = SniIface { shared: shared.clone() };
        if let Err(e) = os.at(crate::SNI_ITEM_PATH, iface).await {
            log_error!("tray: failed to serve SNI: {e}");
        }
        if let Err(e) = dbusmenu::serve(&shared.menu, &os).await {
            log_error!("tray: failed to serve dbusmenu: {e}");
        }
    }

    // Claim a unique-ish bus name.
    let bus_name = format!("org.kde.StatusNotifierItem-{}-1", std::process::id());
    if let Err(e) = conn.request_name(bus_name.as_str()).await {
        log_warn!("tray: could not claim {bus_name}: {e}");
    }

    // The registration loop blocks; run it as a task so callers get the handle.
    tokio::spawn(registration_loop(conn, shared.clone()));
    shared
}

async fn registration_loop(conn: Connection, shared: Arc<TrayShared>) {
    let mut stream = MessageStream::from(conn.clone());
    let mut watcher_owner = crate::telephony::get_name_owner(&conn, WATCHER).await;
    if watcher_owner.is_some() {
        register(&conn, &shared).await;
    }

    loop {
        if !shared.data.lock().expect("tray lock").registered {
            // No host yet (or it just restarted). Retry on a slow cadence —
            // this is the only timer in the app and stops once registered.
            if watcher_owner.is_none() {
                watcher_owner = crate::telephony::get_name_owner(&conn, WATCHER).await;
            }
            if watcher_owner.is_some() {
                register(&conn, &shared).await;
            }
            if !shared.data.lock().expect("tray lock").registered {
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                continue;
            }
        }

        let item = match stream.next().await {
            Some(i) => i,
            None => return,
        };
        let msg: Message = match item {
            Ok(m) => m,
            Err(_) => return,
        };
        let iface = msg.interface().map(|i| i.as_str().to_string());
        let member = msg.member().map(|m| m.as_str().to_string());

        if iface.as_deref() == Some("org.freedesktop.DBus") && member.as_deref() == Some("NameOwnerChanged") {
            if let Ok((name, _old, new)) = msg.body().deserialize::<(String, String, String)>().await {
                if name == WATCHER {
                    let had = watcher_owner.is_some();
                    watcher_owner = if new.is_empty() { None } else { Some(new) };
                    if watcher_owner.is_some() {
                        // Watcher (re)appeared: re-register.
                        register(&conn, &shared).await;
                    } else if had {
                        log_debug!("tray: StatusNotifierWatcher went away");
                        shared.data.lock().expect("tray lock").registered = false;
                    }
                }
            }
        }
    }
}

async fn register(conn: &Connection, shared: &Arc<TrayShared>) {
    match conn
        .call_method(
            Some(WATCHER),
            WATCHER_PATH,
            Some("org.kde.StatusNotifierWatcher"),
            "RegisterStatusNotifierItem",
            &(crate::SNI_ITEM_PATH,),
        )
        .await
    {
        Ok(_) => {
            log_debug!("tray: registered with StatusNotifierWatcher");
            shared.data.lock().expect("tray lock").registered = true;
        }
        Err(e) => log_warn!("tray: registration failed: {e}"),
    }
}
