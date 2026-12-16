//! `com.canonical.dbusmenu` server backing the tray menu.
//!
//! Layout construction is pure and unit tested; the zbus interface is a thin
//! wrapper over it. Signatures follow the canonical DBusMenu spec exactly:
//! `GetLayout(iias) → (u(ia{sv}av))` — verified against KDE's libdbusmenuqt.

use crate::zvalue::owned_variant;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use zbus::interface;
use zbus::zvariant;
use zbus::zvariant::OwnedValue;
use zbus::{Connection, ObjectServer};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuEntry {
    Item {
        id: i32,
        label: String,
        enabled: bool,
        toggle: Option<bool>,
    },
    Separator {
        id: i32,
    },
}

#[derive(Debug, Clone, Default)]
pub struct MenuData {
    pub status_line: String,
    pub phone_line: String,
    pub autostart: bool,
    /// Bumped whenever the layout changes; reported by GetLayout/LayoutUpdated.
    pub revision: u32,
}

pub const ID_STATUS: i32 = 1;
pub const ID_PHONE: i32 = 2;
pub const ID_SEP1: i32 = 3;
pub const ID_SETTINGS: i32 = 4;
pub const ID_TEST: i32 = 5;
pub const ID_AUTOSTART: i32 = 6;
pub const ID_SEP2: i32 = 7;
pub const ID_QUIT: i32 = 8;

/// Pure: build the current menu entries from state.
pub fn build_menu(data: &MenuData) -> Vec<MenuEntry> {
    vec![
        MenuEntry::Item {
            id: ID_STATUS,
            label: data.status_line.clone(),
            enabled: false,
            toggle: None,
        },
        MenuEntry::Item {
            id: ID_PHONE,
            label: data.phone_line.clone(),
            enabled: false,
            toggle: None,
        },
        MenuEntry::Separator { id: ID_SEP1 },
        MenuEntry::Item {
            id: ID_SETTINGS,
            label: "Open BlueCall settings".into(),
            enabled: true,
            toggle: None,
        },
        MenuEntry::Item {
            id: ID_TEST,
            label: "Show test notification".into(),
            enabled: true,
            toggle: None,
        },
        MenuEntry::Item {
            id: ID_AUTOSTART,
            label: "Start automatically at login".into(),
            enabled: true,
            toggle: Some(data.autostart),
        },
        MenuEntry::Separator { id: ID_SEP2 },
        MenuEntry::Item {
            id: ID_QUIT,
            label: "Quit".into(),
            enabled: true,
            toggle: None,
        },
    ]
}

/// Serialize one entry into dbusmenu properties.
pub fn entry_props(entry: &MenuEntry) -> HashMap<String, OwnedValue> {
    let mut props: HashMap<String, OwnedValue> = HashMap::new();
    match entry {
        MenuEntry::Item {
            label,
            enabled,
            toggle,
            ..
        } => {
            props.insert("label".into(), owned(label.to_string()));
            props.insert("enabled".into(), owned(*enabled));
            props.insert("visible".into(), owned(true));
            if let Some(state) = toggle {
                props.insert("toggle-type".into(), owned("checkmark".to_string()));
                props.insert("toggle-state".into(), owned(if *state { 1 } else { 0 }));
            }
        }
        MenuEntry::Separator { .. } => {
            props.insert("type".into(), owned("separator".to_string()));
            props.insert("enabled".into(), owned(false));
            props.insert("visible".into(), owned(true));
        }
    }
    props
}

/// Pure: build the full layout tree `(ia{sv}av)` for the root (id 0).
pub fn build_layout(data: &MenuData) -> (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>) {
    let entries = build_menu(data);
    let children: Vec<OwnedValue> = entries
        .iter()
        .map(|e| node_variant(entry_id(e), e))
        .collect();
    let mut root_props = HashMap::new();
    root_props.insert("children-display".to_string(), owned("submenu".to_string()));
    (0, root_props, children)
}

/// Pure: id of a menu entry.
pub fn entry_id(entry: &MenuEntry) -> i32 {
    match entry {
        MenuEntry::Item { id, .. } => *id,
        MenuEntry::Separator { id } => *id,
    }
}

fn node_variant(id: i32, e: &MenuEntry) -> OwnedValue {
    let node = (id, entry_props(e), Vec::<OwnedValue>::new());
    owned_variant(&node)
}

fn owned(v: impl serde::ser::Serialize + zvariant::Type) -> OwnedValue {
    crate::zvalue::owned_variant(&v)
}

/// Events produced by menu interactions.
#[derive(Debug, Clone)]
pub enum MenuEvent {
    OpenSettings,
    TestNotification,
    ToggleAutostart(bool),
    Quit,
}

#[derive(Clone)]
pub struct MenuShared {
    pub data: Arc<Mutex<MenuData>>,
    pub tx: tokio::sync::mpsc::UnboundedSender<MenuEvent>,
}

impl MenuShared {
    pub fn new(tx: tokio::sync::mpsc::UnboundedSender<MenuEvent>) -> Self {
        Self {
            data: Arc::new(Mutex::new(MenuData::default())),
            tx,
        }
    }

    pub fn update<F: FnOnce(&mut MenuData)>(&self, f: F) -> bool {
        let mut guard = self.data.lock().expect("menu lock");
        guard.revision += 1;
        f(&mut guard);
        true
    }
}

/// The dbusmenu D-Bus interface.
pub struct DbusMenuIface {
    shared: MenuShared,
}

#[interface(name = "com.canonical.dbusmenu")]
impl DbusMenuIface {
    #[zbus(property)]
    async fn version(&self) -> u32 {
        3
    }

    #[zbus(property)]
    async fn status(&self) -> String {
        "normal".to_string()
    }

    #[zbus(property)]
    async fn text_direction(&self) -> String {
        "ltr".to_string()
    }

    #[zbus(property)]
    async fn icon_theme_path(&self) -> Vec<String> {
        Vec::new()
    }

    #[zbus(name = "GetLayout")]
    async fn get_layout(
        &self,
        _parent_id: i32,
        _recursion_depth: i32,
        _property_names: Vec<String>,
    ) -> (u32, (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>)) {
        let guard = self.shared.data.lock().expect("menu lock");
        (guard.revision, build_layout(&guard))
    }

    #[zbus(name = "GetGroupProperties")]
    async fn get_group_properties(
        &self,
        ids: Vec<i32>,
        _property_names: Vec<String>,
    ) -> Vec<(i32, HashMap<String, OwnedValue>)> {
        let guard = self.shared.data.lock().expect("menu lock");
        let entries = build_menu(&guard);
        let mut out = Vec::new();
        // Always include the root when requested.
        if ids.contains(&0) {
            let (id, props, _c) = build_layout(&guard);
            out.push((id, props));
        }
        for e in &entries {
            let id = match e {
                MenuEntry::Item { id, .. } => *id,
                MenuEntry::Separator { id } => *id,
            };
            if ids.contains(&id) {
                out.push((id, entry_props(e)));
            }
        }
        out
    }

    #[zbus(name = "GetProperty")]
    async fn get_property(&self, id: i32, name: String) -> OwnedValue {
        let guard = self.shared.data.lock().expect("menu lock");
        if id == 0 {
            if name == "children-display" {
                return owned("submenu".to_string());
            }
            return owned_variant(&false);
        }
        let entries = build_menu(&guard);
        for e in &entries {
            let eid = match e {
                MenuEntry::Item { id, .. } => *id,
                MenuEntry::Separator { id } => *id,
            };
            if eid == id {
                if let Some(v) = entry_props(e).get(&name) {
                    return owned_variant(v);
                }
            }
        }
        owned_variant(&false)
    }

    #[zbus(name = "Event")]
    async fn event(&self, id: i32, event_id: String, _data: OwnedValue, _timestamp: u32) {
        if event_id != "clicked" {
            return;
        }
        let autostart = {
            let guard = self.shared.data.lock().expect("menu lock");
            guard.autostart
        };
        let ev = match id {
            ID_SETTINGS => MenuEvent::OpenSettings,
            ID_TEST => MenuEvent::TestNotification,
            ID_AUTOSTART => MenuEvent::ToggleAutostart(!autostart),
            ID_QUIT => MenuEvent::Quit,
            _ => return,
        };
        let _ = self.shared.tx.send(ev);
    }

    #[zbus(name = "EventGroup")]
    async fn event_group(&self, events: Vec<(i32, String, OwnedValue, u32)>) -> Vec<i32> {
        let mut errors = Vec::new();
        for (id, event_id, data, ts) in events {
            if id == ID_SETTINGS || id == ID_TEST || id == ID_AUTOSTART || id == ID_QUIT {
                self.event(id, event_id, data, ts).await;
            } else {
                errors.push(id);
            }
        }
        errors
    }

    #[zbus(name = "AboutToShow")]
    async fn about_to_show(&self, _id: i32) -> bool {
        false
    }

    #[zbus(name = "AboutToShowGroup")]
    async fn about_to_show_group(&self, ids: Vec<i32>) -> (Vec<i32>, Vec<i32>) {
        // (updatesNeeded, idErrors)
        (Vec::new(), ids.into_iter().filter(|&i| i != 0).collect())
    }
}

/// Emit LayoutUpdated after a state change.
pub async fn emit_layout_updated(conn: &Connection, revision: u32) {
    let _ = conn
        .emit_signal(
            None::<&str>,
            crate::DBUSMENU_PATH,
            "com.canonical.dbusmenu",
            "LayoutUpdated",
            &(revision, 0i32),
        )
        .await;
}

/// Serve the menu on the connection's object server.
pub async fn serve(shared: &MenuShared, object_server: &ObjectServer) -> zbus::fdo::Result<()> {
    let iface = DbusMenuIface {
        shared: shared.clone(),
    };
    object_server
        .at(crate::DBUSMENU_PATH, iface)
        .await
        .map_err(|e| zbus::fdo::Error::Failed(format!("menu serve failed: {e}")))
        .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> MenuData {
        MenuData {
            status_line: "Ready to receive calls".into(),
            phone_line: "Phone: Pixel 7".into(),
            autostart: true,
            revision: 2,
        }
    }

    #[test]
    fn menu_structure_matches_spec() {
        let entries = build_menu(&sample());
        assert_eq!(entries.len(), 8);
        assert_eq!(
            entries[0],
            MenuEntry::Item {
                id: ID_STATUS,
                label: "Ready to receive calls".into(),
                enabled: false,
                toggle: None
            }
        );
        assert_eq!(entries[2], MenuEntry::Separator { id: ID_SEP1 });
        assert_eq!(
            entries[5],
            MenuEntry::Item {
                id: ID_AUTOSTART,
                label: "Start automatically at login".into(),
                enabled: true,
                toggle: Some(true)
            }
        );
    }

    #[test]
    fn layout_tree_shape() {
        let (_id, _props, children) = build_layout(&sample());
        assert_eq!(children.len(), 8);
    }

    #[test]
    fn entry_props_types() {
        let props = entry_props(&MenuEntry::Item {
            id: 9,
            label: "A_b".into(),
            enabled: true,
            toggle: Some(false),
        });
        // label/toggle-type/toggle-state/enabled/visible present
        assert!(props.contains_key("label"));
        assert!(props.contains_key("toggle-type"));
        assert!(props.contains_key("toggle-state"));
        assert!(props.contains_key("enabled"));
        assert!(props.contains_key("visible"));
        let sep = entry_props(&MenuEntry::Separator { id: 10 });
        let sep_type = sep.get("type").and_then(crate::zvalue::owned_as_string);
        assert_eq!(sep_type, Some("separator".to_string()));
    }
}
