//! BlueZ monitoring: adapters, paired phones and their connection state.
//!
//! BlueCall only *reads* BlueZ state. It never powers adapters, starts
//! discovery, pairs or connects anything; pairing is done in the desktop's
//! Bluetooth settings and the HFP profile is enabled on the phone.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use futures_util::StreamExt;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tracing::{debug, warn};
use zbus::fdo::DBusProxy;
use zbus::proxy::{Builder as ProxyBuilder, CacheProperties, Proxy};
use zbus::zvariant::OwnedObjectPath;
use zbus::{Connection, Message};

use crate::bus::{
    apply_changes, bool_prop, emit, prop_maps_equal, str_prop, str_vec_prop, BusHandle,
    EventSender, IfaceMap, ManagedObjects, PropMap,
};
use crate::core::event::{BluetoothCommand, Event};
use crate::core::model::{
    normalize_address, AdapterInfo, PhoneInfo, HFP_AG_UUID, HSP_AG_UUID, PBAP_PSE_UUID,
};
use crate::telephony::api::{error_name, IFACE_OBJECT_MANAGER, IFACE_PROPERTIES};

pub const SERVICE: &str = "org.bluez";
pub const ROOT_PATH: &str = "/";
pub const IFACE_ADAPTER: &str = "org.bluez.Adapter1";
pub const IFACE_DEVICE: &str = "org.bluez.Device1";

const NOTE_NOT_RUNNING: &str = "BlueZ is not running.";

/// Builds an adapter model from `org.bluez.Adapter1` properties.
pub fn adapter_from(path: &str, props: &PropMap) -> Option<AdapterInfo> {
    Some(AdapterInfo {
        path: path.to_string(),
        address: normalize_address(&str_prop(props, "Address")?),
        name: str_prop(props, "Name"),
        alias: str_prop(props, "Alias"),
        powered: bool_prop(props, "Powered").unwrap_or(false),
    })
}

/// Builds a phone model from `org.bluez.Device1` properties.
pub fn phone_from(path: &str, props: &PropMap) -> Option<PhoneInfo> {
    Some(PhoneInfo {
        address: normalize_address(&str_prop(props, "Address")?),
        name: str_prop(props, "Name"),
        alias: str_prop(props, "Alias"),
        icon: str_prop(props, "Icon"),
        paired: bool_prop(props, "Paired").unwrap_or(false),
        trusted: bool_prop(props, "Trusted").unwrap_or(false),
        connected: bool_prop(props, "Connected").unwrap_or(false),
        uuids: str_vec_prop(props, "UUIDs"),
        path: path.to_string(),
    })
}

/// Whether a BlueZ device is a phone BlueCall can place calls through.
///
/// The device must be paired and advertise the Hands-Free Audio Gateway role
/// (or, when BlueZ has not fetched its service records yet, look like a
/// phone). Headsets, speakers and keyboards are ignored.
pub fn is_phone_candidate(props: &PropMap) -> bool {
    if !bool_prop(props, "Paired").unwrap_or(false) {
        return false;
    }
    let uuids = str_vec_prop(props, "UUIDs");
    let has_voice_gateway = uuids
        .iter()
        .any(|u| u.eq_ignore_ascii_case(HFP_AG_UUID) || u.eq_ignore_ascii_case(HSP_AG_UUID));
    has_voice_gateway || (uuids.is_empty() && str_prop(props, "Icon").as_deref() == Some("phone"))
}

/// Starts the BlueZ monitor. Returns the sender for refresh commands.
pub fn spawn(bus: BusHandle, events: EventSender) -> mpsc::UnboundedSender<BluetoothCommand> {
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
    tokio::spawn(monitor_loop(bus, events, cmd_rx));
    cmd_tx
}

#[derive(Default)]
struct MonitorState {
    adapters: HashMap<String, PropMap>,
    devices: HashMap<String, PropMap>,
    /// Device paths currently reported as phones.
    phones: HashSet<String>,
    tasks: HashMap<String, JoinHandle<()>>,
}

struct Signal {
    path: String,
    message: Message,
}

enum Exit {
    BusLost,
    ServiceLost,
}

async fn monitor_loop(
    mut bus: BusHandle,
    events: EventSender,
    mut commands: mpsc::UnboundedReceiver<BluetoothCommand>,
) {
    loop {
        let Some(conn) = bus.wait_ready().await else {
            return;
        };
        match run_monitor(&conn, &events, &mut bus, &mut commands).await {
            Exit::BusLost => {
                emit(&events, Event::BluezAvailability { available: false });
                if bus.changed().await.is_none() {
                    return;
                }
            }
            Exit::ServiceLost => {
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        }
    }
}

async fn object_proxy(conn: &Connection, path: &str) -> zbus::Result<Proxy<'static>> {
    ProxyBuilder::<Proxy<'static>>::new(conn)
        .destination(SERVICE)?
        .path(path.to_string())?
        .interface(IFACE_PROPERTIES)?
        .cache_properties(CacheProperties::No)
        .build()
        .await
}

async fn manager_proxy(conn: &Connection) -> zbus::Result<Proxy<'static>> {
    ProxyBuilder::<Proxy<'static>>::new(conn)
        .destination(SERVICE)?
        .path(ROOT_PATH)?
        .interface(IFACE_OBJECT_MANAGER)?
        .cache_properties(CacheProperties::No)
        .build()
        .await
}

fn emit_device(state: &mut MonitorState, events: &EventSender, path: &str) {
    let Some(props) = state.devices.get(path) else {
        return;
    };
    if is_phone_candidate(props) {
        if let Some(phone) = phone_from(path, props) {
            state.phones.insert(path.to_string());
            emit(events, Event::PhoneChanged(phone));
        }
    } else if state.phones.remove(path) {
        let address = str_prop(props, "Address").unwrap_or_default();
        emit(events, Event::PhoneRemoved { address });
    }
}

fn emit_adapter(state: &MonitorState, events: &EventSender, path: &str) {
    if let Some(adapter) = state.adapters.get(path).and_then(|p| adapter_from(path, p)) {
        emit(events, Event::AdapterChanged(adapter));
    }
}

async fn subscribe(
    state: &mut MonitorState,
    conn: &Connection,
    sig_tx: &mpsc::UnboundedSender<Signal>,
    path: &str,
) {
    match object_proxy(conn, path).await {
        Ok(proxy) => match proxy.receive_all_signals().await {
            Ok(mut stream) => {
                let tx = sig_tx.clone();
                let key = path.to_string();
                let task_path = key.clone();
                let task = tokio::spawn(async move {
                    while let Some(message) = stream.next().await {
                        if tx
                            .send(Signal {
                                path: task_path.clone(),
                                message,
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                });
                state.tasks.insert(key, task);
            }
            Err(err) => warn!(%err, path, "cannot subscribe to BlueZ object signals"),
        },
        Err(err) => warn!(%err, path, "cannot create BlueZ object proxy"),
    }
}

/// Adds or refreshes one object from an `InterfacesAdded` / `GetManagedObjects`
/// payload.
async fn upsert_object(
    state: &mut MonitorState,
    conn: &Connection,
    events: &EventSender,
    sig_tx: &mpsc::UnboundedSender<Signal>,
    path: &str,
    ifaces: &IfaceMap,
) {
    if let Some(props) = ifaces.get(IFACE_ADAPTER) {
        if !state.adapters.contains_key(path) {
            state.adapters.insert(path.to_string(), props.clone());
            // Subscribe before announcing, then re-read: a change between the
            // announcement and the subscription must not be lost.
            subscribe(state, conn, sig_tx, path).await;
            emit_adapter(state, events, path);
            refresh_object(state, conn, events, path).await;
        }
    }
    if let Some(props) = ifaces.get(IFACE_DEVICE) {
        if !state.devices.contains_key(path) {
            state.devices.insert(path.to_string(), props.clone());
            subscribe(state, conn, sig_tx, path).await;
            emit_device(state, events, path);
            refresh_object(state, conn, events, path).await;
        }
    }
}

/// Re-reads an object's properties and reports them.
async fn refresh_object(
    state: &mut MonitorState,
    conn: &Connection,
    events: &EventSender,
    path: &str,
) {
    let iface = if state.adapters.contains_key(path) {
        IFACE_ADAPTER
    } else if state.devices.contains_key(path) {
        IFACE_DEVICE
    } else {
        return;
    };
    let Ok(proxy) = object_proxy(conn, path).await else {
        return;
    };
    let Ok(fresh) = proxy.call::<_, _, PropMap>("GetAll", &(iface,)).await else {
        return;
    };
    if state.adapters.contains_key(path) {
        if !state
            .adapters
            .get(path)
            .is_some_and(|old| prop_maps_equal(old, &fresh))
        {
            state.adapters.insert(path.to_string(), fresh);
            emit_adapter(state, events, path);
        }
    } else if !state
        .devices
        .get(path)
        .is_some_and(|old| prop_maps_equal(old, &fresh))
    {
        state.devices.insert(path.to_string(), fresh);
        emit_device(state, events, path);
    }
}

fn remove_object(state: &mut MonitorState, events: &EventSender, path: &str) {
    if let Some(task) = state.tasks.remove(path) {
        task.abort();
    }
    if state.adapters.remove(path).is_some() {
        emit(
            events,
            Event::AdapterRemoved {
                path: path.to_string(),
            },
        );
    }
    if state.devices.remove(path).is_some() && state.phones.remove(path) {
        emit(
            events,
            Event::PhoneRemoved {
                address: String::new(),
            },
        );
    }
}

async fn resync(
    state: &mut MonitorState,
    conn: &Connection,
    events: &EventSender,
    sig_tx: &mpsc::UnboundedSender<Signal>,
    manager: &Proxy<'_>,
) {
    let objects: ManagedObjects = match manager.call("GetManagedObjects", &()).await {
        Ok(objects) => objects,
        Err(err) => {
            warn!(%err, "BlueZ GetManagedObjects failed");
            return;
        }
    };
    for (path, ifaces) in &objects {
        upsert_object(state, conn, events, sig_tx, path.as_str(), ifaces).await;
    }
    let known: Vec<String> = state
        .adapters
        .keys()
        .chain(state.devices.keys())
        .cloned()
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    for path in known {
        let present = OwnedObjectPath::try_from(path.clone())
            .map(|p| objects.contains_key(&p))
            .unwrap_or(false);
        if !present {
            remove_object(state, events, &path);
        }
    }
}

async fn run_monitor(
    conn: &Connection,
    events: &EventSender,
    bus: &mut BusHandle,
    commands: &mut mpsc::UnboundedReceiver<BluetoothCommand>,
) -> Exit {
    let dbus = if conn.is_bus() {
        match DBusProxy::new(conn).await {
            Ok(dbus) => Some(dbus),
            Err(err) => {
                warn!(%err, "cannot reach the system bus driver");
                return Exit::BusLost;
            }
        }
    } else {
        None
    };
    let mut owner_stream = match &dbus {
        Some(dbus) => match dbus
            .receive_name_owner_changed_with_args(&[(0, SERVICE)])
            .await
        {
            Ok(stream) => Some(stream),
            Err(err) => {
                warn!(%err, "cannot watch BlueZ");
                return Exit::BusLost;
            }
        },
        None => None,
    };
    let (sig_tx, mut sig_rx) = mpsc::unbounded_channel::<Signal>();
    let mut state = MonitorState::default();
    let mut reported_unavailable = false;

    loop {
        let has_owner = match &dbus {
            Some(dbus) => dbus
                .name_has_owner(zbus::names::BusName::try_from(SERVICE).expect("valid name"))
                .await
                .unwrap_or(false),
            None => true,
        };
        if !has_owner {
            if !reported_unavailable {
                emit(events, Event::BluezAvailability { available: false });
                reported_unavailable = true;
            }
            tokio::select! {
                changed = async {
                    match owner_stream.as_mut() {
                        Some(stream) => stream.next().await.map(|c| c.args().map(|a| a.new_owner().is_some()).unwrap_or(false)),
                        None => std::future::pending().await,
                    }
                } => match changed {
                    Some(true) => continue,
                    Some(false) => continue,
                    None => return Exit::BusLost,
                },
                _ = bus.changed() => return Exit::BusLost,
                _ = commands.recv() => continue,
            }
        }

        let manager = match manager_proxy(conn).await {
            Ok(proxy) => proxy,
            Err(err) => {
                warn!(%err, "cannot create the BlueZ object manager proxy");
                return Exit::ServiceLost;
            }
        };
        let mut manager_signals = match manager.receive_all_signals().await {
            Ok(stream) => stream,
            Err(err) => {
                warn!(%err, "cannot subscribe to BlueZ object manager signals");
                return Exit::ServiceLost;
            }
        };

        match manager
            .call::<_, _, ManagedObjects>("GetManagedObjects", &())
            .await
        {
            Ok(objects) => {
                emit(events, Event::BluezAvailability { available: true });
                for (path, ifaces) in &objects {
                    upsert_object(&mut state, conn, events, &sig_tx, path.as_str(), ifaces).await;
                }
            }
            Err(err) => {
                warn!(%err, "BlueZ GetManagedObjects failed");
                emit(events, Event::BluezAvailability { available: false });
                tokio::time::sleep(Duration::from_secs(2)).await;
                continue;
            }
        }

        debug!("entering the BlueZ event loop");
        loop {
            tokio::select! {
                biased;
                _ = bus.changed() => return Exit::BusLost,
                changed = async {
                    match owner_stream.as_mut() {
                        Some(stream) => stream.next().await.map(|c| c.args().map(|a| a.new_owner().is_none()).unwrap_or(false)),
                        None => std::future::pending().await,
                    }
                } => match changed {
                    Some(true) => {
                        debug!("BlueZ went away");
                        emit(events, Event::BluezAvailability { available: false });
                        reported_unavailable = true;
                        break;
                    }
                    Some(false) => {}
                    None => return Exit::BusLost,
                },
                message = manager_signals.next() => match message {
                    Some(message) => {
                        let member = message.header().member().map(|m| m.as_str().to_string()).unwrap_or_default();
                        match member.as_str() {
                            "InterfacesAdded" => {
                                if let Ok((path, ifaces)) = message.body().deserialize::<(OwnedObjectPath, IfaceMap)>() {
                                    upsert_object(&mut state, conn, events, &sig_tx, path.as_str(), &ifaces).await;
                                }
                            }
                            "InterfacesRemoved" => {
                                if let Ok((path, _)) = message.body().deserialize::<(OwnedObjectPath, Vec<String>)>() {
                                    remove_object(&mut state, events, path.as_str());
                                }
                            }
                            _ => {}
                        }
                    }
                    None => return Exit::BusLost,
                },
                signal = sig_rx.recv() => match signal {
                    Some(Signal { path, message }) => {
                        if message.header().member().map(|m| m.as_str()) != Some("PropertiesChanged") {
                            continue;
                        }
                        let Ok((_iface, changed, invalidated)) = message.body().deserialize::<(String, PropMap, Vec<String>)>() else {
                            continue;
                        };
                        if state.adapters.contains_key(&path) {
                            if let Some(props) = state.adapters.get_mut(&path) {
                                if apply_changes(props, changed.clone(), &invalidated) {
                                    emit_adapter(&state, events, &path);
                                }
                            }
                        }
                        if state.devices.contains_key(&path) {
                            let mut changed_device = false;
                            if let Some(props) = state.devices.get_mut(&path) {
                                changed_device = apply_changes(props, changed, &invalidated);
                            }
                            if changed_device {
                                emit_device(&mut state, events, &path);
                            }
                        }
                        if !invalidated.is_empty() {
                            refresh_object(&mut state, conn, events, &path).await;
                        }
                    }
                    None => return Exit::BusLost,
                },
                command = commands.recv() => match command {
                    Some(BluetoothCommand::Refresh) | None => {
                        resync(&mut state, conn, events, &sig_tx, &manager).await;
                    }
                },
            }
        }
    }
}

/// One-shot snapshot used by the diagnostic tool.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BluetoothProbe {
    pub service_present: bool,
    pub adapters: Vec<(String, String, bool)>,
    /// `(address, name, paired, connected, has_hfp, has_pbap, is_phone)`
    pub devices: Vec<(String, String, bool, bool, bool, bool, bool)>,
    pub note: String,
}

pub async fn probe(conn: &Connection) -> BluetoothProbe {
    let mut probe = BluetoothProbe::default();
    if conn.is_bus() {
        match DBusProxy::new(conn).await {
            Ok(dbus) => {
                probe.service_present = dbus
                    .name_has_owner(zbus::names::BusName::try_from(SERVICE).expect("valid name"))
                    .await
                    .unwrap_or(false);
            }
            Err(err) => {
                probe.note = format!("cannot reach the system bus driver: {err}");
                return probe;
            }
        }
        if !probe.service_present {
            probe.note = NOTE_NOT_RUNNING.to_string();
            return probe;
        }
    }
    let manager = match manager_proxy(conn).await {
        Ok(proxy) => proxy,
        Err(err) => {
            probe.note = format!("cannot create the BlueZ proxy: {err}");
            return probe;
        }
    };
    match manager
        .call::<_, _, ManagedObjects>("GetManagedObjects", &())
        .await
    {
        Ok(objects) => {
            for (path, ifaces) in objects {
                if let Some(props) = ifaces.get(IFACE_ADAPTER) {
                    if let Some(adapter) = adapter_from(path.as_str(), props) {
                        probe
                            .adapters
                            .push((adapter.path, adapter.address, adapter.powered));
                    }
                }
                if let Some(props) = ifaces.get(IFACE_DEVICE) {
                    if let Some(phone) = phone_from(path.as_str(), props) {
                        probe.devices.push((
                            phone.address.clone(),
                            phone.display_name(),
                            phone.paired,
                            phone.connected,
                            phone.has_hfp(),
                            phone.has_uuid(PBAP_PSE_UUID),
                            is_phone_candidate(props),
                        ));
                    }
                }
            }
        }
        Err(err) => {
            let name = error_name(&err).unwrap_or_default();
            probe.note = format!("GetManagedObjects failed: {name}");
        }
    }
    probe
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::{OwnedValue, Value};

    fn owned(value: Value<'_>) -> OwnedValue {
        value.try_into().unwrap()
    }

    fn device(paired: bool, uuids: &[&str], icon: Option<&str>) -> PropMap {
        let mut props = PropMap::new();
        props.insert("Address".into(), owned(Value::from("aa:bb:cc:dd:ee:ff")));
        props.insert("Name".into(), owned(Value::from("Pixel")));
        props.insert("Paired".into(), owned(Value::from(paired)));
        props.insert("Trusted".into(), owned(Value::from(true)));
        props.insert("Connected".into(), owned(Value::from(false)));
        if !uuids.is_empty() {
            let list: Vec<Value> = uuids.iter().map(|u| Value::from(*u)).collect();
            props.insert("UUIDs".into(), owned(Value::from(list)));
        }
        if let Some(icon) = icon {
            props.insert("Icon".into(), owned(Value::from(icon)));
        }
        props
    }

    #[test]
    fn phones_are_recognised_by_their_voice_gateway_role() {
        assert!(is_phone_candidate(&device(
            true,
            &[HFP_AG_UUID],
            Some("phone")
        )));
        assert!(is_phone_candidate(&device(true, &[HSP_AG_UUID], None)));
        assert!(is_phone_candidate(&device(true, &[], Some("phone"))));
        // Not paired, or not a voice device.
        assert!(!is_phone_candidate(&device(
            false,
            &[HFP_AG_UUID],
            Some("phone")
        )));
        assert!(!is_phone_candidate(&device(true, &[], Some("audio-card"))));
        assert!(!is_phone_candidate(&device(
            true,
            &["0000110b-0000-1000-8000-00805f9b34fb"],
            Some("audio-card")
        )));
    }

    #[test]
    fn uuid_matching_is_case_insensitive() {
        let upper = HFP_AG_UUID.to_ascii_uppercase();
        assert!(is_phone_candidate(&device(true, &[&upper], None)));
    }

    #[test]
    fn phone_model_is_built_from_device_properties() {
        let props = device(true, &[HFP_AG_UUID, PBAP_PSE_UUID], Some("phone"));
        let phone = phone_from("/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF", &props).unwrap();
        assert_eq!(phone.address, "AA:BB:CC:DD:EE:FF");
        assert_eq!(phone.name.as_deref(), Some("Pixel"));
        assert!(phone.paired && phone.trusted && !phone.connected);
        assert!(phone.has_hfp());
        assert!(phone.has_pbap());
        assert_eq!(phone.display_name(), "Pixel");
        assert!(phone_from("/x", &PropMap::new()).is_none());
    }

    #[test]
    fn adapter_model_is_built_from_adapter_properties() {
        let mut props = PropMap::new();
        props.insert("Address".into(), owned(Value::from("00:11:22:33:44:55")));
        props.insert("Alias".into(), owned(Value::from("Laptop")));
        props.insert("Powered".into(), owned(Value::from(true)));
        let adapter = adapter_from("/org/bluez/hci0", &props).unwrap();
        assert_eq!(adapter.address, "00:11:22:33:44:55");
        assert_eq!(adapter.display_name(), "Laptop");
        assert!(adapter.powered);
        assert!(adapter_from("/org/bluez/hci0", &PropMap::new()).is_none());
    }
}
