//! A mock of BlueZ's OBEX service (`org.bluez.obex`) with PBAP sessions.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};
use zbus::{Connection, DBusError};

use crate::bus::PropMap;
use crate::pbap::client::{CLIENT_PATH, IFACE_TRANSFER};

pub const SERVICE: &str = "org.bluez.obex";

/// Errors obexd can return.
#[derive(Debug, DBusError)]
#[zbus(prefix = "org.bluez.obex.Error")]
pub enum MockObexError {
    Failed,
    InvalidArguments,
    Forbidden,
    NotSupported,
    NotAuthorized,
    NotAvailable,
    InProgress,
    Rejected,
}

fn owned(value: Value<'_>) -> OwnedValue {
    value.try_into().expect("owned value")
}

fn object_path(path: &str) -> OwnedObjectPath {
    OwnedObjectPath::try_from(path.to_string()).expect("valid object path")
}

fn filter_string(filters: &HashMap<String, OwnedValue>, key: &str) -> Option<String> {
    filters
        .get(key)
        .and_then(|v| v.downcast_ref::<&str>().map(str::to_string).ok())
}

#[derive(Default)]
struct State {
    /// Folder (`pb`, `cch`, …) → vCard documents.
    phonebooks: HashMap<String, Vec<String>>,
    /// Folders the phone claims not to have.
    unsupported: HashSet<String>,
    /// The phone refuses phonebook access.
    denied: bool,
    /// `PullAll` fails with this error.
    pull_error: Option<MockObexError>,
    selected: Option<String>,
    sessions: HashSet<String>,
    log: Vec<String>,
    next_session: u32,
    next_transfer: u32,
}

impl State {
    fn record(&mut self, entry: String) {
        if self.log.len() < 10_000 {
            self.log.push(entry);
        }
    }
}

struct ClientObject {
    state: Arc<Mutex<State>>,
}

#[zbus::interface(name = "org.bluez.obex.Client1")]
impl ClientObject {
    async fn create_session(
        &self,
        #[zbus(connection)] conn: &Connection,
        destination: String,
        args: HashMap<String, OwnedValue>,
    ) -> std::result::Result<OwnedObjectPath, MockObexError> {
        let target = args
            .get("Target")
            .and_then(|v| v.downcast_ref::<&str>().map(str::to_string).ok())
            .unwrap_or_default();
        let path = {
            let mut state = self.state.lock().unwrap();
            state.record(format!("CreateSession {destination} {target}"));
            if state.denied {
                return Err(MockObexError::Forbidden);
            }
            if target != "pbap" {
                return Err(MockObexError::InvalidArguments);
            }
            let id = state.next_session;
            state.next_session += 1;
            let path = format!("{CLIENT_PATH}/client0/session{id}");
            state.sessions.insert(path.clone());
            state.selected = None;
            path
        };

        let server = conn.object_server();
        server
            .at(path.clone(), SessionObject { destination })
            .await
            .map_err(|_| MockObexError::Failed)?;
        server
            .at(
                path.clone(),
                PhonebookObject {
                    state: self.state.clone(),
                    path: path.clone(),
                },
            )
            .await
            .map_err(|_| MockObexError::Failed)?;
        Ok(object_path(&path))
    }

    async fn remove_session(
        &self,
        #[zbus(connection)] conn: &Connection,
        session: OwnedObjectPath,
    ) -> std::result::Result<(), MockObexError> {
        let path = session.as_str().to_string();
        {
            let mut state = self.state.lock().unwrap();
            state.record(format!("RemoveSession {path}"));
            if !state.sessions.remove(&path) {
                return Err(MockObexError::InvalidArguments);
            }
        }
        let server = conn.object_server();
        let _ = server.remove::<PhonebookObject, _>(path.as_str()).await;
        let _ = server.remove::<SessionObject, _>(path.as_str()).await;
        Ok(())
    }
}

struct SessionObject {
    destination: String,
}

#[zbus::interface(name = "org.bluez.obex.Session1")]
impl SessionObject {
    #[zbus(property(emits_changed_signal = "false"), name = "Destination")]
    fn destination(&self) -> String {
        self.destination.clone()
    }

    #[zbus(property(emits_changed_signal = "false"), name = "Target")]
    fn target(&self) -> String {
        "pbap".to_string()
    }

    #[zbus(property(emits_changed_signal = "false"), name = "Source")]
    fn source(&self) -> String {
        "00:11:22:33:44:55".to_string()
    }
}

struct PhonebookObject {
    state: Arc<Mutex<State>>,
    path: String,
}

impl PhonebookObject {
    fn selected(&self) -> std::result::Result<String, MockObexError> {
        self.state
            .lock()
            .unwrap()
            .selected
            .clone()
            .ok_or(MockObexError::InvalidArguments)
    }

    async fn transfer(
        &self,
        conn: &Connection,
        targetfile: String,
        data: Vec<u8>,
        log_entry: String,
    ) -> std::result::Result<(OwnedObjectPath, PropMap), MockObexError> {
        let (transfer_path, status) = {
            let mut state = self.state.lock().unwrap();
            state.record(log_entry);
            if let Some(err) = state.pull_error.take() {
                return Err(err);
            }
            let id = state.next_transfer;
            state.next_transfer += 1;
            (
                format!("{}/transfer{id}", self.path),
                Arc::new(Mutex::new("queued".to_string())),
            )
        };
        conn.object_server()
            .at(
                transfer_path.clone(),
                TransferObject {
                    status: status.clone(),
                    filename: targetfile.clone(),
                    size: data.len() as u64,
                },
            )
            .await
            .map_err(|_| MockObexError::Failed)?;

        // obexd performs the transfer after the method returns.
        let conn = conn.clone();
        let path = transfer_path.clone();
        let task_target = targetfile.clone();
        tokio::spawn(async move {
            let announce = |status: &str| {
                let conn = conn.clone();
                let path = path.clone();
                let status = status.to_string();
                async move {
                    let mut changed = PropMap::new();
                    changed.insert("Status".into(), owned(Value::from(status.as_str())));
                    let _ = conn
                        .emit_signal(
                            None::<&str>,
                            path.as_str(),
                            "org.freedesktop.DBus.Properties",
                            "PropertiesChanged",
                            &(IFACE_TRANSFER.to_string(), changed, Vec::<String>::new()),
                        )
                        .await;
                }
            };
            tokio::time::sleep(Duration::from_millis(15)).await;
            *status.lock().unwrap() = "active".to_string();
            announce("active").await;
            let _ = std::fs::write(&task_target, &data);
            tokio::time::sleep(Duration::from_millis(15)).await;
            *status.lock().unwrap() = "complete".to_string();
            announce("complete").await;
            tokio::time::sleep(Duration::from_millis(80)).await;
            let _ = conn
                .object_server()
                .remove::<TransferObject, _>(path.as_str())
                .await;
        });

        let mut props = PropMap::new();
        props.insert("Status".into(), owned(Value::from("queued")));
        props.insert("Filename".into(), owned(Value::from(targetfile.as_str())));
        Ok((object_path(&transfer_path), props))
    }
}

#[zbus::interface(name = "org.bluez.obex.PhonebookAccess1")]
impl PhonebookObject {
    async fn select(
        &self,
        location: String,
        phonebook: String,
    ) -> std::result::Result<(), MockObexError> {
        let mut state = self.state.lock().unwrap();
        state.record(format!("Select {location} {phonebook}"));
        if state.unsupported.contains(&phonebook) {
            return Err(MockObexError::NotSupported);
        }
        if !state.phonebooks.contains_key(&phonebook) {
            return Err(MockObexError::InvalidArguments);
        }
        state.selected = Some(phonebook);
        Ok(())
    }

    async fn pull_all(
        &self,
        #[zbus(connection)] conn: &Connection,
        targetfile: String,
        filters: HashMap<String, OwnedValue>,
    ) -> std::result::Result<(OwnedObjectPath, PropMap), MockObexError> {
        let folder = self.selected()?;
        let data = {
            let state = self.state.lock().unwrap();
            if state.denied {
                return Err(MockObexError::Forbidden);
            }
            if let Some(format) = filter_string(&filters, "Format") {
                if format != "vcard21" && format != "vcard30" {
                    return Err(MockObexError::InvalidArguments);
                }
            }
            state
                .phonebooks
                .get(&folder)
                .cloned()
                .unwrap_or_default()
                .join("")
                .into_bytes()
        };
        let entry = format!("PullAll {folder} {filters:?}");
        self.transfer(conn, targetfile, data, entry).await
    }

    async fn pull(
        &self,
        #[zbus(connection)] conn: &Connection,
        vcard: String,
        targetfile: String,
        _filters: HashMap<String, OwnedValue>,
    ) -> std::result::Result<(OwnedObjectPath, PropMap), MockObexError> {
        let folder = self.selected()?;
        let index: usize = vcard
            .trim_end_matches(".vcf")
            .parse()
            .map_err(|_| MockObexError::InvalidArguments)?;
        let data = {
            let state = self.state.lock().unwrap();
            if state.denied {
                return Err(MockObexError::Forbidden);
            }
            state
                .phonebooks
                .get(&folder)
                .and_then(|cards| cards.get(index))
                .cloned()
                .ok_or(MockObexError::InvalidArguments)?
                .into_bytes()
        };
        let entry = format!("Pull {folder} {vcard}");
        self.transfer(conn, targetfile, data, entry).await
    }

    async fn list(
        &self,
        filters: HashMap<String, OwnedValue>,
    ) -> std::result::Result<Vec<(String, String)>, MockObexError> {
        let folder = self.selected()?;
        let mut state = self.state.lock().unwrap();
        state.record(format!("List {folder} {filters:?}"));
        let listing = state
            .phonebooks
            .get(&folder)
            .map(|cards| {
                cards
                    .iter()
                    .enumerate()
                    .map(|(i, card)| {
                        let name = card
                            .lines()
                            .find(|l| l.starts_with("FN:") || l.starts_with("N:"))
                            .map(|l| {
                                l.split_once(':')
                                    .map(|(_, v)| v.to_string())
                                    .unwrap_or_default()
                            })
                            .unwrap_or_default();
                        (format!("{i}.vcf"), name)
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(listing)
    }

    async fn search(
        &self,
        field: String,
        value: String,
        _filters: HashMap<String, OwnedValue>,
    ) -> std::result::Result<Vec<(String, String)>, MockObexError> {
        let folder = self.selected()?;
        let mut state = self.state.lock().unwrap();
        state.record(format!("Search {folder} {field} {value}"));
        let _ = &field;
        let needle = value.to_lowercase();
        Ok(state
            .phonebooks
            .get(&folder)
            .map(|cards| {
                cards
                    .iter()
                    .enumerate()
                    .filter(|(_, card)| card.to_lowercase().contains(&needle))
                    .map(|(i, _)| (format!("{i}.vcf"), String::new()))
                    .collect()
            })
            .unwrap_or_default())
    }

    async fn get_size(&self) -> std::result::Result<u16, MockObexError> {
        let folder = self.selected()?;
        let mut state = self.state.lock().unwrap();
        state.record(format!("GetSize {folder}"));
        Ok(state
            .phonebooks
            .get(&folder)
            .map(|cards| cards.len() as u16)
            .unwrap_or(0))
    }

    async fn list_filter_fields(&self) -> std::result::Result<Vec<String>, MockObexError> {
        Ok(["VERSION", "FN", "N", "TEL", "PHOTO", "ADR", "EMAIL"]
            .iter()
            .map(|f| f.to_string())
            .collect())
    }
}

struct TransferObject {
    status: Arc<Mutex<String>>,
    filename: String,
    size: u64,
}

#[zbus::interface(name = "org.bluez.obex.Transfer1")]
impl TransferObject {
    #[zbus(property(emits_changed_signal = "false"), name = "Status")]
    fn status(&self) -> String {
        self.status.lock().unwrap().clone()
    }

    #[zbus(property(emits_changed_signal = "false"), name = "Name")]
    fn name(&self) -> String {
        "phonebook.vcf".to_string()
    }

    #[zbus(property(emits_changed_signal = "false"), name = "Filename")]
    fn filename(&self) -> String {
        self.filename.clone()
    }

    #[zbus(property(emits_changed_signal = "false"), name = "Size")]
    fn size(&self) -> u64 {
        self.size
    }

    #[zbus(property(emits_changed_signal = "false"), name = "Transferred")]
    fn transferred(&self) -> u64 {
        if self.status.lock().unwrap().as_str() == "complete" {
            self.size
        } else {
            0
        }
    }
}

/// Handle to a running mock OBEX service.
#[derive(Clone)]
pub struct MockObex {
    conn: Connection,
    state: Arc<Mutex<State>>,
}

impl MockObex {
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
                CLIENT_PATH,
                ClientObject {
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

    /// Starts the service on the real session bus, as a stand-in for obexd
    /// (development builds only).
    pub async fn start_on_session_bus() -> zbus::Result<Self> {
        let state = Arc::new(Mutex::new(State::default()));
        let server = zbus::connection::Builder::session()?
            .name(SERVICE)?
            .serve_at(
                CLIENT_PATH,
                ClientObject {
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

    /// Sets the vCards a phonebook folder contains.
    pub fn set_phonebook(&self, folder: &str, vcards: Vec<String>) {
        self.state
            .lock()
            .unwrap()
            .phonebooks
            .insert(folder.to_string(), vcards);
    }

    /// Marks folders as not exposed by the phone.
    pub fn set_unsupported(&self, folders: &[&str]) {
        let mut state = self.state.lock().unwrap();
        state.unsupported = folders.iter().map(|f| f.to_string()).collect();
    }

    /// Makes the phone refuse access, as when the user declines the prompt.
    pub fn set_denied(&self, denied: bool) {
        self.state.lock().unwrap().denied = denied;
    }

    /// Makes the next `PullAll` fail with `error`.
    pub fn fail_next_pull(&self, error: MockObexError) {
        self.state.lock().unwrap().pull_error = Some(error);
    }

    /// Every method call the service received, in order.
    pub fn log(&self) -> Vec<String> {
        self.state.lock().unwrap().log.clone()
    }

    pub async fn shutdown(&self) {
        let _ = self.conn.clone().close().await;
    }
}
