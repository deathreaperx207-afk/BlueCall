//! PipeWire Bluetooth telephony: gateway / call discovery, event-driven
//! monitoring and call control.
//!
//! The actor subscribes to signals *before* it enumerates objects, then keeps
//! a local copy of every object's properties so `PropertiesChanged` payloads
//! (which only carry the changed keys) can be turned into complete models.

pub mod api;

use std::collections::HashMap;
use std::time::Duration;

use futures_util::StreamExt;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tracing::{debug, warn};
use zbus::fdo::DBusProxy;
use zbus::proxy::{Builder as ProxyBuilder, CacheProperties, Proxy};
use zbus::zvariant::OwnedObjectPath;
use zbus::{Connection, Message};

use crate::bus::{emit, BusHandle, EventSender};
use crate::core::event::{CallOperation, Event, TelephonyCommand};
use crate::core::number::{is_valid_dial_number, is_valid_tones};
use crate::core::time::{Clock, Timestamp};
use api::{
    apply_changes, call_from, fdo_error_name, friendly_error, gateway_from, IfaceMap,
    ManagedObjects, PropMap, IFACE_AUDIO_GATEWAY, IFACE_AUDIO_GATEWAY_TRANSPORT, IFACE_CALL,
    IFACE_OBJECT_MANAGER, IFACE_PROPERTIES, MANAGER_PATH, SERVICE,
};

/// `org.pipewire.Telephony` as a bus name (a compile-time constant).
fn service_bus_name() -> zbus::names::BusName<'static> {
    zbus::names::BusName::try_from(SERVICE).expect("valid bus name")
}

/// What a `NameOwnerChanged` signal means for the service.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OwnerChange {
    Gained,
    Lost,
    Other,
    StreamEnded,
}

/// Waits for the next ownership change of the service. Peer-to-peer
/// connections have no bus driver to ask, so the future never completes there.
async fn next_owner_change(stream: &mut Option<zbus::fdo::NameOwnerChangedStream>) -> OwnerChange {
    match stream {
        Some(stream) => match stream.next().await {
            Some(change) => match change.args() {
                Ok(args) if args.new_owner().is_some() => OwnerChange::Gained,
                Ok(args) if args.new_owner().is_none() => OwnerChange::Lost,
                _ => OwnerChange::Other,
            },
            None => OwnerChange::StreamEnded,
        },
        None => std::future::pending().await,
    }
}

const NOTE_NOT_RUNNING: &str = "PipeWire's Bluetooth telephony service is not running.";
const NOTE_STOPPED: &str = "PipeWire's Bluetooth telephony service stopped.";
const NOTE_UNEXPECTED_API: &str =
    "PipeWire's telephony service does not provide the expected D-Bus API (PipeWire 1.4 or newer is required).";

/// Starts the telephony actor. Returns the sender for call-control commands.
pub fn spawn(
    bus: BusHandle,
    events: EventSender,
    clock: Clock,
) -> mpsc::UnboundedSender<TelephonyCommand> {
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
    let (refresh_tx, refresh_rx) = mpsc::unbounded_channel();
    let (transfer_tx, transfer_rx) = mpsc::unbounded_channel();

    tokio::spawn(monitor_loop(bus.clone(), events.clone(), clock, refresh_rx));
    tokio::spawn(command_loop(
        bus.clone(),
        events.clone(),
        cmd_rx,
        refresh_tx.clone(),
        transfer_tx,
    ));
    tokio::spawn(transfer_loop(bus, events, transfer_rx, refresh_tx));
    cmd_tx
}

// ---------------------------------------------------------------------------
// Monitoring
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
enum Tag {
    Gateway(String),
    Call(String),
}

struct Signal {
    tag: Tag,
    message: Message,
}

#[derive(Default)]
struct GatewayEntry {
    ag: PropMap,
    transport: Option<PropMap>,
    calls: HashMap<String, PropMap>,
}

#[derive(Default)]
struct MonitorState {
    gateways: HashMap<String, GatewayEntry>,
    /// Signal forwarding tasks per object path.
    tasks: HashMap<String, Vec<JoinHandle<()>>>,
}

enum Exit {
    BusLost,
    ServiceLost,
}

async fn monitor_loop(
    mut bus: BusHandle,
    events: EventSender,
    clock: Clock,
    mut refresh_rx: mpsc::UnboundedReceiver<()>,
) {
    loop {
        debug!("waiting for the session bus");
        let Some(conn) = bus.wait_ready().await else {
            return;
        };
        debug!(bus = conn.is_bus(), "monitoring the telephony service");
        match run_monitor(&conn, &events, &mut bus, &mut refresh_rx, clock).await {
            Exit::BusLost => {
                // Do not leave stale gateways and calls on screen while the
                // bus is down; wait for the supervisor to publish a new
                // connection.
                unavailable(&events, "The D-Bus connection was lost.");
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

/// A proxy for one object of the telephony service. The interface is part of
/// the method-call header, so it must match the method being called.
async fn proxy_for<'a>(conn: &Connection, path: &str, iface: &'a str) -> zbus::Result<Proxy<'a>> {
    ProxyBuilder::<Proxy<'a>>::new(conn)
        .destination(SERVICE)?
        .path(path.to_string())?
        .interface(iface)?
        .cache_properties(CacheProperties::No)
        .build()
        .await
}

/// Proxy used for signals and `Properties.GetAll` on any object.
async fn object_proxy(conn: &Connection, path: &str) -> zbus::Result<Proxy<'static>> {
    proxy_for(conn, path, IFACE_PROPERTIES).await
}

/// Proxy for `GetManagedObjects` (manager or gateway object).
async fn manager_proxy(conn: &Connection, path: &str) -> zbus::Result<Proxy<'static>> {
    proxy_for(conn, path, IFACE_OBJECT_MANAGER).await
}

fn spawn_forward(
    mut stream: zbus::proxy::SignalStream<'static>,
    tag: Tag,
    tx: mpsc::UnboundedSender<Signal>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        while let Some(message) = stream.next().await {
            if tx
                .send(Signal {
                    tag: tag.clone(),
                    message,
                })
                .is_err()
            {
                break;
            }
        }
    })
}

fn abort_tasks(state: &mut MonitorState, path: &str) {
    if let Some(tasks) = state.tasks.remove(path) {
        for task in tasks {
            task.abort();
        }
    }
}

fn emit_gateway(events: &EventSender, path: &str, entry: &GatewayEntry) {
    let mut ifaces = IfaceMap::new();
    ifaces.insert(IFACE_AUDIO_GATEWAY.to_string(), entry.ag.clone());
    if let Some(transport) = &entry.transport {
        ifaces.insert(IFACE_AUDIO_GATEWAY_TRANSPORT.to_string(), transport.clone());
    }
    if let Some(info) = gateway_from(path, &ifaces) {
        emit(events, Event::GatewayChanged(info));
    }
}

fn emit_call(events: &EventSender, path: &str, gateway: &str, props: &PropMap, now: Timestamp) {
    let mut ifaces = IfaceMap::new();
    ifaces.insert(IFACE_CALL.to_string(), props.clone());
    if let Some(info) = call_from(path, gateway, &ifaces, now) {
        emit(events, Event::CallChanged(info));
    }
}

async fn get_all(conn: &Connection, path: &str, iface: &str) -> Option<PropMap> {
    let proxy = object_proxy(conn, path).await.ok()?;
    proxy.call::<_, _, PropMap>("GetAll", &(iface,)).await.ok()
}

/// What the monitor needs to talk to the bus and to the rest of the app.
struct Links<'a> {
    conn: &'a Connection,
    events: &'a EventSender,
    sig_tx: &'a mpsc::UnboundedSender<Signal>,
}

async fn add_call(
    state: &mut MonitorState,
    links: &Links<'_>,
    gateway: &str,
    path: &str,
    props: PropMap,
    now: Timestamp,
) {
    let Links {
        conn,
        events,
        sig_tx,
    } = *links;
    let Some(entry) = state.gateways.get_mut(gateway) else {
        return;
    };
    // A repeated announcement only refreshes the properties we know.
    if let Some(existing) = entry.calls.get_mut(path) {
        if apply_changes(existing, props, &[]) {
            emit_call(events, path, gateway, existing, now);
        }
        return;
    }
    let mut props = props;
    let mut info_ifaces = IfaceMap::new();
    info_ifaces.insert(IFACE_CALL.to_string(), props.clone());
    let Some(info) = call_from(path, gateway, &info_ifaces, now) else {
        warn!(path, "ignoring call object without a valid state");
        return;
    };
    entry.calls.insert(path.to_string(), props.clone());
    emit(events, Event::CallAdded(info));

    // Subscribe first, then re-read: a change between the announcement and
    // our subscription would otherwise be lost.
    match object_proxy(conn, path).await {
        Ok(proxy) => match proxy.receive_all_signals().await {
            Ok(stream) => {
                let task = spawn_forward(stream, Tag::Call(path.to_string()), sig_tx.clone());
                state
                    .tasks
                    .entry(gateway.to_string())
                    .or_default()
                    .push(task);
            }
            Err(err) => warn!(%err, path, "cannot subscribe to call signals"),
        },
        Err(err) => warn!(%err, path, "cannot create call proxy"),
    }
    if let Some(fresh) = get_all(conn, path, IFACE_CALL).await {
        if !api::prop_maps_equal(&fresh, &props) {
            props = fresh;
            if let Some(entry) = state.gateways.get_mut(gateway) {
                entry.calls.insert(path.to_string(), props.clone());
            }
            emit_call(events, path, gateway, &props, now);
        }
    }
}

/// Adds a gateway, or merges freshly announced interfaces into a known one.
///
/// PipeWire announces a gateway with one `InterfacesAdded` signal carrying
/// every interface; zbus's own object server announces them one by one. Both
/// are handled by merging.
async fn add_gateway(
    state: &mut MonitorState,
    conn: &Connection,
    events: &EventSender,
    sig_tx: &mpsc::UnboundedSender<Signal>,
    path: &str,
    ifaces: &IfaceMap,
    now: Timestamp,
) {
    let Some(ag) = ifaces.get(IFACE_AUDIO_GATEWAY) else {
        return;
    };
    if let Some(entry) = state.gateways.get_mut(path) {
        let mut changed = apply_changes(&mut entry.ag, ag.clone(), &[]);
        if let Some(transport) = ifaces.get(IFACE_AUDIO_GATEWAY_TRANSPORT) {
            let target = entry.transport.get_or_insert_with(PropMap::new);
            changed |= apply_changes(target, transport.clone(), &[]);
        }
        if changed {
            emit_gateway(events, path, entry);
        }
        return;
    }
    let entry = GatewayEntry {
        ag: ag.clone(),
        transport: ifaces.get(IFACE_AUDIO_GATEWAY_TRANSPORT).cloned(),
        calls: HashMap::new(),
    };
    emit_gateway(events, path, &entry);
    state.gateways.insert(path.to_string(), entry);

    // `receive_all_signals` is scoped to the proxy's interface, so a gateway
    // needs one stream for its ObjectManager (call announcements) and one for
    // its Properties (state changes).
    let mut tasks = Vec::new();
    for proxy in [
        manager_proxy(conn, path).await,
        object_proxy(conn, path).await,
    ] {
        match proxy {
            Ok(proxy) => match proxy.receive_all_signals().await {
                Ok(stream) => {
                    tasks.push(spawn_forward(
                        stream,
                        Tag::Gateway(path.to_string()),
                        sig_tx.clone(),
                    ));
                }
                Err(err) => warn!(%err, path, "cannot subscribe to gateway signals"),
            },
            Err(err) => warn!(%err, path, "cannot create gateway proxy"),
        }
    }
    state.tasks.insert(path.to_string(), tasks);

    // Existing calls on this gateway.
    let calls = match manager_proxy(conn, path).await {
        Ok(proxy) => proxy
            .call::<_, _, ManagedObjects>("GetManagedObjects", &())
            .await
            .unwrap_or_default(),
        Err(_) => ManagedObjects::new(),
    };
    for (call_path, call_ifaces) in calls {
        if let Some(props) = call_ifaces.get(IFACE_CALL) {
            let links = Links {
                conn,
                events,
                sig_tx,
            };
            add_call(state, &links, path, call_path.as_str(), props.clone(), now).await;
        }
    }

    // Close the subscribe/enumerate race for the gateway's own properties.
    refresh_gateway_props(state, conn, events, path).await;
}

async fn refresh_gateway_props(
    state: &mut MonitorState,
    conn: &Connection,
    events: &EventSender,
    path: &str,
) {
    let Some(entry) = state.gateways.get_mut(path) else {
        return;
    };
    let mut changed = false;
    if let Some(ag) = get_all(conn, path, IFACE_AUDIO_GATEWAY).await {
        if !api::prop_maps_equal(&ag, &entry.ag) {
            entry.ag = ag;
            changed = true;
        }
    }
    if let Some(transport) = get_all(conn, path, IFACE_AUDIO_GATEWAY_TRANSPORT).await {
        if !entry
            .transport
            .as_ref()
            .is_some_and(|old| api::prop_maps_equal(old, &transport))
        {
            entry.transport = Some(transport);
            changed = true;
        }
    }
    if changed {
        emit_gateway(events, path, entry);
    }
}

fn remove_call(state: &mut MonitorState, events: &EventSender, gateway: &str, path: &str) {
    let Some(entry) = state.gateways.get_mut(gateway) else {
        return;
    };
    if entry.calls.remove(path).is_some() {
        if let Some(tasks) = state.tasks.get_mut(gateway) {
            // The call's forwarding task is the last one registered for the
            // gateway; abort every task that already finished or belongs to a
            // removed call by pruning dead handles.
            tasks.retain(|t| !t.is_finished());
        }
        emit(
            events,
            Event::CallRemoved {
                path: path.to_string(),
            },
        );
    }
}

fn remove_gateway(state: &mut MonitorState, events: &EventSender, path: &str) {
    if state.gateways.remove(path).is_some() {
        abort_tasks(state, path);
        emit(
            events,
            Event::GatewayRemoved {
                path: path.to_string(),
            },
        );
    }
}

/// Re-reads everything; used on `Refresh` and after a missed signal.
async fn resync(
    state: &mut MonitorState,
    conn: &Connection,
    events: &EventSender,
    sig_tx: &mpsc::UnboundedSender<Signal>,
    manager: &Proxy<'_>,
    now: Timestamp,
) {
    let objects: ManagedObjects = manager
        .call("GetManagedObjects", &())
        .await
        .unwrap_or_default();
    for (path, ifaces) in &objects {
        if ifaces.contains_key(IFACE_AUDIO_GATEWAY) && !state.gateways.contains_key(path.as_str()) {
            add_gateway(state, conn, events, sig_tx, path.as_str(), ifaces, now).await;
        }
    }
    let known: Vec<String> = state.gateways.keys().cloned().collect();
    for path in known {
        if !objects.contains_key(&OwnedObjectPath::try_from(path.clone()).unwrap_or_default()) {
            remove_gateway(state, events, &path);
        }
    }
    let gateways: Vec<String> = state.gateways.keys().cloned().collect();
    for gateway in gateways {
        let calls = match manager_proxy(conn, &gateway).await {
            Ok(proxy) => proxy
                .call::<_, _, ManagedObjects>("GetManagedObjects", &())
                .await
                .unwrap_or_default(),
            Err(_) => continue,
        };
        let existing: Vec<String> = state
            .gateways
            .get(&gateway)
            .map(|g| g.calls.keys().cloned().collect())
            .unwrap_or_default();
        for (call_path, call_ifaces) in &calls {
            if let Some(props) = call_ifaces.get(IFACE_CALL) {
                if !existing.iter().any(|p| p == call_path.as_str()) {
                    let links = Links {
                        conn,
                        events,
                        sig_tx,
                    };
                    add_call(
                        state,
                        &links,
                        &gateway,
                        call_path.as_str(),
                        props.clone(),
                        now,
                    )
                    .await;
                }
            }
        }
        for path in existing {
            if !calls.contains_key(&OwnedObjectPath::try_from(path.clone()).unwrap_or_default()) {
                remove_call(state, events, &gateway, &path);
            }
        }
        refresh_gateway_props(state, conn, events, &gateway).await;
    }
}

fn unavailable(events: &EventSender, note: &str) {
    emit(
        events,
        Event::TelephonyAvailability {
            available: false,
            api_ok: false,
            note: note.to_string(),
        },
    );
}

async fn run_monitor(
    conn: &Connection,
    events: &EventSender,
    bus: &mut BusHandle,
    refresh_rx: &mut mpsc::UnboundedReceiver<()>,
    clock: Clock,
) -> Exit {
    // Name ownership is a bus concept; a peer-to-peer connection (tests) is
    // simply "available" until it closes.
    let dbus = if conn.is_bus() {
        match DBusProxy::new(conn).await {
            Ok(dbus) => Some(dbus),
            Err(err) => {
                warn!(%err, "cannot reach the D-Bus driver");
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
                warn!(%err, "cannot watch the telephony service");
                return Exit::BusLost;
            }
        },
        None => None,
    };
    let (sig_tx, mut sig_rx) = mpsc::unbounded_channel::<Signal>();
    let mut state = MonitorState::default();
    let mut reported_unavailable = false;

    loop {
        // --- Is the service on the bus? ---------------------------------
        let has_owner = match &dbus {
            Some(dbus) => dbus
                .name_has_owner(service_bus_name())
                .await
                .unwrap_or(false),
            None => true,
        };
        if !has_owner {
            if !reported_unavailable {
                unavailable(events, NOTE_NOT_RUNNING);
                reported_unavailable = true;
            }
            tokio::select! {
                change = next_owner_change(&mut owner_stream) => match change {
                    OwnerChange::StreamEnded => return Exit::BusLost,
                    OwnerChange::Gained | OwnerChange::Lost | OwnerChange::Other => continue,
                },
                _ = bus.changed() => return Exit::BusLost,
                _ = refresh_rx.recv() => continue,
            }
        }

        // --- Does it speak the API we implement? ------------------------
        let manager = match manager_proxy(conn, MANAGER_PATH).await {
            Ok(proxy) => proxy,
            Err(err) => {
                warn!(%err, "cannot create the telephony manager proxy");
                return Exit::ServiceLost;
            }
        };

        let api_ok = match manager.introspect().await {
            Ok(xml) => xml.contains(IFACE_OBJECT_MANAGER),
            Err(err) => {
                debug!(%err, "introspection of the telephony manager failed");
                false
            }
        };
        debug!(api_ok, "telephony manager checked");
        if !api_ok {
            emit(
                events,
                Event::TelephonyAvailability {
                    available: true,
                    api_ok: false,
                    note: NOTE_UNEXPECTED_API.to_string(),
                },
            );
            if owner_stream.is_none() {
                // No bus driver to wait on: back off before retrying.
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            // Wait for the service to go away (or a refresh) before retrying.
            tokio::select! {
                change = next_owner_change(&mut owner_stream) => match change {
                    OwnerChange::Lost => {
                        unavailable(events, NOTE_STOPPED);
                        reported_unavailable = true;
                        continue;
                    }
                    OwnerChange::Gained | OwnerChange::Other => continue,
                    OwnerChange::StreamEnded => return Exit::BusLost,
                },
                _ = bus.changed() => return Exit::BusLost,
                _ = refresh_rx.recv() => continue,
            }
        }

        let mut manager_signals = match manager.receive_all_signals().await {
            Ok(stream) => stream,
            Err(err) => {
                warn!(%err, "cannot subscribe to telephony signals");
                return Exit::ServiceLost;
            }
        };

        // --- Enumerate (signals are already flowing) --------------------
        match manager
            .call::<_, _, ManagedObjects>("GetManagedObjects", &())
            .await
        {
            Ok(objects) => {
                emit(
                    events,
                    Event::TelephonyAvailability {
                        available: true,
                        api_ok: true,
                        note: String::new(),
                    },
                );
                for (path, ifaces) in &objects {
                    if ifaces.contains_key(IFACE_AUDIO_GATEWAY) {
                        add_gateway(
                            &mut state,
                            conn,
                            events,
                            &sig_tx,
                            path.as_str(),
                            ifaces,
                            clock.now(),
                        )
                        .await;
                    }
                }
            }
            Err(err) => {
                warn!(%err, "GetManagedObjects failed");
                emit(
                    events,
                    Event::TelephonyAvailability {
                        available: true,
                        api_ok: false,
                        note: NOTE_UNEXPECTED_API.to_string(),
                    },
                );
                tokio::time::sleep(Duration::from_secs(2)).await;
                continue;
            }
        }

        // --- Event loop ---------------------------------------------------
        debug!("entering the telephony event loop");
        loop {
            tokio::select! {
                biased;
                _ = bus.changed() => return Exit::BusLost,
                change = next_owner_change(&mut owner_stream) => match change {
                    OwnerChange::Lost => {
                        debug!("telephony service went away");
                        unavailable(events, NOTE_STOPPED);
                        reported_unavailable = true;
                        break;
                    }
                    OwnerChange::Gained | OwnerChange::Other => {}
                    OwnerChange::StreamEnded => return Exit::BusLost,
                },
                message = manager_signals.next() => match message {
                    Some(message) => {
                        let member = message.header().member().map(|m| m.as_str().to_string()).unwrap_or_default();
                        match member.as_str() {
                            "InterfacesAdded" => {
                                if let Ok((path, ifaces)) = message.body().deserialize::<(OwnedObjectPath, IfaceMap)>() {
                                    if ifaces.contains_key(IFACE_AUDIO_GATEWAY) {
                                        add_gateway(&mut state, conn, events, &sig_tx, path.as_str(), &ifaces, clock.now()).await;
                                    }
                                }
                            }
                            "InterfacesRemoved" => {
                                if let Ok((path, _)) = message.body().deserialize::<(OwnedObjectPath, Vec<String>)>() {
                                    remove_gateway(&mut state, events, path.as_str());
                                }
                            }
                            _ => {}
                        }
                    }
                    None => return Exit::BusLost,
                },
                signal = sig_rx.recv() => match signal {
                    Some(Signal { tag, message }) => {
                        let member = message.header().member().map(|m| m.as_str().to_string()).unwrap_or_default();
                        match (tag, member.as_str()) {
                            (Tag::Gateway(gateway), "InterfacesAdded") => {
                                if let Ok((path, ifaces)) = message.body().deserialize::<(OwnedObjectPath, IfaceMap)>() {
                                    if let Some(props) = ifaces.get(IFACE_CALL) {
                                        let links = Links { conn, events, sig_tx: &sig_tx };
                                        add_call(&mut state, &links, &gateway, path.as_str(), props.clone(), clock.now()).await;
                                    }
                                }
                            }
                            (Tag::Gateway(gateway), "InterfacesRemoved") => {
                                if let Ok((path, _)) = message.body().deserialize::<(OwnedObjectPath, Vec<String>)>() {
                                    remove_call(&mut state, events, &gateway, path.as_str());
                                }
                            }
                            (Tag::Gateway(gateway), "PropertiesChanged") => {
                                if let Ok((iface, changed, invalidated)) = message.body().deserialize::<(String, PropMap, Vec<String>)>() {
                                    if let Some(entry) = state.gateways.get_mut(&gateway) {
                                        let changed = if iface == IFACE_AUDIO_GATEWAY {
                                            apply_changes(&mut entry.ag, changed, &invalidated)
                                        } else if iface == IFACE_AUDIO_GATEWAY_TRANSPORT {
                                            let transport = entry.transport.get_or_insert_with(PropMap::new);
                                            apply_changes(transport, changed, &invalidated)
                                        } else {
                                            false
                                        };
                                        if changed {
                                            emit_gateway(events, &gateway, entry);
                                        }
                                    }
                                    if !invalidated.is_empty() {
                                        refresh_gateway_props(&mut state, conn, events, &gateway).await;
                                    }
                                }
                            }
                            (Tag::Call(path), "PropertiesChanged") => {
                                if let Ok((iface, changed, invalidated)) = message.body().deserialize::<(String, PropMap, Vec<String>)>() {
                                    if iface != IFACE_CALL {
                                        continue;
                                    }
                                    let gateway = state.gateways.iter().find(|(_, g)| g.calls.contains_key(&path)).map(|(k, _)| k.clone());
                                    let Some(gateway) = gateway else { continue };
                                    if let Some(entry) = state.gateways.get_mut(&gateway) {
                                        if let Some(props) = entry.calls.get_mut(&path) {
                                            if apply_changes(props, changed, &invalidated) {
                                                emit_call(events, &path, &gateway, props, clock.now());
                                            }
                                        }
                                    }
                                    if !invalidated.is_empty() {
                                        if let Some(fresh) = get_all(conn, &path, IFACE_CALL).await {
                                            if let Some(entry) = state.gateways.get_mut(&gateway) {
                                                entry.calls.insert(path.clone(), fresh.clone());
                                            }
                                            emit_call(events, &path, &gateway, &fresh, clock.now());
                                        }
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    None => return Exit::BusLost,
                },
                _ = refresh_rx.recv() => {
                    resync(&mut state, conn, events, &sig_tx, &manager, clock.now()).await;
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

async fn command_loop(
    bus: BusHandle,
    events: EventSender,
    mut rx: mpsc::UnboundedReceiver<TelephonyCommand>,
    refresh_tx: mpsc::UnboundedSender<()>,
    transfer_tx: mpsc::UnboundedSender<TelephonyCommand>,
) {
    while let Some(cmd) = rx.recv().await {
        match cmd {
            TelephonyCommand::Refresh => {
                let _ = refresh_tx.send(());
            }
            // Transfer steps must run strictly in order on one gateway.
            cmd @ (TelephonyCommand::SetRejectSco { .. }
            | TelephonyCommand::ActivateTransport { .. }) => {
                let _ = transfer_tx.send(cmd);
            }
            other => {
                let conn = bus.current();
                let events = events.clone();
                // Call actions never wait for an earlier one to finish.
                tokio::spawn(async move {
                    match conn {
                        Some(conn) => run_command(&conn, other, &events).await,
                        None => fail_unavailable(&events, &other),
                    }
                });
            }
        }
    }
}

async fn transfer_loop(
    bus: BusHandle,
    events: EventSender,
    mut rx: mpsc::UnboundedReceiver<TelephonyCommand>,
    refresh_tx: mpsc::UnboundedSender<()>,
) {
    while let Some(cmd) = rx.recv().await {
        // PipeWire stores a new `RejectSCO` value without announcing it (the
        // property only rides along with the next transport change), so it has
        // to be read back for the rest of the app to learn about it.
        let read_back = matches!(cmd, TelephonyCommand::SetRejectSco { .. });
        match bus.current() {
            Some(conn) => run_command(&conn, cmd, &events).await,
            None => fail_unavailable(&events, &cmd),
        }
        if read_back {
            let _ = refresh_tx.send(());
        }
    }
}

fn fail_unavailable(events: &EventSender, cmd: &TelephonyCommand) {
    let op = operation_of(cmd);
    emit(
        events,
        Event::CallOperationFailed {
            op,
            error: "PipeWire's telephony service is not available.".to_string(),
        },
    );
}

fn operation_of(cmd: &TelephonyCommand) -> CallOperation {
    match cmd {
        TelephonyCommand::Answer { .. } => CallOperation::Answer,
        TelephonyCommand::Hangup { .. } => CallOperation::Hangup,
        TelephonyCommand::HoldAndAnswer { .. } => CallOperation::HoldAndAnswer,
        TelephonyCommand::ReleaseAndAnswer { .. } => CallOperation::Answer,
        TelephonyCommand::HangupAll { .. } => CallOperation::Hangup,
        TelephonyCommand::Dial { .. } => CallOperation::Dial,
        TelephonyCommand::SendTones { .. } => CallOperation::SendTones,
        TelephonyCommand::SetRejectSco { .. } | TelephonyCommand::ActivateTransport { .. } => {
            CallOperation::Transfer
        }
        TelephonyCommand::Refresh => CallOperation::Answer,
    }
}

async fn method_proxy<'a>(
    conn: &Connection,
    path: &str,
    iface: &'a str,
) -> zbus::Result<Proxy<'a>> {
    proxy_for(conn, path, iface).await
}

async fn run_command(conn: &Connection, cmd: TelephonyCommand, events: &EventSender) {
    let op = operation_of(&cmd);
    let verb = match &cmd {
        TelephonyCommand::Answer { .. } | TelephonyCommand::ReleaseAndAnswer { .. } => {
            "answering the call"
        }
        TelephonyCommand::Hangup { .. } | TelephonyCommand::HangupAll { .. } => "hanging up",
        TelephonyCommand::HoldAndAnswer { .. } => "answering the waiting call",
        TelephonyCommand::Dial { .. } => "dialling",
        TelephonyCommand::SendTones { .. } => "sending tones",
        TelephonyCommand::SetRejectSco { .. } | TelephonyCommand::ActivateTransport { .. } => {
            "moving the call audio"
        }
        TelephonyCommand::Refresh => return,
    };

    let result: Result<(), String> = match &cmd {
        TelephonyCommand::Answer { path, .. } => call_no_args(conn, path, IFACE_CALL, "Answer")
            .await
            .map_err(|e| api::error_name(&e).unwrap_or_default()),
        TelephonyCommand::Hangup { path, .. } => call_no_args(conn, path, IFACE_CALL, "Hangup")
            .await
            .map_err(|e| api::error_name(&e).unwrap_or_default()),
        TelephonyCommand::HoldAndAnswer { gateway } => {
            call_no_args(conn, gateway, IFACE_AUDIO_GATEWAY, "HoldAndAnswer")
                .await
                .map_err(|e| api::error_name(&e).unwrap_or_default())
        }
        TelephonyCommand::ReleaseAndAnswer { gateway } => {
            call_no_args(conn, gateway, IFACE_AUDIO_GATEWAY, "ReleaseAndAnswer")
                .await
                .map_err(|e| api::error_name(&e).unwrap_or_default())
        }
        TelephonyCommand::HangupAll { gateway } => {
            call_no_args(conn, gateway, IFACE_AUDIO_GATEWAY, "HangupAll")
                .await
                .map_err(|e| api::error_name(&e).unwrap_or_default())
        }
        TelephonyCommand::Dial { gateway, number } => {
            if !is_valid_dial_number(number) {
                Err("InvalidFormat".to_string())
            } else {
                call(
                    conn,
                    gateway,
                    IFACE_AUDIO_GATEWAY,
                    "Dial",
                    &(number.as_str(),),
                )
                .await
                .map_err(|e| api::error_name(&e).unwrap_or_default())
            }
        }
        TelephonyCommand::SendTones { gateway, tones } => {
            if !is_valid_tones(tones) {
                Err("InvalidFormat".to_string())
            } else {
                call(
                    conn,
                    gateway,
                    IFACE_AUDIO_GATEWAY,
                    "SendTones",
                    &(tones.as_str(),),
                )
                .await
                .map_err(|e| api::error_name(&e).unwrap_or_default())
            }
        }
        TelephonyCommand::SetRejectSco { gateway, reject } => {
            match method_proxy(conn, gateway, IFACE_AUDIO_GATEWAY_TRANSPORT).await {
                Ok(proxy) => proxy
                    .set_property("RejectSCO", *reject)
                    .await
                    .map_err(|e| fdo_error_name(&e)),
                Err(err) => Err(api::error_name(&err).unwrap_or_default()),
            }
        }
        TelephonyCommand::ActivateTransport { gateway } => {
            call_no_args(conn, gateway, IFACE_AUDIO_GATEWAY_TRANSPORT, "Activate")
                .await
                .map_err(|e| api::error_name(&e).unwrap_or_default())
        }
        TelephonyCommand::Refresh => return,
    };

    match result {
        Ok(()) => {
            if let TelephonyCommand::Dial { gateway, number } = cmd {
                emit(
                    events,
                    Event::DialAccepted {
                        gateway,
                        number: number.clone(),
                    },
                );
            }
        }
        Err(name) => {
            let error = if name == "InvalidFormat" {
                format!("The phone rejected the request to {verb}.")
            } else {
                friendly_error(verb, Some(&name))
            };
            warn!(?cmd, %name, "telephony command failed");
            emit(events, Event::CallOperationFailed { op, error });
        }
    }
}

async fn call_no_args(
    conn: &Connection,
    path: &str,
    iface: &str,
    method: &str,
) -> zbus::Result<()> {
    let proxy = method_proxy(conn, path, iface).await?;
    proxy.call_method(method, &()).await?;
    Ok(())
}

async fn call<B>(
    conn: &Connection,
    path: &str,
    iface: &str,
    method: &str,
    body: &B,
) -> zbus::Result<()>
where
    B: serde::ser::Serialize + zbus::zvariant::DynamicType,
{
    let proxy = method_proxy(conn, path, iface).await?;
    proxy.call_method(method, body).await?;
    Ok(())
}

/// One-shot probe used by the diagnostic tool.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TelephonyProbe {
    pub service_present: bool,
    pub api_ok: bool,
    pub gateways: Vec<String>,
    pub calls: usize,
    pub note: String,
}

pub async fn probe(conn: &Connection) -> TelephonyProbe {
    let mut probe = TelephonyProbe::default();
    let Ok(dbus) = DBusProxy::new(conn).await else {
        probe.note = "cannot reach the D-Bus driver".into();
        return probe;
    };
    probe.service_present = dbus
        .name_has_owner(service_bus_name())
        .await
        .unwrap_or(false);
    if !probe.service_present {
        probe.note = NOTE_NOT_RUNNING.into();
        return probe;
    }
    let manager = match manager_proxy(conn, MANAGER_PATH).await {
        Ok(proxy) => proxy,
        Err(err) => {
            probe.note = format!("cannot create the manager proxy: {err}");
            return probe;
        }
    };
    probe.api_ok = manager
        .introspect()
        .await
        .map(|xml| xml.contains(IFACE_OBJECT_MANAGER))
        .unwrap_or(false);
    if !probe.api_ok {
        probe.note = NOTE_UNEXPECTED_API.into();
        return probe;
    }
    match manager
        .call::<_, _, ManagedObjects>("GetManagedObjects", &())
        .await
    {
        Ok(objects) => {
            for (path, ifaces) in objects {
                if ifaces.contains_key(IFACE_AUDIO_GATEWAY) {
                    probe.gateways.push(path.as_str().to_string());
                } else if ifaces.contains_key(IFACE_CALL) {
                    probe.calls += 1;
                }
            }
        }
        Err(err) => {
            probe.api_ok = false;
            probe.note = format!("GetManagedObjects failed: {err}");
        }
    }
    probe
}
