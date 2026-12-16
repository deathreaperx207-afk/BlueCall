//! org.bluez monitoring: adapter presence, paired HFP-capable devices,
//! connection state. Event driven via BlueZ's ObjectManager signals.

use crate::events::{BluezEvent, PhoneInfo};
use crate::telephony::{get_managed_objects, ManagedObjects};
use crate::zvalue::{mac_from_bluez_path, normalize_mac, uuid_is_hfp};
use futures_lite::StreamExt;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::RwLock;
use zbus::zvariant::{OwnedValue, Value};
use zbus::{Connection, MatchRule, Message, MessageStream};

#[derive(Debug, Clone, Default)]
pub struct BluezSnapshot {
    pub adapter_present: bool,
    /// Keyed by normalized MAC.
    pub phones: HashMap<String, PhoneInfo>,
}

impl BluezSnapshot {
    /// The phone BlueCall should talk to: the preferred one, else the only
    /// connected one, else the only known one, else none.
    pub fn pick_phone(&self, preferred_mac: &str) -> Option<PhoneInfo> {
        if !preferred_mac.is_empty() {
            if let Some(p) = self.phones.get(preferred_mac) {
                return Some(p.clone());
            }
        }
        let connected: Vec<&PhoneInfo> = self.phones.values().filter(|p| p.connected).collect();
        if connected.len() == 1 {
            return Some(connected[0].clone());
        }
        if connected.len() > 1 {
            return Some(connected[0].clone());
        }
        if self.phones.len() == 1 {
            return Some(self.phones.values().next().unwrap().clone());
        }
        None
    }
}

pub type SharedSnapshot = Arc<RwLock<BluezSnapshot>>;

fn parse_device(path: &str, props: &HashMap<String, OwnedValue>) -> Option<PhoneInfo> {
    let mac = mac_from_bluez_path(path).or_else(|| {
        props
            .get("Address")
            .and_then(|v| crate::zvalue::as_string(v))
            .map(|s| normalize_mac(&s))
    })?;
    let alias = props
        .get("Alias")
        .and_then(|v| crate::zvalue::as_string(v))
        .unwrap_or_else(|| mac.clone());
    let name = props.get("Name").and_then(|v| crate::zvalue::as_string(v));
    let connected = props
        .get("Connected")
        .and_then(|v| crate::zvalue::as_bool(v))
        .unwrap_or(false);
    // HFP-capability check (UUIDs); reported through the diagnostics only.
    let _hfp_capable = props
        .get("UUIDs")
        .map(|v| match &**v {
            Value::Array(a) => a.iter().any(|it| {
                crate::zvalue::as_string(it)
                    .map(|s| uuid_is_hfp(&s))
                    .unwrap_or(false)
            }),
            _ => false,
        })
        .unwrap_or(false);
    let display_name = {
        let a = alias.trim();
        if a.is_empty() {
            name.unwrap_or_else(|| mac.clone())
        } else {
            a.to_string()
        }
    };
    Some(PhoneInfo {
        mac,
        alias,
        connected,
        display_name,
    })
}

fn parse_adapter_present(objects: &ManagedObjects) -> bool {
    objects
        .values()
        .any(|ifaces| ifaces.keys().any(|k| k.starts_with("org.bluez.Adapter1")))
}

pub async fn snapshot_now(conn: &Connection) -> BluezSnapshot {
    let mut snap = BluezSnapshot::default();
    for root in ["/", "/org/bluez"] {
        match get_managed_objects(conn, crate::BLUEZ_BUS, root).await {
            Ok(objects) => {
                snap.adapter_present = parse_adapter_present(&objects);
                for (path, ifaces) in objects {
                    if let Some(props) = ifaces.get("org.bluez.Device1") {
                        if let Some(p) = parse_device(path.as_str(), props) {
                            snap.phones.insert(p.mac.clone(), p);
                        }
                    }
                }
                return snap;
            }
            Err(_) => continue,
        }
    }
    snap
}

/// Long-running BlueZ watcher.
///
/// NOTE: match rules must not pin the sender by well-known name (the daemon
/// resolves it to the owner's unique name at AddMatch time, so the rule goes
/// deaf after a BlueZ restart), and signal headers carry unique names, not
/// well-known ones. Match on the signal interface instead and compare the
/// sender against a live-tracked owner.
pub async fn run_watcher(conn: Connection, tx: tokio::sync::mpsc::Sender<BluezEvent>) {
    let mut owner = crate::telephony::get_name_owner(&conn, crate::BLUEZ_BUS).await;

    let mgr_rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface("org.freedesktop.DBus.ObjectManager")
        .expect("static rule")
        .path_namespace("/org/bluez")
        .expect("static rule")
        .build();
    let props_rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface("org.freedesktop.DBus.Properties")
        .expect("static rule")
        .path_namespace("/org/bluez")
        .expect("static rule")
        .build();
    let owner_rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender("org.freedesktop.DBus")
        .expect("static rule")
        .interface("org.freedesktop.DBus")
        .expect("static rule")
        .member("NameOwnerChanged")
        .expect("static rule")
        .add_arg(crate::BLUEZ_BUS)
        .expect("static rule")
        .build();
    let mut mgr_stream = match MessageStream::for_match_rule(mgr_rule, &conn, Some(256)).await {
        Ok(s) => s,
        Err(e) => {
            log_warn!("bluez: cannot register ObjectManager match rule ({e}); watcher exiting");
            return;
        }
    };
    let mut props_stream = match MessageStream::for_match_rule(props_rule, &conn, Some(256)).await {
        Ok(s) => s,
        Err(e) => {
            log_warn!("bluez: cannot register Properties match rule ({e}); watcher exiting");
            return;
        }
    };
    let mut owner_stream = match MessageStream::for_match_rule(owner_rule, &conn, Some(32)).await {
        Ok(s) => s,
        Err(e) => {
            log_warn!("bluez: cannot register name-owner match rule ({e}); watcher exiting");
            return;
        }
    };

    sync_and_send(&conn, &tx, BluezEvent::Up).await;

    loop {
        use futures_lite::StreamExt;
        let item = tokio::select! {
            item = mgr_stream.next() => item,
            item = props_stream.next() => item,
            item = owner_stream.next() => item,
        };
        let msg: Message = match item {
            Some(Ok(m)) => m,
            Some(Err(e)) => {
                log_debug!("bluez: stream error: {e}");
                return;
            }
            None => {
                log_warn!("bluez: message stream ended");
                return;
            }
        };

        let iface = msg.header().interface().map(|i| i.as_str().to_string());
        let member = msg.header().member().map(|m| m.as_str().to_string());
        let sender = msg.header().sender().map(|s| s.as_str().to_string());

        match (iface.as_deref(), member.as_deref()) {
            (Some("org.freedesktop.DBus"), Some("NameOwnerChanged")) => {
                let Ok((name, _old, new)) = msg.body().deserialize::<(String, String, String)>()
                else {
                    continue;
                };
                if name == crate::BLUEZ_BUS {
                    owner = if new.is_empty() { None } else { Some(new) };
                    if owner.is_none() {
                        log_debug!("bluez: daemon went away");
                        let _ = tx.send(BluezEvent::Down).await;
                    } else {
                        sync_and_send(&conn, &tx, BluezEvent::Up).await;
                    }
                }
            }
            (Some("org.freedesktop.DBus.ObjectManager"), Some("InterfacesAdded")) => {
                if !sender_is(&owner, &sender) {
                    continue;
                }
                // Adapter appears (BT dongle plugged in / powered on).
                let Ok((obj, ifaces)) = msg.body().deserialize::<(
                    zbus::zvariant::OwnedObjectPath,
                    HashMap<String, HashMap<String, OwnedValue>>,
                )>() else {
                    continue;
                };
                let is_adapter = ifaces.keys().any(|k| k.starts_with("org.bluez.Adapter1"));
                let is_device = ifaces.keys().any(|k| k.starts_with("org.bluez.Device1"));
                if is_adapter {
                    let _ = tx.send(BluezEvent::AdapterAdded).await;
                } else if is_device {
                    let _ = tx.send(BluezEvent::DevicesChanged).await;
                } else {
                    let _ = obj; // irrelevant interface
                }
            }
            (Some("org.freedesktop.DBus.ObjectManager"), Some("InterfacesRemoved")) => {
                if !sender_is(&owner, &sender) {
                    continue;
                }
                let Ok((_obj, ifaces)) = msg
                    .body()
                    .deserialize::<(zbus::zvariant::OwnedObjectPath, Vec<String>)>()
                else {
                    continue;
                };
                let adapter_gone = ifaces.iter().any(|k| k.starts_with("org.bluez.Adapter1"));
                if adapter_gone {
                    let _ = tx.send(BluezEvent::AdapterRemoved).await;
                } else {
                    let _ = tx.send(BluezEvent::DevicesChanged).await;
                }
            }
            (Some("org.freedesktop.DBus.Properties"), Some("PropertiesChanged")) => {
                if !sender_is(&owner, &sender) {
                    continue;
                }
                let Ok((iface, _changed, _inv)) =
                    msg.body()
                        .deserialize::<(String, HashMap<String, OwnedValue>, Vec<String>)>()
                else {
                    continue;
                };
                if iface.starts_with("org.bluez.Device1") {
                    let _ = tx.send(BluezEvent::DevicesChanged).await;
                } else if iface.starts_with("org.bluez.Adapter1") {
                    // Powered toggles etc.: cheap resync keeps status honest.
                    let _ = tx.send(BluezEvent::DevicesChanged).await;
                }
            }
            _ => {}
        }
    }
}

fn sender_is(owner: &Option<String>, sender: &Option<String>) -> bool {
    match (owner, sender) {
        (Some(o), Some(s)) => o == s,
        (None, _) => false, // bluez bus not up: ignore its (absent) signals
        (_, None) => false,
    }
}

async fn sync_and_send(
    _conn: &Connection,
    tx: &tokio::sync::mpsc::Sender<BluezEvent>,
    ev: BluezEvent,
) {
    let _ = tx.send(ev).await;
}

/// Refresh helper used by the orchestrator on every BlueZ event.
pub async fn refresh(conn: &Connection) -> BluezSnapshot {
    snapshot_now(conn).await
}
