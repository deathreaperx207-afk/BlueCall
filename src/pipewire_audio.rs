//! PipeWire audio-graph monitoring over D-Bus (`org.pipewire` ObjectManager),
//! used to identify and mute the HFP uplink node (mic audio sent to the phone).
//!
//! PipeWire exports every global on the session bus as an object implementing
//! `org.freedesktop.DBus.Properties` with a single `props` dict. We watch for
//! bluez5 Device globals (`bluez_card.*`) and Node globals (`bluez_input.*`,
//! `media.class == Audio/Source`).
//!
//! Identification is deliberately conservative: we only accept an uplink node
//! whose owning device MAC matches the connected phone (or whose own name
//! embeds the MAC). If we cannot be confident, mute stays disabled rather than
//! risking an unrelated device being muted.

use crate::events::AudioEvent;
use crate::telephony::get_managed_objects;
use crate::zvalue::{normalize_mac, variant_props};
use futures_lite::StreamExt;
use std::collections::HashMap;
use std::sync::Arc;
use zbus::zvariant::{OwnedValue, Value};
use zbus::{Connection, MatchRule, Message, MessageStream};

pub const PROPS_IFACE: &str = "org.freedesktop.DBus.Properties";

#[derive(Debug, Clone, Default)]
pub struct PwDevice {
    pub path: String,
    pub name: Option<String>,
    pub alias: Option<String>,
    /// Normalized MAC, when derivable (from device.address or bluez_card.<mac>).
    pub mac: Option<String>,
    pub is_bluez: bool,
}

#[derive(Debug, Clone, Default)]
pub struct PwNode {
    pub path: String,
    pub node_name: Option<String>,
    pub media_class: Option<String>,
    /// Global id of the owning device (parsed from `/org/pipewire/Device_<id>`).
    pub device_id: Option<u32>,
    pub muted: Option<bool>,
    /// MAC embedded in the node name (`bluez_input.40_9F_38_AA_BB_CC.1`).
    pub mac: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct AudioSnapshot {
    pub devices: HashMap<String, PwDevice>,
    pub nodes: HashMap<String, PwNode>,
}

/// `bluez_input.40_9F_38_AA_BB_CC.1` → `409f38aabbcc`
pub fn mac_from_node_name(name: &str) -> Option<String> {
    let body = name
        .strip_prefix("bluez_input.")
        .or_else(|| name.strip_prefix("bluez_output."))
        .or_else(|| name.strip_prefix("api.bluez5.source."))?;
    let mac_part = body.split('.').next()?;
    let mac = normalize_mac(mac_part);
    if mac.len() == 12 {
        Some(mac)
    } else {
        None
    }
}

impl AudioSnapshot {
    fn device_mac(dev: &PwDevice) -> Option<String> {
        if let Some(m) = &dev.mac {
            if m.len() == 12 {
                return Some(m.clone());
            }
        }
        if let Some(n) = &dev.name {
            if let Some(rest) = n.strip_prefix("bluez_card.") {
                let m = normalize_mac(rest);
                if m.len() == 12 {
                    return Some(m);
                }
            }
        }
        None
    }

    /// Confidently identified uplink (mic → phone) node for a phone MAC.
    pub fn uplink_node_for_device(&self, mac: &str) -> Option<&PwNode> {
        let target = normalize_mac(mac);
        if target.len() != 12 {
            return None;
        }
        // Devices that belong to this phone (by MAC).
        let dev_ids: Vec<&String> = self
            .devices
            .iter()
            .filter(|(_, d)| d.is_bluez && Self::device_mac(d).as_deref() == Some(target.as_str()))
            .map(|(k, _)| k)
            .collect();

        let mut best: Option<&PwNode> = None;
        for node in self.nodes.values() {
            if node.media_class.as_deref() != Some("Audio/Source") {
                continue;
            }
            let mac_in_name = node.mac.as_deref() == Some(target.as_str());
            let via_device = node
                .device_id
                .map(|id| dev_ids.iter().any(|k| k.ends_with(&format!("_{id}"))))
                .unwrap_or(false);
            if !(mac_in_name || via_device) {
                continue;
            }
            let is_input = node
                .node_name
                .as_deref()
                .map(|n| n.starts_with("bluez_input."))
                .unwrap_or(false);
            match best {
                Some(b) => {
                    let b_is_input = b
                        .node_name
                        .as_deref()
                        .map(|n| n.starts_with("bluez_input."))
                        .unwrap_or(false);
                    if is_input && !b_is_input {
                        best = Some(node);
                    }
                }
                None => best = Some(node),
            }
        }
        best
    }
}

fn parse_props_ifaces(
    ifaces: &HashMap<String, HashMap<String, OwnedValue>>,
) -> Option<HashMap<String, OwnedValue>> {
    for (iface, props) in ifaces {
        if iface.starts_with("org.freedesktop.DBus.Properties") {
            if let Some(v) = props.get("props") {
                return Some(variant_props(v));
            }
        }
    }
    None
}

fn global_id_from_path(path: &str) -> Option<u32> {
    path.rsplit('_').next()?.parse().ok()
}

enum Obj {
    Device(PwDevice),
    Node(PwNode),
    None,
}

fn parse_object(path: &str, props: &HashMap<String, OwnedValue>) -> Obj {
    let node_name = props
        .get("node.name")
        .and_then(|v| crate::zvalue::as_string(v));
    let media_class = props
        .get("media.class")
        .and_then(|v| crate::zvalue::as_string(v));
    let device_alias = props
        .get("device.alias")
        .and_then(|v| crate::zvalue::as_string(v));
    let device_name = props
        .get("device.name")
        .and_then(|v| crate::zvalue::as_string(v));

    if device_name.is_some() || (device_alias.is_some() && node_name.is_none()) {
        let mac = props
            .get("device.address")
            .and_then(|v| crate::zvalue::as_string(v))
            .map(|s| normalize_mac(&s))
            .filter(|m| m.len() == 12);
        let is_bluez = device_name
            .as_deref()
            .map(|n| n.starts_with("bluez_card."))
            .unwrap_or(false)
            || path.contains("Device");
        return Obj::Device(PwDevice {
            path: path.to_string(),
            name: device_name,
            alias: device_alias,
            mac,
            is_bluez,
        });
    }

    if let Some(node_name) = node_name {
        let device_id = props
            .get("device.id")
            .and_then(|v| crate::zvalue::as_u32(v))
            .or_else(|| global_id_from_path(path));
        let muted = props.get("mute").and_then(|v| crate::zvalue::as_bool(v));
        return Obj::Node(PwNode {
            path: path.to_string(),
            node_name: Some(node_name.clone()),
            media_class,
            device_id,
            muted,
            mac: mac_from_node_name(&node_name),
        });
    }
    Obj::None
}

/// Update a snapshot from one managed object's props.
pub fn apply_object(snap: &mut AudioSnapshot, path: &str, props: &HashMap<String, OwnedValue>) {
    match parse_object(path, props) {
        Obj::Device(d) => {
            snap.devices.insert(path.to_string(), d);
        }
        Obj::Node(n) => {
            snap.nodes.insert(path.to_string(), n);
        }
        Obj::None => {}
    }
}

pub async fn full_snapshot(conn: &Connection) -> AudioSnapshot {
    let mut snap = AudioSnapshot::default();
    match get_managed_objects(conn, crate::PW_BUS, "/org/pipewire").await {
        Ok(objects) => {
            for (path, ifaces) in objects {
                match parse_props_ifaces(&ifaces) {
                    Some(props) => apply_object(&mut snap, path.as_str(), &props),
                    None => log_debug!(
                        "pipewire: no props iface on {path}: {}",
                        ifaces.keys().next().cloned().unwrap_or_default()
                    ),
                }
            }
        }
        Err(e) => log_debug!("pipewire: ObjectManager unavailable: {e}"),
    }
    snap
}

/// Long-running watcher; pushes fresh snapshots on every relevant change.
pub async fn run_watcher(conn: Connection, tx: tokio::sync::mpsc::Sender<AudioEvent>) {
    let push = |tx: &tokio::sync::mpsc::Sender<AudioEvent>, snap: AudioSnapshot| {
        let tx = tx.clone();
        async move {
            let _ = tx.send(AudioEvent::SnapshotChanged(Arc::new(snap))).await;
        }
    };

    // Track the current owner of org.pipewire so we only process its signals.
    let mut owner = crate::telephony::get_name_owner(&conn, crate::PW_BUS).await;

    // The bus only delivers broadcast signals to connections with matching
    // AddMatch rules; register rules for the graph signals + name-owner
    // changes. Rules must not pin the sender by well-known name (the daemon
    // resolves it to a unique name at AddMatch time, so the rule would go
    // deaf after a service restart) -- filter by owner in code instead.
    // Path-scoped rules keep them distinct from the other watchers' rules
    // (zbus keys dispatch channels by rule string).
    let mgr_rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface("org.freedesktop.DBus.ObjectManager")
        .expect("static rule")
        .path_namespace(crate::PW_PATH)
        .expect("static rule")
        .build();
    let props_rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface("org.freedesktop.DBus.Properties")
        .expect("static rule")
        .path_namespace(crate::PW_PATH)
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
        .add_arg(crate::PW_BUS)
        .expect("static rule")
        .build();
    let mut mgr_stream = match MessageStream::for_match_rule(mgr_rule, &conn, Some(256)).await {
        Ok(s) => s,
        Err(e) => {
            log_warn!("pipewire: cannot register ObjectManager match rule ({e}); watcher exiting");
            return;
        }
    };
    let mut props_stream = match MessageStream::for_match_rule(props_rule, &conn, Some(256)).await {
        Ok(s) => s,
        Err(e) => {
            log_warn!("pipewire: cannot register Properties match rule ({e}); watcher exiting");
            return;
        }
    };
    let mut owner_stream = match MessageStream::for_match_rule(owner_rule, &conn, Some(32)).await {
        Ok(s) => s,
        Err(e) => {
            log_warn!("pipewire: cannot register name-owner match rule ({e}); watcher exiting");
            return;
        }
    };

    // Initial snapshot AFTER the rules are live (see telephony watcher note).
    let snap = full_snapshot(&conn).await;
    log_debug!(
        "pipewire: initial snapshot: {} devices, {} nodes",
        snap.devices.len(),
        snap.nodes.len()
    );
    push(&tx, snap).await;

    loop {
        let item = tokio::select! {
            item = mgr_stream.next() => item,
            item = props_stream.next() => item,
            item = owner_stream.next() => item,
        };
        let msg: Message = match item {
            Some(Ok(m)) => m,
            Some(Err(e)) => {
                log_debug!("pipewire: stream error: {e}");
                return;
            }
            None => return,
        };

        let iface = msg.header().interface().map(|i| i.as_str().to_string());
        let member = msg.header().member().map(|m| m.as_str().to_string());
        let path = msg.header().path().map(|p| p.as_str().to_string());
        let sender = msg.header().sender().map(|s| s.as_str().to_string());

        match (iface.as_deref(), member.as_deref()) {
            (Some("org.freedesktop.DBus"), Some("NameOwnerChanged")) => {
                let Ok((name, _old, new)) = msg.body().deserialize::<(String, String, String)>()
                else {
                    continue;
                };
                if name == crate::PW_BUS {
                    owner = if new.is_empty() { None } else { Some(new) };
                    let snap = full_snapshot(&conn).await;
                    push(&tx, snap).await;
                }
            }
            (Some("org.freedesktop.DBus.ObjectManager"), Some("InterfacesAdded"))
            | (Some("org.freedesktop.DBus.ObjectManager"), Some("InterfacesRemoved")) => {
                if !sender_is(&owner, &sender) {
                    continue;
                }
                let snap = full_snapshot(&conn).await;
                log_debug!(
                    "pipewire: graph changed: {} devices, {} nodes",
                    snap.devices.len(),
                    snap.nodes.len()
                );
                push(&tx, snap).await;
            }
            (Some("org.freedesktop.DBus.Properties"), Some("PropertiesChanged")) => {
                if !sender_is(&owner, &sender) {
                    continue;
                }
                // A PipeWire global's `props` dict changed (e.g. node mute).
                // Body: (iface, changed-dict, invalidated-list); path in header.
                let Some(obj_path) = path else { continue };
                let Ok((_iface, changed, _inv)) =
                    msg.body()
                        .deserialize::<(String, HashMap<String, OwnedValue>, Vec<String>)>()
                else {
                    continue;
                };
                if let Some(props_v) = changed.get("props") {
                    let mut snap = full_snapshot(&conn).await;
                    apply_object(&mut snap, &obj_path, &variant_props(props_v));
                    log_debug!(
                        "pipewire: props changed on {obj_path}: {} devices, {} nodes",
                        snap.devices.len(),
                        snap.nodes.len()
                    );
                    push(&tx, snap).await;
                }
            }
            _ => {}
        }
    }
}

fn sender_is(owner: &Option<String>, sender: &Option<String>) -> bool {
    match (owner, sender) {
        (Some(o), Some(s)) => o == s,
        (None, _) => false, // pipewire bus not up: ignore its (absent) signals
        (_, None) => false,
    }
}

/// Set a node's `mute` prop via org.freedesktop.DBus.Properties.Set, then
/// read it back to verify. Returns the *actual* state after the operation.
pub async fn set_node_mute(conn: &Connection, node_path: &str, mute: bool) -> Result<bool, String> {
    let dict: HashMap<String, Value<'static>> =
        HashMap::from([("mute".to_string(), Value::new(mute))]);
    conn.call_method(
        Some(crate::PW_BUS),
        node_path,
        Some(PROPS_IFACE),
        "Set",
        &(PROPS_IFACE, "props", zbus::zvariant::Value::from(dict)),
    )
    .await
    .map_err(|e| format!("PipeWire Set(mute) failed: {e}"))?;

    node_mute_state(conn, node_path)
        .await
        .ok_or_else(|| "could not read back mute state after Set".to_string())
}

/// Read a node's current mute state (None = unknown).
pub async fn node_mute_state(conn: &Connection, node_path: &str) -> Option<bool> {
    let reply = conn
        .call_method(
            Some(crate::PW_BUS),
            node_path,
            Some(PROPS_IFACE),
            "Get",
            &(PROPS_IFACE, "props"),
        )
        .await
        .ok()?;
    let value = reply.body().deserialize::<OwnedValue>().ok()?;
    variant_props(&value)
        .get("mute")
        .and_then(|v| crate::zvalue::as_bool(v))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mac_from_node_names() {
        assert_eq!(
            mac_from_node_name("bluez_input.40_9F_38_AA_BB_CC.1"),
            Some("409f38aabbcc".to_string())
        );
        assert_eq!(
            mac_from_node_name("bluez_output.40_9f_38_aa_bb_cc.1"),
            Some("409f38aabbcc".to_string())
        );
        assert_eq!(
            mac_from_node_name("alsa_input.pci-0000_00_1f.3.analog-stereo"),
            None
        );
        assert_eq!(mac_from_node_name("bluez_input.1.2"), None);
    }

    #[test]
    fn uplink_matching_prefers_bluez_input_source() {
        let mut snap = AudioSnapshot::default();
        snap.devices.insert(
            "/org/pipewire/Device_7".into(),
            PwDevice {
                path: "/org/pipewire/Device_7".into(),
                name: Some("bluez_card.40_9F_38_AA_BB_CC".into()),
                alias: Some("Pixel 7".into()),
                mac: Some("409f38aabbcc".into()),
                is_bluez: true,
            },
        );
        snap.nodes.insert(
            "/org/pipewire/Node_8".into(),
            PwNode {
                path: "/org/pipewire/Node_8".into(),
                node_name: Some("bluez_output.40_9F_38_AA_BB_CC.1".into()),
                media_class: Some("Audio/Sink".into()),
                device_id: Some(7),
                muted: None,
                mac: Some("409f38aabbcc".into()),
            },
        );
        snap.nodes.insert(
            "/org/pipewire/Node_9".into(),
            PwNode {
                path: "/org/pipewire/Node_9".into(),
                node_name: Some("bluez_input.40_9F_38_AA_BB_CC.1".into()),
                media_class: Some("Audio/Source".into()),
                device_id: Some(7),
                muted: Some(false),
                mac: Some("409f38aabbcc".into()),
            },
        );
        // An unrelated laptop mic must never be picked.
        snap.nodes.insert(
            "/org/pipewire/Node_10".into(),
            PwNode {
                path: "/org/pipewire/Node_10".into(),
                node_name: Some("alsa_input.pci-0000.analog-stereo".into()),
                media_class: Some("Audio/Source".into()),
                device_id: None,
                muted: Some(false),
                mac: None,
            },
        );

        let up = snap.uplink_node_for_device("40:9F:38:AA:BB:CC").unwrap();
        assert_eq!(up.path, "/org/pipewire/Node_9");

        // A different phone MAC yields nothing even though a laptop mic exists.
        assert!(snap.uplink_node_for_device("112233445566").is_none());
        assert!(snap.uplink_node_for_device("garbage").is_none());
    }
}
