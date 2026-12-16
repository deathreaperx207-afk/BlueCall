//! A mock of the parts of BlueZ (`org.bluez`) that BlueCall reads.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};
use zbus::Connection;

use crate::bus::{IfaceMap, ManagedObjects, PropMap};
use crate::core::model::{HFP_AG_UUID, PBAP_PSE_UUID};

pub const SERVICE: &str = "org.bluez";
pub const IFACE_ADAPTER: &str = "org.bluez.Adapter1";
pub const IFACE_DEVICE: &str = "org.bluez.Device1";

fn owned(value: Value<'_>) -> OwnedValue {
    value.try_into().expect("owned value")
}

fn object_path(path: &str) -> OwnedObjectPath {
    OwnedObjectPath::try_from(path.to_string()).expect("valid object path")
}

#[derive(Default)]
struct State {
    adapters: HashMap<String, PropMap>,
    devices: HashMap<String, PropMap>,
}

impl State {
    fn objects(&self) -> ManagedObjects {
        let mut objects = ManagedObjects::new();
        for (path, props) in self.adapters.iter().chain(self.devices.iter()) {
            let iface = if self.adapters.contains_key(path) {
                IFACE_ADAPTER
            } else {
                IFACE_DEVICE
            };
            let mut ifaces = IfaceMap::new();
            ifaces.insert(iface.to_string(), props.clone());
            objects.insert(object_path(path), ifaces);
        }
        objects
    }
}

/// Properties of a simulated Bluetooth device.
#[derive(Clone, Debug)]
pub struct DeviceData {
    pub address: String,
    pub name: Option<String>,
    pub icon: Option<String>,
    pub paired: bool,
    pub trusted: bool,
    pub connected: bool,
    pub uuids: Vec<String>,
}

impl DeviceData {
    /// A paired Android phone with HFP and PBAP.
    pub fn phone(address: &str) -> Self {
        Self {
            address: address.to_string(),
            name: Some("Pixel".to_string()),
            icon: Some("phone".to_string()),
            paired: true,
            trusted: true,
            connected: false,
            uuids: vec![HFP_AG_UUID.to_string(), PBAP_PSE_UUID.to_string()],
        }
    }

    /// A paired headset: not something BlueCall can call from.
    pub fn headset(address: &str) -> Self {
        Self {
            address: address.to_string(),
            name: Some("Headphones".to_string()),
            icon: Some("audio-card".to_string()),
            paired: true,
            trusted: true,
            connected: true,
            uuids: vec!["0000110b-0000-1000-8000-00805f9b34fb".to_string()],
        }
    }

    fn to_props(&self) -> PropMap {
        let mut props = PropMap::new();
        props.insert("Address".into(), owned(Value::from(self.address.as_str())));
        if let Some(name) = &self.name {
            props.insert("Name".into(), owned(Value::from(name.as_str())));
            props.insert("Alias".into(), owned(Value::from(name.as_str())));
        }
        if let Some(icon) = &self.icon {
            props.insert("Icon".into(), owned(Value::from(icon.as_str())));
        }
        props.insert("Paired".into(), owned(Value::from(self.paired)));
        props.insert("Trusted".into(), owned(Value::from(self.trusted)));
        props.insert("Connected".into(), owned(Value::from(self.connected)));
        if !self.uuids.is_empty() {
            // `UUIDs` is an array of strings (`as`), as in BlueZ.
            props.insert("UUIDs".into(), owned(Value::from(self.uuids.clone())));
        }
        props
    }
}

struct ManagerObject {
    state: Arc<Mutex<State>>,
}

#[zbus::interface(name = "org.freedesktop.DBus.ObjectManager")]
impl ManagerObject {
    fn get_managed_objects(&self) -> ManagedObjects {
        self.state.lock().unwrap().objects()
    }
}

struct AdapterObject {
    state: Arc<Mutex<State>>,
    path: String,
}

#[zbus::interface(name = "org.bluez.Adapter1")]
impl AdapterObject {
    #[zbus(property(emits_changed_signal = "false"), name = "Address")]
    fn address(&self) -> String {
        self.prop("Address")
    }

    #[zbus(property(emits_changed_signal = "false"), name = "Name")]
    fn name(&self) -> String {
        self.prop("Name")
    }

    #[zbus(property(emits_changed_signal = "false"), name = "Alias")]
    fn alias(&self) -> String {
        self.prop("Alias")
    }

    #[zbus(property(emits_changed_signal = "false"), name = "Powered")]
    fn powered(&self) -> bool {
        self.state
            .lock()
            .unwrap()
            .adapters
            .get(&self.path)
            .and_then(|p| p.get("Powered"))
            .and_then(|v| v.downcast_ref::<bool>().ok())
            .unwrap_or(false)
    }
}

impl AdapterObject {
    fn prop(&self, key: &str) -> String {
        self.state
            .lock()
            .unwrap()
            .adapters
            .get(&self.path)
            .and_then(|p| p.get(key).cloned())
            .and_then(|v| v.downcast_ref::<&str>().map(str::to_string).ok())
            .unwrap_or_default()
    }
}

struct DeviceObject {
    state: Arc<Mutex<State>>,
    path: String,
}

impl DeviceObject {
    fn with<T>(&self, f: impl FnOnce(&PropMap) -> T) -> Option<T> {
        let state = self.state.lock().unwrap();
        state.devices.get(&self.path).map(f)
    }

    fn string(&self, key: &str) -> String {
        self.with(|p| {
            p.get(key)
                .and_then(|v| v.downcast_ref::<&str>().map(str::to_string).ok())
                .unwrap_or_default()
        })
        .unwrap_or_default()
    }

    fn flag(&self, key: &str) -> bool {
        self.with(|p| {
            p.get(key)
                .and_then(|v| v.downcast_ref::<bool>().ok())
                .unwrap_or(false)
        })
        .unwrap_or(false)
    }
}

#[zbus::interface(name = "org.bluez.Device1")]
impl DeviceObject {
    #[zbus(property(emits_changed_signal = "false"), name = "Address")]
    fn address(&self) -> String {
        self.string("Address")
    }

    #[zbus(property(emits_changed_signal = "false"), name = "Name")]
    fn name(&self) -> String {
        self.string("Name")
    }

    #[zbus(property(emits_changed_signal = "false"), name = "Alias")]
    fn alias(&self) -> String {
        self.string("Alias")
    }

    #[zbus(property(emits_changed_signal = "false"), name = "Icon")]
    fn icon(&self) -> String {
        self.string("Icon")
    }

    #[zbus(property(emits_changed_signal = "false"), name = "Paired")]
    fn paired(&self) -> bool {
        self.flag("Paired")
    }

    #[zbus(property(emits_changed_signal = "false"), name = "Trusted")]
    fn trusted(&self) -> bool {
        self.flag("Trusted")
    }

    #[zbus(property(emits_changed_signal = "false"), name = "Connected")]
    fn connected(&self) -> bool {
        self.flag("Connected")
    }

    #[zbus(property(emits_changed_signal = "false"), name = "UUIDs")]
    fn uuids(&self) -> Vec<String> {
        self.with(crate::bus::str_vec_prop_of("UUIDs"))
            .unwrap_or_default()
    }
}

/// Handle to a running mock BlueZ service.
#[derive(Clone)]
pub struct MockBluez {
    conn: Connection,
    state: Arc<Mutex<State>>,
}

impl MockBluez {
    /// Starts the service on one end of a socket pair and returns a client
    /// connection for the other end.
    pub async fn start() -> zbus::Result<(Self, Connection)> {
        let (server_stream, client_stream) = std::os::unix::net::UnixStream::pair()?;
        server_stream.set_nonblocking(true)?;
        client_stream.set_nonblocking(true)?;
        let server_stream = tokio::net::UnixStream::from_std(server_stream)?;
        let client_stream = tokio::net::UnixStream::from_std(client_stream)?;
        let state = Arc::new(Mutex::new(State::default()));
        let server = zbus::connection::Builder::unix_stream(server_stream)
            .p2p()
            .server("0123456789abcdef0123456789abcdef")?
            .name(SERVICE)?
            .serve_at(
                "/",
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
        Ok((
            Self {
                conn: server?,
                state,
            },
            client?,
        ))
    }

    /// Starts the service on the real system bus, as a stand-in for BlueZ
    /// (development builds only).
    pub async fn start_on_system_bus() -> zbus::Result<Self> {
        let state = Arc::new(Mutex::new(State::default()));
        let server = zbus::connection::Builder::system()?
            .name(SERVICE)?
            .serve_at(
                "/",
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

    pub async fn add_adapter(&self, id: &str, address: &str) -> zbus::Result<String> {
        let path = format!("/org/bluez/{id}");
        let mut props = PropMap::new();
        props.insert("Address".into(), owned(Value::from(address)));
        props.insert("Name".into(), owned(Value::from(id)));
        props.insert("Alias".into(), owned(Value::from("Laptop")));
        props.insert("Powered".into(), owned(Value::from(true)));
        self.state
            .lock()
            .unwrap()
            .adapters
            .insert(path.clone(), props);
        self.conn
            .object_server()
            .at(
                path.clone(),
                AdapterObject {
                    state: self.state.clone(),
                    path: path.clone(),
                },
            )
            .await?;
        Ok(path)
    }

    pub async fn add_device(&self, adapter: &str, data: DeviceData) -> zbus::Result<String> {
        let path = format!("{adapter}/dev_{}", data.address.replace(':', "_"));
        self.state
            .lock()
            .unwrap()
            .devices
            .insert(path.clone(), data.to_props());
        self.conn
            .object_server()
            .at(
                path.clone(),
                DeviceObject {
                    state: self.state.clone(),
                    path: path.clone(),
                },
            )
            .await?;
        Ok(path)
    }

    /// Replaces a device's properties and emits `PropertiesChanged`.
    pub async fn set_device(&self, path: &str, data: DeviceData) -> zbus::Result<()> {
        let mut changed = PropMap::new();
        {
            let mut state = self.state.lock().unwrap();
            let Some(existing) = state.devices.get_mut(path) else {
                return Ok(());
            };
            for (key, value) in data.to_props() {
                if existing.get(&key) != Some(&value) {
                    changed.insert(key.clone(), value.clone());
                    existing.insert(key, value);
                }
            }
        }
        if !changed.is_empty() {
            self.conn
                .emit_signal(
                    None::<&str>,
                    path,
                    "org.freedesktop.DBus.Properties",
                    "PropertiesChanged",
                    &(IFACE_DEVICE.to_string(), changed, Vec::<String>::new()),
                )
                .await?;
        }
        Ok(())
    }

    pub async fn remove_device(&self, path: &str) -> zbus::Result<()> {
        self.state.lock().unwrap().devices.remove(path);
        self.conn
            .object_server()
            .remove::<DeviceObject, _>(path)
            .await?;
        Ok(())
    }

    /// Forgets a device without announcing it (for resync tests).
    pub fn forget_device(&self, path: &str) {
        self.state.lock().unwrap().devices.remove(path);
    }

    pub async fn remove_adapter(&self, path: &str) -> zbus::Result<()> {
        self.state.lock().unwrap().adapters.remove(path);
        self.conn
            .object_server()
            .remove::<AdapterObject, _>(path)
            .await?;
        Ok(())
    }

    pub async fn shutdown(&self) {
        let _ = self.conn.clone().close().await;
    }
}
