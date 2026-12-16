//! Development/CI-only telephony and PipeWire audio simulator.
//!
//! Implements the *server* side of:
//! * `org.pipewire.Telephony` (Manager, AudioGateway, Call objects, ObjectManager)
//! * `org.pipewire` (Device/Node globals with the `props` dict, including mute)
//!
//! so BlueCall's real client code paths can be exercised end-to-end on a real
//! D-Bus session without any hardware. **Never run against your real session
//! bus** — the binary guards against this; tests use a private bus.

use crate::telephony::{ManagedObjects, IF_AG, IF_CALL, IF_MANAGER};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use zbus::interface;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};
use zbus::Connection;

pub const SIM_MAC: &str = "40:9F:38:AA:BB:CC";

#[derive(Debug, Clone)]
pub struct SimCall {
    pub path: String,
    pub state: String,
    pub number: String,
    pub name: Option<String>,
}

#[derive(Default)]
pub struct SimState {
    pub calls: Vec<SimCall>,
    pub next_id: u32,
    /// Method calls performed by BlueCall on our call objects ("Answer:/c1" ...).
    pub method_log: Vec<String>,
    pub uplink_muted: bool,
}

#[derive(Clone)]
pub struct SimShared {
    pub state: Arc<Mutex<SimState>>,
}

impl Default for SimShared {
    fn default() -> Self {
        Self::new()
    }
}

impl SimShared {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(SimState::default())),
        }
    }

    pub fn with_state<T>(&self, f: impl FnOnce(&mut SimState) -> T) -> T {
        let mut guard = self.state.lock().expect("sim lock");
        f(&mut guard)
    }

    pub fn method_log(&self) -> Vec<String> {
        self.with_state(|s| s.method_log.clone())
    }
}

fn object_path_for_call(id: u32) -> ObjectPath<'static> {
    ObjectPath::try_from(format!("{}/Call/{id}", crate::TELEPHONY_PATH)).expect("valid path")
}

// ----- org.pipewire.Telephony.Manager ------------------------------------

pub struct SimManagerIface {
    #[allow(dead_code)]
    shared: SimShared,
}

#[interface(name = "org.pipewire.Telephony.Manager")]
impl SimManagerIface {
    #[zbus(property)]
    async fn supported_codecs(&self) -> Vec<String> {
        vec!["HFP 1.7".into(), "HSP 1.2".into()]
    }

    #[zbus(property)]
    async fn has_hfp(&self) -> bool {
        true
    }

    #[zbus(property)]
    async fn has_hsp(&self) -> bool {
        false
    }
}

// ----- org.pipewire.Telephony.Call ---------------------------------------

pub struct SimCallIface {
    shared: SimShared,
    pub path: String,
    tx: tokio::sync::mpsc::UnboundedSender<SimCmd>,
}

#[interface(name = "org.pipewire.Telephony.Call")]
impl SimCallIface {
    #[zbus(property)]
    async fn state(&self) -> String {
        self.shared.with_state(|s| {
            s.calls
                .iter()
                .find(|c| c.path == self.path)
                .map(|c| c.state.clone())
                .unwrap_or_else(|| "disconnected".into())
        })
    }

    #[zbus(property)]
    async fn line_identification(&self) -> String {
        self.shared.with_state(|s| {
            s.calls
                .iter()
                .find(|c| c.path == self.path)
                .map(|c| c.number.clone())
                .unwrap_or_default()
        })
    }

    #[zbus(property)]
    async fn name(&self) -> String {
        self.shared.with_state(|s| {
            s.calls
                .iter()
                .find(|c| c.path == self.path)
                .and_then(|c| c.name.clone())
                .unwrap_or_default()
        })
    }

    #[zbus(name = "Answer")]
    async fn answer(&self) {
        self.shared
            .with_state(|s| s.method_log.push(format!("Answer:{}", self.path)));
        let _ = self.tx.send(SimCmd::Answer {
            path: self.path.clone(),
        });
    }

    #[zbus(name = "Hangup")]
    async fn hangup(&self) {
        self.shared
            .with_state(|s| s.method_log.push(format!("Hangup:{}", self.path)));
        let _ = self.tx.send(SimCmd::Hangup {
            path: self.path.clone(),
        });
    }
}

#[derive(Debug)]
pub enum SimCmd {
    Answer { path: String },
    Hangup { path: String },
}

// ----- org.freedesktop.DBus.ObjectManager --------------------------------

pub struct SimObjectManager {
    shared: SimShared,
}

#[interface(name = "org.freedesktop.DBus.ObjectManager")]
impl SimObjectManager {
    async fn get_managed_objects(&self) -> ManagedObjects {
        let mut out: ManagedObjects = HashMap::new();
        // Manager object.
        let root: OwnedObjectPath = ObjectPath::try_from(crate::TELEPHONY_PATH)
            .expect("valid")
            .into();
        let mut ifaces = HashMap::new();
        let mut mgr_props = HashMap::new();
        mgr_props.insert("HasHfp".to_string(), ov(Value::new(true)));
        mgr_props.insert(
            "SupportedCodecs".to_string(),
            ov(Value::new(vec![
                "HFP 1.7".to_string(),
                "HSP 1.2".to_string(),
            ])),
        );
        ifaces.insert(IF_MANAGER.to_string(), mgr_props);
        out.insert(root, ifaces);

        // AudioGateway (one fake phone).
        let ag_path: OwnedObjectPath =
            ObjectPath::try_from(format!("{}/AudioGateway/0", crate::TELEPHONY_PATH))
                .expect("valid")
                .into();
        let mut ag_ifaces = HashMap::new();
        let mut ag_props = HashMap::new();
        ag_props.insert(
            "Device".to_string(),
            ov(Value::new(format!(
                "/org/bluez/hci0/dev_{}",
                SIM_MAC.replace(':', "_")
            ))),
        );
        ag_props.insert("Codec".to_string(), ov(Value::new("mSBC".to_string())));
        ag_ifaces.insert(IF_AG.to_string(), ag_props);
        out.insert(ag_path, ag_ifaces);

        // Calls.
        let calls = self.shared.with_state(|s| s.calls.clone());
        for call in calls {
            let path: OwnedObjectPath = ObjectPath::try_from(call.path.clone())
                .expect("valid")
                .into();
            let mut props = HashMap::new();
            props.insert("State".to_string(), ov(Value::new(call.state.clone())));
            props.insert(
                "LineIdentification".to_string(),
                ov(Value::new(call.number.clone())),
            );
            props.insert(
                "Name".to_string(),
                ov(Value::new(call.name.clone().unwrap_or_default())),
            );
            let mut ifaces = HashMap::new();
            ifaces.insert(IF_CALL.to_string(), props);
            out.insert(path, ifaces);
        }
        out
    }
}

// ----- the simulator driver ----------------------------------------------

pub struct TelephonySim {
    pub conn: Connection,
    pub shared: SimShared,
    tx: tokio::sync::mpsc::UnboundedSender<SimCmd>,
}

impl TelephonySim {
    /// Start the simulator on `conn` (use a private bus!).
    pub async fn start(conn: Connection, shared: SimShared) -> Self {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();

        {
            let os = conn.object_server();
            os.at(
                crate::TELEPHONY_PATH,
                SimManagerIface {
                    shared: shared.clone(),
                },
            )
            .await
            .expect("serve manager");
            os.at(
                crate::TELEPHONY_PATH,
                SimObjectManager {
                    shared: shared.clone(),
                },
            )
            .await
            .expect("serve object manager");
        }

        conn.request_name(crate::TELEPHONY_BUS)
            .await
            .expect("own telephony name");

        // Process Answer/Hangup commands: mutate state, emit PropertiesChanged.
        let cmd_shared = shared.clone();
        let cmd_conn = conn.clone();
        tokio::spawn(async move {
            while let Some(cmd) = rx.recv().await {
                match cmd {
                    SimCmd::Answer { path } => {
                        set_call_state(&cmd_conn, &cmd_shared, &path, "active").await;
                    }
                    SimCmd::Hangup { path } => {
                        set_call_state(&cmd_conn, &cmd_shared, &path, "disconnected").await;
                        // Remove shortly after, like a real AG.
                        let c2 = cmd_conn.clone();
                        let s2 = cmd_shared.clone();
                        tokio::spawn(async move {
                            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                            remove_call(&c2, &s2, &path).await;
                        });
                    }
                }
            }
        });

        Self { conn, shared, tx }
    }

    /// Emit a new incoming call. Returns the call object path.
    pub async fn incoming_call(&self, name: Option<&str>, number: &str) -> String {
        let path = self.shared.with_state(|s| {
            s.next_id += 1;
            let id = s.next_id;
            let p = object_path_for_call(id).to_string();
            s.calls.push(SimCall {
                path: p.clone(),
                state: "incoming".into(),
                number: number.to_string(),
                name: name.map(String::from),
            });
            p
        });

        let ifaces: HashMap<String, HashMap<String, Value<'static>>> = HashMap::from([(
            IF_CALL.to_string(),
            HashMap::from([
                ("State".to_string(), Value::new("incoming".to_string())),
                (
                    "LineIdentification".to_string(),
                    Value::new(number.to_string()),
                ),
                (
                    "Name".to_string(),
                    Value::new(name.unwrap_or("").to_string()),
                ),
            ]),
        )]);
        let os_path = ObjectPath::try_from(crate::TELEPHONY_PATH).expect("valid");
        let emit_res = self
            .conn
            .emit_signal(
                None::<&str>,
                os_path,
                "org.freedesktop.DBus.ObjectManager",
                "InterfacesAdded",
                &(
                    zbus::zvariant::ObjectPath::try_from(path.as_str()).expect("valid"),
                    ifaces,
                ),
            )
            .await;
        let _ = emit_res;
        path
    }

    /// Serve the call object (after InterfacesAdded so state queries work).
    pub async fn serve_call(&self, path: &str) {
        let os = self.conn.object_server();
        let iface = SimCallIface {
            shared: self.shared.clone(),
            path: path.to_string(),
            tx: self.tx.clone(),
        };
        os.at(path, iface).await.expect("serve call");
    }

    pub async fn set_state(&self, path: &str, state: &str) {
        set_call_state(&self.conn, &self.shared, path, state).await;
    }

    /// Simulate the telephony service going away and coming back.
    pub async fn restart_service(&self) -> zbus::Result<()> {
        self.conn.release_name(crate::TELEPHONY_BUS).await?;
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        self.conn.request_name(crate::TELEPHONY_BUS).await
    }
}

async fn set_call_state(conn: &Connection, shared: &SimShared, path: &str, state: &str) {
    shared.with_state(|s| {
        if let Some(c) = s.calls.iter_mut().find(|c| c.path == path) {
            c.state = state.to_string();
        }
    });
    let props: HashMap<String, Value<'static>> =
        HashMap::from([("State".to_string(), Value::new(state.to_string()))]);
    let opath = ObjectPath::try_from(path.to_string()).expect("valid");
    let emitted = conn
        .emit_signal(
            None::<&str>,
            opath,
            "org.freedesktop.DBus.Properties",
            "PropertiesChanged",
            &(IF_CALL, props, Vec::<String>::new()),
        )
        .await;
    log_debug!("sim: state={state} emit on {path}: {emitted:?}");
}

async fn remove_call(conn: &Connection, shared: &SimShared, path: &str) {
    let existed = shared.with_state(|s| {
        let before = s.calls.len();
        s.calls.retain(|c| c.path != path);
        before != s.calls.len()
    });
    if !existed {
        return;
    }
    let os = conn.object_server();
    let _ = os.remove::<SimCallIface, _>(path).await;
    let ifaces: Vec<String> = vec![IF_CALL.to_string()];
    let opath = ObjectPath::try_from(path.to_string()).expect("valid");
    let root = ObjectPath::try_from(crate::TELEPHONY_PATH).expect("valid");
    let _ = conn
        .emit_signal(
            None::<&str>,
            root,
            "org.freedesktop.DBus.ObjectManager",
            "InterfacesRemoved",
            &(opath, ifaces),
        )
        .await;
}

// ----- PipeWire audio simulator (for mute testing) ------------------------

pub const SIM_UPLINK_NODE: &str = "/org/pipewire/Node_101";
pub const SIM_DEVICE_PATH: &str = "/org/pipewire/Device_100";

/// Wrap an owned props map as a D-Bus variant value.
fn ov_map(props: HashMap<String, OwnedValue>) -> OwnedValue {
    let dict: HashMap<String, Value<'static>> = props
        .into_iter()
        .map(|(k, v)| (k, Value::from(crate::zvalue::owned_variant(&v))))
        .collect();
    crate::zvalue::owned_variant(&dict)
}

/// Convert an owned-static Value into OwnedValue (props maps in sim are owned).
fn ov(v: Value<'static>) -> OwnedValue {
    OwnedValue::try_from(v).expect("owned value")
}

/// Render sim props as a D-Bus variant value (a{sv}).
fn props_as_value(props: &HashMap<String, OwnedValue>) -> OwnedValue {
    let mut dict = HashMap::new();
    for (k, v) in props {
        dict.insert(k.clone(), Value::from(crate::zvalue::owned_variant(v)));
    }
    crate::zvalue::owned_variant(&dict)
}

/// Fresh owned copy of the props map (Value/OwnedValue are not Clone).
fn props_owned_snapshot(props: &HashMap<String, OwnedValue>) -> HashMap<String, OwnedValue> {
    props
        .iter()
        .map(|(k, v)| (k.clone(), crate::zvalue::owned_variant(v)))
        .collect()
}

fn node_props(muted: bool) -> HashMap<String, OwnedValue> {
    HashMap::from([
        (
            "node.name".to_string(),
            ov(Value::new("bluez_input.40_9F_38_AA_BB_CC.1".to_string())),
        ),
        (
            "media.class".to_string(),
            ov(Value::new("Audio/Source".to_string())),
        ),
        ("device.id".to_string(), ov(Value::new(100u32))),
        ("mute".to_string(), ov(Value::new(muted))),
    ])
}

fn device_props() -> HashMap<String, OwnedValue> {
    HashMap::from([
        (
            "device.name".to_string(),
            ov(Value::new("bluez_card.40_9F_38_AA_BB_CC".to_string())),
        ),
        (
            "device.alias".to_string(),
            ov(Value::new("Sim Phone".to_string())),
        ),
        (
            "device.address".to_string(),
            ov(Value::new(SIM_MAC.to_string())),
        ),
    ])
}

pub struct PipeWireSim {
    pub conn: Connection,
    pub shared: SimShared,
}

/// Node-creation placeholder (see PipeWireSim::start).
struct NodePlaceholder;

#[interface(name = "com.bluecall.sim.Placeholder")]
impl NodePlaceholder {
    async fn ping(&self) {}
}

/// ObjectManager for the simulated PipeWire graph (`/org/pipewire`).
pub struct SimPwObjectManager {
    shared: SimShared,
}

#[interface(name = "org.freedesktop.DBus.ObjectManager")]
impl SimPwObjectManager {
    async fn get_managed_objects(&self) -> ManagedObjects {
        let mut out: ManagedObjects = HashMap::new();
        let uplink_muted = self.shared.with_state(|s| s.uplink_muted);
        let mut node_ifaces = HashMap::new();
        node_ifaces.insert(
            "org.freedesktop.DBus.Properties".to_string(),
            HashMap::from([("props".to_string(), ov_map(node_props(uplink_muted)))]),
        );
        out.insert(
            ObjectPath::try_from(SIM_UPLINK_NODE).expect("valid").into(),
            node_ifaces,
        );
        let mut dev_ifaces = HashMap::new();
        dev_ifaces.insert(
            "org.freedesktop.DBus.Properties".to_string(),
            HashMap::from([("props".to_string(), ov_map(device_props()))]),
        );
        out.insert(
            ObjectPath::try_from(SIM_DEVICE_PATH).expect("valid").into(),
            dev_ifaces,
        );
        out
    }
}

/// A PipeWire global: exposes org.freedesktop.DBus.Properties with `props`.
pub struct SimPwObject {
    props: Mutex<HashMap<String, OwnedValue>>,
    path: String,
    is_node: bool,
    shared: SimShared,
    conn: Connection,
}

#[interface(name = "org.freedesktop.DBus.Properties")]
impl SimPwObject {
    async fn get(&self, _interface: String, property: String) -> OwnedValue {
        if property == "props" {
            let guard = self.props.lock().expect("sim props");
            return props_as_value(&guard);
        }
        crate::zvalue::owned_variant(&false)
    }

    async fn get_all(&self, _interface: String) -> HashMap<String, OwnedValue> {
        let guard = self.props.lock().expect("sim props");
        HashMap::from([("props".to_string(), props_as_value(&guard))])
    }

    async fn set(
        &self,
        _interface: String,
        property: String,
        value: Value<'_>,
    ) -> zbus::fdo::Result<()> {
        if property != "props" {
            return Err(zbus::fdo::Error::UnknownProperty(property));
        }
        let new_props = crate::zvalue::variant_props(&value);
        let Some(mute_val) = new_props
            .get("mute")
            .and_then(|v| crate::zvalue::as_bool(v))
        else {
            return Ok(()); // ignore other writes
        };
        let props_now = {
            let mut guard = self.props.lock().expect("sim props");
            guard.insert("mute".to_string(), ov(Value::new(mute_val)));
            props_owned_snapshot(&guard)
        };
        if self.is_node {
            self.shared.with_state(|s| s.uplink_muted = mute_val);
            // Emit PropertiesChanged with the new props dict.
            let opath = ObjectPath::try_from(self.path.clone()).expect("valid");
            let changed: HashMap<String, Value<'static>> =
                HashMap::from([("props".to_string(), Value::from(props_now))]);
            let _ = self
                .conn
                .emit_signal(
                    None::<&str>,
                    opath,
                    "org.freedesktop.DBus.Properties",
                    "PropertiesChanged",
                    &(
                        "org.freedesktop.DBus.Properties",
                        changed,
                        Vec::<String>::new(),
                    ),
                )
                .await;
        }
        Ok(())
    }
}

impl PipeWireSim {
    pub async fn start(conn: Connection, shared: SimShared) -> Self {
        let uplink_muted = shared.with_state(|s| s.uplink_muted);
        let node = SimPwObject {
            props: Mutex::new(node_props(uplink_muted)),
            path: SIM_UPLINK_NODE.to_string(),
            is_node: true,
            shared: shared.clone(),
            conn: conn.clone(),
        };
        let device = SimPwObject {
            props: Mutex::new(device_props()),
            path: SIM_DEVICE_PATH.to_string(),
            is_node: false,
            shared: shared.clone(),
            conn: conn.clone(),
        };
        {
            let os = conn.object_server();
            // zbus registers its own standard `org.freedesktop.DBus.Properties`
            // on every node it creates; PipeWire's object model puts `props` on
            // that very interface. Create the nodes, swap the built-in out and
            // serve our PipeWire-shaped implementation.
            // Any interface will do; this only forces node creation so the
            // built-in standard interfaces can be swapped out afterwards.
            let _ = os.at(SIM_UPLINK_NODE, NodePlaceholder).await;
            let _ = os.at(SIM_DEVICE_PATH, NodePlaceholder).await;
            let _ = os.remove::<zbus::fdo::Properties, _>(SIM_UPLINK_NODE).await;
            let _ = os.remove::<zbus::fdo::Properties, _>(SIM_DEVICE_PATH).await;
            let _ = os.at(SIM_UPLINK_NODE, node).await;
            let _ = os.at(SIM_DEVICE_PATH, device).await;
            os.at(
                "/org/pipewire",
                SimPwObjectManager {
                    shared: shared.clone(),
                },
            )
            .await
            .expect("serve pipewire object manager");
        }
        conn.request_name(crate::PW_BUS)
            .await
            .expect("own pipewire name");

        // Announce the graph so watchers resync.
        let ifaces: HashMap<String, HashMap<String, Value<'static>>> = HashMap::from([(
            "org.freedesktop.DBus.Properties".to_string(),
            HashMap::from([("props".to_string(), Value::from(node_props(uplink_muted)))]),
        )]);
        let root = ObjectPath::try_from("/org/pipewire").expect("valid");
        let _ = conn
            .emit_signal(
                None::<&str>,
                root.clone(),
                "org.freedesktop.DBus.ObjectManager",
                "InterfacesAdded",
                &(
                    ObjectPath::try_from(SIM_UPLINK_NODE).expect("valid"),
                    &ifaces,
                ),
            )
            .await;
        let _ = conn
            .emit_signal(
                None::<&str>,
                root,
                "org.freedesktop.DBus.ObjectManager",
                "InterfacesAdded",
                &(
                    ObjectPath::try_from(SIM_DEVICE_PATH).expect("valid"),
                    ifaces,
                ),
            )
            .await;

        Self { conn, shared }
    }

    /// Public helper for tests: read the current uplink mute state.
    pub fn uplink_muted(&self) -> bool {
        self.shared.with_state(|s| s.uplink_muted)
    }
}
