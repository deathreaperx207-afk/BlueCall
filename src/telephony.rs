//! Client of the PipeWire **native** Telephony D-Bus API.
//!
//! PipeWire's Bluetooth plugin owns `org.pipewire.Telephony` on the session bus
//! and exports (via `org.freedesktop.DBus.ObjectManager` at
//! `/org/pipewire/Telephony`):
//!
//! * `org.pipewire.Telephony.Manager`   — `SupportedCodecs`, `HasHfp`, `HasHsp`
//! * `org.pipewire.Telephony.AudioGateway` — one per connected HFP phone
//! * `org.pipewire.Telephony.Call`      — `State`, `LineIdentification`, `Name`
//!                                        and methods `Answer()` / `Hangup()`
//!
//! Everything here is event driven: one `MessageStream` over the whole session
//! bus, no polling.

use crate::events::TelephonyEvent;
use std::collections::HashMap;
use std::sync::Arc;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};
use zbus::{Connection, MatchRule, Message, MessageStream};

pub const IF_MANAGER: &str = "org.pipewire.Telephony.Manager";
pub const IF_AG: &str = "org.pipewire.Telephony.AudioGateway";
pub const IF_CALL: &str = "org.pipewire.Telephony.Call";

/// Info about the telephony service, gathered on (re)appearance.
#[derive(Debug, Clone, Default)]
pub struct TelephonyServiceInfo {
    pub available: bool,
    pub owner: Option<String>,
    pub hfp_role_enabled: Option<bool>,
    pub codecs: Vec<String>,
}

/// Probe the service synchronously (used at startup and by `--diagnose`).
pub async fn probe(conn: &Connection) -> TelephonyServiceInfo {
    let mut info = TelephonyServiceInfo::default();
    let owner: Option<String> = get_name_owner(conn, crate::TELEPHONY_BUS).await;
    info.owner = owner.clone();
    info.available = owner.is_some();
    if let Some(o) = owner {
        if let Ok(objects) =
            get_managed_objects(conn, crate::TELEPHONY_BUS, crate::TELEPHONY_PATH).await
        {
            for (path, ifaces) in &objects {
                if let Some(props) = ifaces.get(IF_MANAGER) {
                    info.hfp_role_enabled =
                        props.get("HasHfp").and_then(|v| crate::zvalue::as_bool(v));
                    if let Some(v) = props.get("SupportedCodecs") {
                        info.codecs = string_array_from_value(v);
                    }
                    log_debug!(
                        "telephony manager at {path}: hfp={:?} codecs={:?}",
                        info.hfp_role_enabled,
                        info.codecs
                    );
                }
            }
        } else {
            log_debug!("telephony: service {o} present but ObjectManager unreachable");
        }
    }
    info
}

pub async fn get_name_owner(conn: &Connection, name: &str) -> Option<String> {
    let reply = conn
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "GetNameOwner",
            &(name,),
        )
        .await
        .ok()?;
    reply.body().deserialize::<String>().ok()
}

pub type ManagedObjects = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>>;

pub async fn get_managed_objects(
    conn: &Connection,
    dest: &str,
    path: &str,
) -> Result<ManagedObjects, zbus::Error> {
    let reply = conn
        .call_method(
            Some(dest),
            path,
            Some("org.freedesktop.DBus.ObjectManager"),
            "GetManagedObjects",
            &(),
        )
        .await?;
    reply.body().deserialize::<ManagedObjects>()
}

fn string_array_from_value(v: &Value) -> Vec<String> {
    match v {
        Value::Array(a) => {
            let mut out = Vec::new();
            for item in a.iter() {
                if let Some(s) = crate::zvalue::as_string(item) {
                    out.push(s);
                }
            }
            out
        }
        _ => Vec::new(),
    }
}

/// Parse a Call/AG object's property map into flat fields.
fn parse_call_props(
    props: &HashMap<String, OwnedValue>,
) -> (Option<String>, Option<String>, Option<String>) {
    let state = props.get("State").and_then(|v| crate::zvalue::as_string(v));
    let line = props
        .get("LineIdentification")
        .and_then(|v| crate::zvalue::as_string(v));
    let name = props.get("Name").and_then(|v| crate::zvalue::as_string(v));
    (state, line, name)
}

/// Identify a phone from an AudioGateway object.
fn parse_ag_props(
    props: &HashMap<String, OwnedValue>,
) -> (Option<String>, Option<String>, Option<String>) {
    // Preferred: a BlueZ device object path; fall back to address / alias.
    let device_path = props
        .get("Device")
        .and_then(|v| crate::zvalue::as_string(v))
        .or_else(|| {
            props
                .get("SysPath")
                .and_then(|v| crate::zvalue::as_string(v))
        });
    let address = props
        .get("Address")
        .and_then(|v| crate::zvalue::as_string(v));
    let alias = props
        .get("Alias")
        .and_then(|v| crate::zvalue::as_string(v))
        .or_else(|| props.get("Name").and_then(|v| crate::zvalue::as_string(v)));
    (device_path, address, alias)
}

/// Long-running watcher. Sends deltas on `tx`; never returns in normal operation.
pub async fn run_watcher(conn: Connection, tx: async_channel_like::Tx) {
    let owner = Arc::new(tokio::sync::RwLock::new(None::<String>));

    // Initial resync.
    sync_service_state(&conn, &tx, &owner).await;

    // The bus only delivers broadcast signals to connections with matching
    // AddMatch rules; MessageStream::from() alone never sees any.
    //
    // NOTE: match rules must NOT pin the sender by well-known name: the daemon
    // resolves a well-known sender to the owner's unique name when the rule is
    // added, so a rule like sender='org.pipewire.Telephony' goes deaf the
    // moment the service restarts under a new unique name. Match on the signal
    // interface instead and drop foreign senders in code (`sender_matches`).
    // The path constraint keeps the rule distinct from the other watchers'
    // ObjectManager/Properties rules (zbus keys its dispatch channels by rule
    // string, so identical rules would silently replace each other).
    let mgr_rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface("org.freedesktop.DBus.ObjectManager")
        .expect("static rule")
        .path(crate::TELEPHONY_PATH)
        .expect("static rule")
        .build();
    let props_rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface("org.freedesktop.DBus.Properties")
        .expect("static rule")
        .path_namespace(crate::TELEPHONY_PATH)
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
        .add_arg(crate::TELEPHONY_BUS)
        .expect("static rule")
        .build();
    let mut mgr_stream = match MessageStream::for_match_rule(mgr_rule, &conn, Some(256)).await {
        Ok(s) => s,
        Err(e) => {
            log_warn!("telephony: cannot register ObjectManager match rule ({e}); watcher exiting");
            return;
        }
    };
    let mut props_stream = match MessageStream::for_match_rule(props_rule, &conn, Some(256)).await {
        Ok(s) => s,
        Err(e) => {
            log_warn!("telephony: cannot register Properties match rule ({e}); watcher exiting");
            return;
        }
    };
    let mut owner_stream = match MessageStream::for_match_rule(owner_rule, &conn, Some(32)).await {
        Ok(s) => s,
        Err(e) => {
            log_warn!("telephony: cannot register name-owner match rule ({e}); watcher exiting");
            return;
        }
    };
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
                log_debug!("telephony: stream error: {e}");
                // Connection-level failures will be handled by the reconnect
                // logic in the orchestrator; end this task.
                return;
            }
            None => {
                log_warn!("telephony: message stream ended");
                return;
            }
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
                if name == crate::TELEPHONY_BUS {
                    log_debug!("telephony: name owner changed to '{new}'");
                    sync_service_state(&conn, &tx, &owner).await;
                }
            }
            (Some("org.freedesktop.DBus.ObjectManager"), Some("InterfacesAdded")) => {
                if !sender_matches(&owner, &sender) || !path_relevant(path.as_deref()) {
                    continue;
                }
                let Ok((obj, ifaces)) = msg.body().deserialize::<(
                    OwnedObjectPath,
                    HashMap<String, HashMap<String, OwnedValue>>,
                )>() else {
                    continue;
                };
                handle_interfaces(&conn, &tx, obj.as_str(), &ifaces).await;
            }
            (Some("org.freedesktop.DBus.ObjectManager"), Some("InterfacesRemoved")) => {
                if !sender_matches(&owner, &sender) || !path_relevant(path.as_deref()) {
                    continue;
                }
                let Ok((obj, ifaces)) = msg.body().deserialize::<(OwnedObjectPath, Vec<String>)>()
                else {
                    continue;
                };
                for iface in &ifaces {
                    match iface.as_str() {
                        IF_CALL => {
                            let _ = tx
                                .send(TelephonyEvent::CallRemoved {
                                    path: obj.as_str().to_string(),
                                })
                                .await;
                        }
                        IF_AG => {
                            let _ = tx
                                .send(TelephonyEvent::AgRemoved {
                                    path: obj.as_str().to_string(),
                                })
                                .await;
                        }
                        _ => {}
                    }
                }
            }
            (Some("org.freedesktop.DBus.Properties"), Some("PropertiesChanged")) => {
                log_debug!(
                    "telephony: PropertiesChanged on {path:?} sender={sender:?} owner={:?}",
                    owner.try_read().map(|o| o.clone()).unwrap_or(None)
                );
                if !sender_matches(&owner, &sender) || !path_relevant(path.as_deref()) {
                    continue;
                }
                let Ok((iface, changed, _invalidated)) =
                    msg.body()
                        .deserialize::<(String, HashMap<String, OwnedValue>, Vec<String>)>()
                else {
                    continue;
                };
                let obj_path = path.clone().unwrap_or_default();
                match iface.as_str() {
                    IF_CALL => {
                        let (state, line, name) = parse_call_props(&changed);
                        let _ = tx
                            .send(TelephonyEvent::CallPropsChanged {
                                path: obj_path,
                                state,
                                line_identification: line,
                                name,
                            })
                            .await;
                    }
                    IF_MANAGER => {
                        // Role toggles / codec changes: re-report service state.
                        sync_service_state(&conn, &tx, &owner).await;
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

fn sender_matches(
    owner: &Arc<tokio::sync::RwLock<Option<String>>>,
    sender: &Option<String>,
) -> bool {
    match (owner.try_read(), sender) {
        (Ok(guard), Some(s)) => match guard.as_deref() {
            Some(o) => o == s,
            None => true, // owner unknown yet: accept, resync will fix
        },
        (Ok(_), None) => false,
        (Err(_), _) => true, // contested lock: be permissive
    }
}

fn path_relevant(path: Option<&str>) -> bool {
    path.map(|p| p == crate::TELEPHONY_PATH || p.starts_with(crate::TELEPHONY_PATH))
        .unwrap_or(false)
}

async fn sync_service_state(
    conn: &Connection,
    tx: &async_channel_like::Tx,
    owner: &Arc<tokio::sync::RwLock<Option<String>>>,
) {
    let info = probe(conn).await;
    *owner.write().await = info.owner.clone();
    if info.available {
        let _ = tx
            .send(TelephonyEvent::ServiceUp {
                hfp_role_enabled: info.hfp_role_enabled,
                codecs: info.codecs,
            })
            .await;
        // Full resync of AGs and calls.
        let paths = [crate::TELEPHONY_PATH, "/org/pipewire"];
        for root in paths {
            if let Ok(objects) = get_managed_objects(conn, crate::TELEPHONY_BUS, root).await {
                for (path, ifaces) in objects {
                    handle_interfaces(conn, tx, path.as_str(), &ifaces).await;
                }
                if root == crate::TELEPHONY_PATH {
                    break; // primary root worked
                }
            }
        }
    } else {
        let _ = tx.send(TelephonyEvent::ServiceDown).await;
    }
}

async fn handle_interfaces(
    _conn: &Connection,
    tx: &async_channel_like::Tx,
    obj: &str,
    ifaces: &HashMap<String, HashMap<String, OwnedValue>>,
) {
    for (iface, props) in ifaces {
        match iface.as_str() {
            IF_CALL => {
                let (state, line, name) = parse_call_props(props);
                let _ = tx
                    .send(TelephonyEvent::CallAdded {
                        path: obj.to_string(),
                        state,
                        line_identification: line,
                        name,
                    })
                    .await;
            }
            IF_AG => {
                let (dev_path, address, alias) = parse_ag_props(props);
                let _ = tx
                    .send(TelephonyEvent::AgAdded {
                        path: obj.to_string(),
                        device_object_path: dev_path,
                        address,
                        alias,
                    })
                    .await;
            }
            _ => {}
        }
    }
}

/// Call control: `Answer()` / `Hangup()` on a `org.pipewire.Telephony.Call` object.
pub async fn call_method_on_call(
    conn: &Connection,
    call_path: &str,
    method: &str,
) -> Result<(), zbus::Error> {
    let path = ObjectPath::try_from(call_path)
        .map_err(|_| zbus::Error::Failure(format!("invalid call path {call_path}")))?;
    conn.call_method(Some(crate::TELEPHONY_BUS), path, Some(IF_CALL), method, &())
        .await
        .map(|_| ())
}

/// Tiny abstraction so tests can inject a different channel.
pub mod async_channel_like {
    pub type Tx = tokio::sync::mpsc::Sender<crate::events::TelephonyEvent>;
}
