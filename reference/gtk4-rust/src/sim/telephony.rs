//! A mock of PipeWire's `org.pipewire.Telephony` service.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};
use zbus::{Connection, DBusError};

use crate::telephony::api::{
    IfaceMap, ManagedObjects, PropMap, IFACE_AUDIO_GATEWAY, IFACE_AUDIO_GATEWAY_TRANSPORT,
    IFACE_CALL, MANAGER_PATH, SERVICE,
};

/// Errors the mock can return, with PipeWire's error names.
#[derive(Debug, DBusError)]
#[zbus(prefix = "org.pipewire.Telephony.Error")]
pub enum MockError {
    Failed,
    NotSupported,
    InvalidFormat,
    InvalidState,
    InProgress,
}

/// Properties of a simulated call.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CallData {
    pub state: String,
    pub line_identification: String,
    pub name: String,
    pub incoming_line: String,
    pub multiparty: bool,
}

impl CallData {
    pub fn incoming(number: &str) -> Self {
        Self {
            state: "incoming".into(),
            line_identification: number.into(),
            ..Self::default()
        }
    }

    pub fn active(number: &str) -> Self {
        Self {
            state: "active".into(),
            line_identification: number.into(),
            ..Self::default()
        }
    }
}

#[derive(Clone, Debug)]
struct GatewayData {
    address: String,
    transport_state: String,
    codec: u8,
    reject_sco: bool,
    speaker_volume: u8,
    microphone_volume: u8,
    calls: HashMap<String, CallData>,
}

#[derive(Default)]
struct State {
    gateways: HashMap<String, GatewayData>,
    order: Vec<String>,
    log: Vec<String>,
    next_id: u32,
    fail_next: Option<MockError>,
}

impl State {
    fn record(&mut self, entry: String) {
        // The log is only read by tests; keep it bounded anyway.
        if self.log.len() < 10_000 {
            self.log.push(entry);
        }
    }

    fn gateway_interfaces(&self, path: &str) -> IfaceMap {
        let Some(gw) = self.gateways.get(path) else {
            return IfaceMap::new();
        };
        let mut ag = PropMap::new();
        ag.insert("Address".into(), owned(Value::from(gw.address.as_str())));
        ag.insert(
            "SpeakerVolume".into(),
            owned(Value::from(gw.speaker_volume)),
        );
        ag.insert(
            "MicrophoneVolume".into(),
            owned(Value::from(gw.microphone_volume)),
        );
        let mut transport = PropMap::new();
        transport.insert(
            "State".into(),
            owned(Value::from(gw.transport_state.as_str())),
        );
        transport.insert("Codec".into(), owned(Value::from(gw.codec)));
        transport.insert("RejectSCO".into(), owned(Value::from(gw.reject_sco)));
        let mut ifaces = IfaceMap::new();
        ifaces.insert(IFACE_AUDIO_GATEWAY.to_string(), ag);
        ifaces.insert(IFACE_AUDIO_GATEWAY_TRANSPORT.to_string(), transport);
        ifaces
    }

    fn call_interfaces(data: &CallData) -> IfaceMap {
        let mut call = PropMap::new();
        call.insert("State".into(), owned(Value::from(data.state.as_str())));
        call.insert(
            "LineIdentification".into(),
            owned(Value::from(data.line_identification.as_str())),
        );
        call.insert("Name".into(), owned(Value::from(data.name.as_str())));
        call.insert(
            "IncomingLine".into(),
            owned(Value::from(data.incoming_line.as_str())),
        );
        call.insert("Multiparty".into(), owned(Value::from(data.multiparty)));
        let mut ifaces = IfaceMap::new();
        ifaces.insert(IFACE_CALL.to_string(), call);
        ifaces
    }

    fn call_path(gateway: &str, id: u32) -> String {
        format!("{gateway}/call{id}")
    }

    fn gateway_of_call(&self, call: &str) -> Option<String> {
        self.gateways
            .keys()
            .find(|g| call.starts_with(g.as_str()) && call.len() > g.len())
            .cloned()
    }
}

fn owned(value: Value<'_>) -> OwnedValue {
    value.try_into().expect("owned value")
}

fn object_path(path: &str) -> OwnedObjectPath {
    OwnedObjectPath::try_from(path.to_string()).expect("valid object path")
}

// ---------------------------------------------------------------------------
// D-Bus objects
// ---------------------------------------------------------------------------

struct ManagerObject {
    state: Arc<Mutex<State>>,
}

#[zbus::interface(name = "org.freedesktop.DBus.ObjectManager")]
impl ManagerObject {
    fn get_managed_objects(&self) -> std::result::Result<ManagedObjects, MockError> {
        let state = self.state.lock().unwrap();
        let mut objects = ManagedObjects::new();
        for path in &state.order {
            objects.insert(object_path(path), state.gateway_interfaces(path));
        }
        Ok(objects)
    }
}

/// Shared behaviour of the three interfaces served on a gateway path.
struct GatewayObject {
    state: Arc<Mutex<State>>,
    path: String,
}

impl GatewayObject {
    fn log(&self, entry: String) -> std::result::Result<(), MockError> {
        let mut state = self.state.lock().unwrap();
        if let Some(err) = state.fail_next.take() {
            return Err(err);
        }
        state.record(entry);
        Ok(())
    }
}

/// `org.pipewire.Telephony.AudioGatewayTransport1`
struct GatewayTransportObject {
    state: Arc<Mutex<State>>,
    path: String,
}

/// `org.freedesktop.DBus.ObjectManager` (the gateway's calls)
struct GatewayObjectManager {
    state: Arc<Mutex<State>>,
    path: String,
}

#[zbus::interface(name = "org.pipewire.Telephony.AudioGateway1")]
impl GatewayObject {
    async fn dial(
        &self,
        #[zbus(connection)] conn: &Connection,
        number: String,
    ) -> std::result::Result<(), MockError> {
        self.log(format!("Dial {number}"))?;
        if number.is_empty() || number.chars().any(|c| !c.is_ascii_digit() && c != '+') {
            return Err(MockError::InvalidFormat);
        }
        let (path, _ifaces) = {
            let mut state = self.state.lock().unwrap();
            let id = state.next_id;
            state.next_id += 1;
            let path = State::call_path(&self.path, id);
            let data = CallData {
                state: "dialing".into(),
                line_identification: number,
                ..CallData::default()
            };
            let ifaces = State::call_interfaces(&data);
            state
                .gateways
                .get_mut(&self.path)
                .expect("gateway exists")
                .calls
                .insert(path.clone(), data);
            (path, ifaces)
        };
        conn.object_server()
            .at(
                path.clone(),
                CallObject {
                    state: self.state.clone(),
                    path: path.clone(),
                },
            )
            .await
            .map_err(|_| MockError::Failed)?;
        // The gateway's ObjectManager announces the new call automatically.
        Ok(())
    }

    async fn swap_calls(&self) -> std::result::Result<(), MockError> {
        self.log("SwapCalls".into())
    }

    async fn release_and_answer(&self) -> std::result::Result<(), MockError> {
        self.log("ReleaseAndAnswer".into())
    }

    async fn release_and_swap(&self) -> std::result::Result<(), MockError> {
        self.log("ReleaseAndSwap".into())
    }

    async fn hold_and_answer(&self) -> std::result::Result<(), MockError> {
        self.log("HoldAndAnswer".into())
    }

    async fn hangup_all(&self) -> std::result::Result<(), MockError> {
        self.log("HangupAll".into())
    }

    async fn create_multiparty(&self) -> std::result::Result<(), MockError> {
        self.log("CreateMultiparty".into())
    }

    async fn send_tones(&self, tones: String) -> std::result::Result<(), MockError> {
        self.log(format!("SendTones {tones}"))?;
        let state = self.state.lock().unwrap();
        let has_active = state
            .gateways
            .get(&self.path)
            .map(|g| g.calls.values().any(|c| c.state == "active"))
            .unwrap_or(false);
        if !has_active {
            return Err(MockError::InvalidState);
        }
        Ok(())
    }

    #[zbus(property(emits_changed_signal = "false"), name = "Address")]
    fn address(&self) -> String {
        self.state
            .lock()
            .unwrap()
            .gateways
            .get(&self.path)
            .map(|g| g.address.clone())
            .unwrap_or_default()
    }

    #[zbus(property(emits_changed_signal = "false"), name = "SpeakerVolume")]
    fn speaker_volume(&self) -> u8 {
        self.state
            .lock()
            .unwrap()
            .gateways
            .get(&self.path)
            .map(|g| g.speaker_volume)
            .unwrap_or(0)
    }

    #[zbus(property(emits_changed_signal = "false"), name = "MicrophoneVolume")]
    fn microphone_volume(&self) -> u8 {
        self.state
            .lock()
            .unwrap()
            .gateways
            .get(&self.path)
            .map(|g| g.microphone_volume)
            .unwrap_or(0)
    }
}

#[zbus::interface(name = "org.pipewire.Telephony.AudioGatewayTransport1")]
impl GatewayTransportObject {
    async fn activate(
        &self,
        #[zbus(connection)] conn: &Connection,
    ) -> std::result::Result<(), MockError> {
        {
            let mut state = self.state.lock().unwrap();
            if let Some(err) = state.fail_next.take() {
                return Err(err);
            }
            state.record("Activate".into());
        }
        let changed = {
            let mut state = self.state.lock().unwrap();
            let Some(gw) = state.gateways.get_mut(&self.path) else {
                return Err(MockError::InvalidState);
            };
            gw.transport_state = "active".into();
            let mut changed = PropMap::new();
            changed.insert("State".into(), owned(Value::from("active")));
            changed
        };
        conn.emit_signal(
            None::<&str>,
            self.path.as_str(),
            "org.freedesktop.DBus.Properties",
            "PropertiesChanged",
            &(
                IFACE_AUDIO_GATEWAY_TRANSPORT.to_string(),
                changed,
                Vec::<String>::new(),
            ),
        )
        .await
        .map_err(|_| MockError::Failed)?;
        Ok(())
    }

    #[zbus(property(emits_changed_signal = "false"), name = "State")]
    fn state(&self) -> String {
        self.state
            .lock()
            .unwrap()
            .gateways
            .get(&self.path)
            .map(|g| g.transport_state.clone())
            .unwrap_or_default()
    }

    #[zbus(property(emits_changed_signal = "false"), name = "Codec")]
    fn codec(&self) -> u8 {
        self.state
            .lock()
            .unwrap()
            .gateways
            .get(&self.path)
            .map(|g| g.codec)
            .unwrap_or(0)
    }

    #[zbus(property(emits_changed_signal = "false"), name = "RejectSCO")]
    fn reject_sco(&self) -> bool {
        self.state
            .lock()
            .unwrap()
            .gateways
            .get(&self.path)
            .map(|g| g.reject_sco)
            .unwrap_or(false)
    }

    #[zbus(property, name = "RejectSCO")]
    fn set_reject_sco(&self, #[zbus(connection)] conn: &Connection, value: bool) {
        let mut state = self.state.lock().unwrap();
        state.record(format!("Set RejectSCO {value}"));
        if let Some(gw) = state.gateways.get_mut(&self.path) {
            gw.reject_sco = value;
        }
        if value {
            // On a real system this setting alone leaves the audio link up:
            // PipeWire closes it when BlueCall cycles the profile of the
            // phone's Bluetooth card. The simulation has no such card, so the
            // release is emulated here to let the rest of the transfer run.
            let conn = conn.clone();
            let path = self.path.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(400)).await;
                let mut changed = PropMap::new();
                changed.insert("State".into(), owned(Value::from("idle")));
                let _ = conn
                    .emit_signal(
                        None::<&str>,
                        path.as_str(),
                        "org.freedesktop.DBus.Properties",
                        "PropertiesChanged",
                        &(
                            IFACE_AUDIO_GATEWAY_TRANSPORT.to_string(),
                            changed,
                            Vec::<String>::new(),
                        ),
                    )
                    .await;
            });
        }
    }
}

#[zbus::interface(name = "org.freedesktop.DBus.ObjectManager")]
impl GatewayObjectManager {
    fn get_managed_objects(&self) -> std::result::Result<ManagedObjects, MockError> {
        let state = self.state.lock().unwrap();
        let mut objects = ManagedObjects::new();
        if let Some(gw) = state.gateways.get(&self.path) {
            for (path, data) in &gw.calls {
                objects.insert(object_path(path), State::call_interfaces(data));
            }
        }
        Ok(objects)
    }
}

struct CallObject {
    state: Arc<Mutex<State>>,
    path: String,
}

#[zbus::interface(name = "org.pipewire.Telephony.Call1")]
impl CallObject {
    async fn answer(
        &self,
        #[zbus(connection)] conn: &Connection,
    ) -> std::result::Result<(), MockError> {
        self.log("Answer")?;
        let (gateway, changed) = {
            let mut state = self.state.lock().unwrap();
            let gateway = state
                .gateway_of_call(&self.path)
                .ok_or(MockError::InvalidState)?;
            let call = state
                .gateways
                .get_mut(&gateway)
                .and_then(|g| g.calls.get_mut(&self.path))
                .ok_or(MockError::InvalidState)?;
            if call.state != "incoming" {
                return Err(MockError::InvalidState);
            }
            call.state = "active".into();
            let mut changed = PropMap::new();
            changed.insert("State".into(), owned(Value::from("active")));
            (gateway, changed)
        };
        let _ = gateway;
        conn.emit_signal(
            None::<&str>,
            self.path.as_str(),
            "org.freedesktop.DBus.Properties",
            "PropertiesChanged",
            &(IFACE_CALL.to_string(), changed, Vec::<String>::new()),
        )
        .await
        .map_err(|_| MockError::Failed)?;
        Ok(())
    }

    async fn hangup(
        &self,
        #[zbus(connection)] conn: &Connection,
    ) -> std::result::Result<(), MockError> {
        self.log("Hangup")?;
        {
            let mut state = self.state.lock().unwrap();
            let gateway = state
                .gateway_of_call(&self.path)
                .ok_or(MockError::InvalidState)?;
            if let Some(gw) = state.gateways.get_mut(&gateway) {
                gw.calls.remove(&self.path);
            }
        }
        // Removing the object makes the gateway's ObjectManager announce it.
        let _ = conn
            .object_server()
            .remove::<CallObject, _>(self.path.as_str())
            .await;
        Ok(())
    }

    #[zbus(property(emits_changed_signal = "false"), name = "LineIdentification")]
    fn line_identification(&self) -> String {
        self.data().line_identification
    }

    #[zbus(property(emits_changed_signal = "false"), name = "IncomingLine")]
    fn incoming_line(&self) -> String {
        self.data().incoming_line
    }

    #[zbus(property(emits_changed_signal = "false"), name = "Name")]
    fn name(&self) -> String {
        self.data().name
    }

    #[zbus(property(emits_changed_signal = "false"), name = "Multiparty")]
    fn multiparty(&self) -> bool {
        self.data().multiparty
    }

    #[zbus(property(emits_changed_signal = "false"), name = "State")]
    fn state(&self) -> String {
        self.data().state
    }
}

impl CallObject {
    fn data(&self) -> CallData {
        let state = self.state.lock().unwrap();
        state
            .gateway_of_call(&self.path)
            .and_then(|g| state.gateways.get(&g))
            .and_then(|gw| gw.calls.get(&self.path))
            .cloned()
            .unwrap_or_default()
    }

    fn log(&self, entry: &str) -> std::result::Result<(), MockError> {
        let mut state = self.state.lock().unwrap();
        if let Some(err) = state.fail_next.take() {
            return Err(err);
        }
        state.record(format!("{entry} {}", self.path));
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Control surface used by tests and the development demo
// ---------------------------------------------------------------------------

/// Handle to a running mock telephony service.
#[derive(Clone)]
pub struct MockTelephony {
    conn: Connection,
    state: Arc<Mutex<State>>,
}

impl MockTelephony {
    /// Starts the service on one end of a socket pair and returns a client
    /// connection for the other end.
    pub async fn start() -> zbus::Result<(Self, Connection)> {
        let (server_stream, client_stream) = std::os::unix::net::UnixStream::pair()?;
        // Tokio only accepts sockets that are already non-blocking.
        server_stream.set_nonblocking(true)?;
        client_stream.set_nonblocking(true)?;
        let server_stream = tokio::net::UnixStream::from_std(server_stream)?;
        let client_stream = tokio::net::UnixStream::from_std(client_stream)?;
        let state = Arc::new(Mutex::new(State::default()));
        // The server waits for the client's authentication handshake, so both
        // ends must be built concurrently.
        let server = zbus::connection::Builder::unix_stream(server_stream)
            .p2p()
            .server("0123456789abcdef0123456789abcdef")?
            .name(SERVICE)?
            .serve_at(
                MANAGER_PATH,
                ManagerObject {
                    state: state.clone(),
                },
            )?
            .build();
        let client = zbus::connection::Builder::unix_stream(client_stream)
            .p2p()
            .unique_name(":1.1")?
            .build();
        let (server, client) = tokio::join!(server, client);
        let server = server?;
        let client = client?;
        Ok((
            Self {
                conn: server,
                state,
            },
            client,
        ))
    }

    /// Starts the service on the real session bus, as a stand-in for
    /// PipeWire's telephony plugin (development builds only).
    pub async fn start_on_session_bus() -> zbus::Result<Self> {
        let state = Arc::new(Mutex::new(State::default()));
        let server = zbus::connection::Builder::session()?
            .name(SERVICE)?
            .serve_at(
                MANAGER_PATH,
                ManagerObject {
                    state: state.clone(),
                },
            )?
            .build()
            .await?;
        Ok(Self {
            conn: server,
            state,
        })
    }

    /// Adds a connected phone and returns its gateway object path.
    pub async fn add_gateway(&self, address: &str) -> zbus::Result<String> {
        let path = {
            let mut state = self.state.lock().unwrap();
            let id = state.next_id;
            state.next_id += 1;
            let path = format!("{MANAGER_PATH}/ag{id}");
            state.gateways.insert(
                path.clone(),
                GatewayData {
                    address: address.to_string(),
                    transport_state: "idle".into(),
                    codec: 1,
                    reject_sco: false,
                    speaker_volume: 15,
                    microphone_volume: 15,
                    calls: HashMap::new(),
                },
            );
            state.order.push(path.clone());
            path
        };
        // zbus's object server emits `InterfacesAdded` on the manager's
        // ObjectManager for every interface served below it.
        self.serve_gateway(&path).await?;
        Ok(path)
    }

    pub async fn remove_gateway(&self, path: &str) -> zbus::Result<()> {
        let calls: Vec<String> = {
            let mut state = self.state.lock().unwrap();
            let calls = state
                .gateways
                .remove(path)
                .map(|g| g.calls.keys().cloned().collect())
                .unwrap_or_default();
            state.order.retain(|p| p != path);
            calls
        };
        for call in calls {
            let _ = self
                .conn
                .object_server()
                .remove::<CallObject, _>(call.as_str())
                .await;
        }
        self.unserve_gateway(path).await?;
        Ok(())
    }

    async fn serve_gateway(&self, path: &str) -> zbus::Result<()> {
        let server = self.conn.object_server();
        server
            .at(
                path.to_string(),
                GatewayObject {
                    state: self.state.clone(),
                    path: path.to_string(),
                },
            )
            .await?;
        server
            .at(
                path.to_string(),
                GatewayTransportObject {
                    state: self.state.clone(),
                    path: path.to_string(),
                },
            )
            .await?;
        server
            .at(
                path.to_string(),
                GatewayObjectManager {
                    state: self.state.clone(),
                    path: path.to_string(),
                },
            )
            .await?;
        Ok(())
    }

    async fn unserve_gateway(&self, path: &str) -> zbus::Result<()> {
        let server = self.conn.object_server();
        server.remove::<GatewayObjectManager, _>(path).await?;
        server.remove::<GatewayTransportObject, _>(path).await?;
        server.remove::<GatewayObject, _>(path).await?;
        Ok(())
    }

    /// Announces a new call on a gateway.
    pub async fn add_call(&self, gateway: &str, data: CallData) -> zbus::Result<String> {
        let path = {
            let mut state = self.state.lock().unwrap();
            let id = state.next_id;
            state.next_id += 1;
            let path = State::call_path(gateway, id);
            let ifaces = State::call_interfaces(&data);
            state
                .gateways
                .get_mut(gateway)
                .expect("gateway exists")
                .calls
                .insert(path.clone(), data);
            (path, ifaces)
        };
        let (path, _ifaces) = path;
        self.conn
            .object_server()
            .at(
                path.clone(),
                CallObject {
                    state: self.state.clone(),
                    path: path.clone(),
                },
            )
            .await?;
        Ok(path)
    }

    /// Replaces a call's properties and emits `PropertiesChanged`.
    pub async fn set_call(&self, path: &str, data: CallData) -> zbus::Result<()> {
        let changed = {
            let mut state = self.state.lock().unwrap();
            let gateway = state.gateway_of_call(path).expect("call exists");
            let call = state
                .gateways
                .get_mut(&gateway)
                .and_then(|g| g.calls.get_mut(path))
                .expect("call exists");
            let mut changed = PropMap::new();
            if call.state != data.state {
                changed.insert("State".into(), owned(Value::from(data.state.as_str())));
            }
            if call.line_identification != data.line_identification {
                changed.insert(
                    "LineIdentification".into(),
                    owned(Value::from(data.line_identification.as_str())),
                );
            }
            if call.name != data.name {
                changed.insert("Name".into(), owned(Value::from(data.name.as_str())));
            }
            if call.multiparty != data.multiparty {
                changed.insert("Multiparty".into(), owned(Value::from(data.multiparty)));
            }
            *call = data;
            changed
        };
        if !changed.is_empty() {
            self.conn
                .emit_signal(
                    None::<&str>,
                    path,
                    "org.freedesktop.DBus.Properties",
                    "PropertiesChanged",
                    &(IFACE_CALL.to_string(), changed, Vec::<String>::new()),
                )
                .await?;
        }
        Ok(())
    }

    pub async fn set_call_state(&self, path: &str, state: &str) -> zbus::Result<()> {
        let data = {
            let inner = self.state.lock().unwrap();
            let gateway = inner.gateway_of_call(path).expect("call exists");
            let mut data = inner.gateways[&gateway].calls[path].clone();
            data.state = state.to_string();
            data
        };
        self.set_call(path, data).await
    }

    pub async fn remove_call(&self, path: &str) -> zbus::Result<()> {
        {
            let mut state = self.state.lock().unwrap();
            let gateway = state.gateway_of_call(path).expect("call exists");
            if let Some(gw) = state.gateways.get_mut(&gateway) {
                gw.calls.remove(path);
            }
        }
        self.conn
            .object_server()
            .remove::<CallObject, _>(path)
            .await?;
        Ok(())
    }

    /// Drops a call from the model without announcing it, to exercise the
    /// `Refresh` resynchronisation path. The (now stale) object stays served.
    pub fn forget_call(&self, path: &str) {
        let mut state = self.state.lock().unwrap();
        if let Some(gateway) = state.gateway_of_call(path) {
            if let Some(gw) = state.gateways.get_mut(&gateway) {
                gw.calls.remove(path);
            }
        }
    }

    /// Changes the audio transport state and emits `PropertiesChanged`.
    pub async fn set_transport_state(&self, gateway: &str, state: &str) -> zbus::Result<()> {
        {
            let mut inner = self.state.lock().unwrap();
            if let Some(gw) = inner.gateways.get_mut(gateway) {
                gw.transport_state = state.to_string();
            }
        }
        let mut changed = PropMap::new();
        changed.insert("State".into(), owned(Value::from(state)));
        self.conn
            .emit_signal(
                None::<&str>,
                gateway,
                "org.freedesktop.DBus.Properties",
                "PropertiesChanged",
                &(
                    IFACE_AUDIO_GATEWAY_TRANSPORT.to_string(),
                    changed,
                    Vec::<String>::new(),
                ),
            )
            .await
    }

    /// Makes the next method call fail with `error`.
    pub fn fail_next(&self, error: MockError) {
        self.state.lock().unwrap().fail_next = Some(error);
    }

    /// Every method call the service received, in order.
    pub fn log(&self) -> Vec<String> {
        self.state.lock().unwrap().log.clone()
    }

    /// Object paths of the gateways currently registered.
    pub fn gateways(&self) -> Vec<String> {
        self.state.lock().unwrap().order.clone()
    }

    /// Object paths of a gateway's calls.
    pub fn calls_of(&self, gateway: &str) -> Vec<String> {
        self.state
            .lock()
            .unwrap()
            .gateways
            .get(gateway)
            .map(|g| g.calls.keys().cloned().collect())
            .unwrap_or_default()
    }

    pub fn call_state(&self, path: &str) -> Option<String> {
        let state = self.state.lock().unwrap();
        let gateway = state.gateway_of_call(path)?;
        state.gateways[&gateway]
            .calls
            .get(path)
            .map(|c| c.state.clone())
    }

    pub fn reject_sco(&self, gateway: &str) -> bool {
        self.state
            .lock()
            .unwrap()
            .gateways
            .get(gateway)
            .map(|g| g.reject_sco)
            .unwrap_or(false)
    }

    pub fn unique_name(&self) -> Option<String> {
        self.conn.unique_name().map(|n| n.to_string())
    }

    /// Closes the service's connection, as if PipeWire had exited.
    pub async fn shutdown(&self) {
        let _ = self.conn.clone().close().await;
    }
}
