//! OBEX PBAP client for BlueZ's `org.bluez.obex` service.
//!
//! The flow mirrors the BlueZ `PhonebookAccess1` API: create a session for
//! the phone with the `pbap` target, `Select` a phonebook, then `PullAll`,
//! `List`, `Search` or `GetSize`. Pulled data is written by obexd straight
//! into a file BlueCall owns in its private runtime directory, read once and
//! deleted again.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use futures_util::StreamExt;
use thiserror::Error;
use tracing::{debug, warn};
use zbus::proxy::{Builder as ProxyBuilder, CacheProperties, Proxy};
use zbus::zvariant::{OwnedObjectPath, Value};
use zbus::Connection;

use crate::bus::{str_prop, PropMap};

pub const SERVICE: &str = "org.bluez.obex";
pub const CLIENT_PATH: &str = "/org/bluez/obex";
pub const IFACE_CLIENT: &str = "org.bluez.obex.Client1";
pub const IFACE_SESSION: &str = "org.bluez.obex.Session1";
pub const IFACE_PHONEBOOK: &str = "org.bluez.obex.PhonebookAccess1";
pub const IFACE_TRANSFER: &str = "org.bluez.obex.Transfer1";
pub const IFACE_PROPERTIES: &str = "org.freedesktop.DBus.Properties";

/// Phonebook locations.
pub const LOCATION_INTERNAL: &str = "int";
/// Phonebooks.
pub const PHONEBOOK_CONTACTS: &str = "pb";
pub const PHONEBOOK_COMBINED: &str = "cch";
pub const PHONEBOOK_INCOMING: &str = "ich";
pub const PHONEBOOK_OUTGOING: &str = "och";
pub const PHONEBOOK_MISSED: &str = "mch";

const ERROR_PREFIX: &str = "org.bluez.obex.Error.";

/// Why a phonebook operation failed.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum PbapError {
    #[error("The phone's phonebook service is not available ({0}).")]
    Unavailable(String),
    #[error(
        "The phone did not allow access to its phonebook. On the phone, accept the Bluetooth \
         request for contacts and call history, or turn on \"Contact sharing\" for this \
         computer in its Bluetooth settings."
    )]
    Denied,
    #[error("This phone does not support {0}.")]
    Unsupported(String),
    #[error("{0}")]
    Other(String),
}

impl PbapError {
    /// True when the phone simply does not expose the requested feature.
    pub fn is_unsupported(&self) -> bool {
        matches!(self, PbapError::Unsupported(_))
    }

    fn from_dbus(name: &str, detail: Option<&str>, context: &str) -> Self {
        let short = name
            .strip_prefix(ERROR_PREFIX)
            .or_else(|| name.rsplit('.').next())
            .unwrap_or(name);
        match short {
            "Forbidden" | "NotAuthorized" | "Rejected" => PbapError::Denied,
            "NotSupported" | "NotImplemented" | "InvalidArguments" | "UnknownTransfer" => {
                PbapError::Unsupported(context.to_string())
            }
            "NotAvailable" | "ServiceUnknown" | "NameHasNoOwner" | "Disconnected"
            | "Spawn.ChildExited" => PbapError::Unavailable(context.to_string()),
            _ => PbapError::Other(match detail {
                Some(detail) if !detail.is_empty() => format!("{context}: {detail}"),
                _ => format!("{context} failed ({name})."),
            }),
        }
    }
}

/// Operations a session's `PhonebookAccess1` interface offers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Capabilities {
    pub phonebook_access: bool,
    pub select: bool,
    pub pull_all: bool,
    pub pull: bool,
    pub list: bool,
    pub search: bool,
    pub get_size: bool,
    pub list_filter_fields: bool,
    pub update_version: bool,
}

/// Extracts the PBAP capabilities from an introspection XML document.
pub fn capabilities_from_xml(xml: &str) -> Capabilities {
    let mut caps = Capabilities::default();
    let Some(start) = xml.find(&format!("interface name=\"{IFACE_PHONEBOOK}\"")) else {
        return caps;
    };
    let rest = &xml[start..];
    let end = rest.find("</interface>").unwrap_or(rest.len());
    let block = &rest[..end];
    caps.phonebook_access = true;
    for (name, slot) in [
        ("Select", &mut caps.select),
        ("PullAll", &mut caps.pull_all),
        ("Pull", &mut caps.pull),
        ("List", &mut caps.list),
        ("Search", &mut caps.search),
        ("GetSize", &mut caps.get_size),
        ("ListFilterFields", &mut caps.list_filter_fields),
        ("UpdateVersion", &mut caps.update_version),
    ] {
        *slot = block.contains(&format!("method name=\"{name}\""));
    }
    caps
}

/// Filters accepted by `PullAll`, `Pull`, `List` and `Search`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filters {
    /// `vcard21` or `vcard30`.
    pub format: Option<String>,
    /// `indexed`, `alphanumeric` or `phonetic`.
    pub order: Option<String>,
    pub max_list_count: Option<u16>,
    pub list_start_offset: Option<u16>,
    /// vCard fields to return, for example `FN`, `N`, `TEL`, `PHOTO`.
    pub fields: Vec<String>,
}

impl Filters {
    /// Contacts as vCard 3.0 with only the fields BlueCall displays.
    pub fn contacts() -> Self {
        Self {
            format: Some("vcard30".into()),
            order: Some("alphanumeric".into()),
            max_list_count: Some(u16::MAX),
            list_start_offset: Some(0),
            fields: ["FN", "N", "TEL", "PHOTO"]
                .iter()
                .map(|f| f.to_string())
                .collect(),
        }
    }

    /// The most conservative request, for phones that reject filters.
    pub fn minimal() -> Self {
        Self {
            format: Some("vcard21".into()),
            max_list_count: Some(u16::MAX),
            ..Self::default()
        }
    }

    /// Call history entries, newest first as the phone orders them.
    pub fn call_history() -> Self {
        Self {
            format: Some("vcard30".into()),
            order: Some("indexed".into()),
            max_list_count: Some(u16::MAX),
            list_start_offset: Some(0),
            fields: Vec::new(),
        }
    }

    fn to_dict(&self) -> HashMap<&'static str, Value<'static>> {
        let mut map = HashMap::new();
        if let Some(format) = &self.format {
            map.insert("Format", Value::from(format.clone()));
        }
        if let Some(order) = &self.order {
            map.insert("Order", Value::from(order.clone()));
        }
        if let Some(count) = self.max_list_count {
            map.insert("MaxListCount", Value::from(count));
        }
        if let Some(offset) = self.list_start_offset {
            map.insert("ListStartOffset", Value::from(offset));
        }
        if !self.fields.is_empty() {
            map.insert("Fields", Value::from(self.fields.clone()));
        }
        map
    }
}

async fn proxy_for<'a>(conn: &Connection, path: &str, iface: &'a str) -> zbus::Result<Proxy<'a>> {
    ProxyBuilder::<Proxy<'a>>::new(conn)
        .destination(SERVICE)?
        .path(path.to_string())?
        .interface(iface)?
        .cache_properties(CacheProperties::No)
        .build()
        .await
}

fn map_error(err: zbus::Error, context: &str) -> PbapError {
    match &err {
        zbus::Error::MethodError(name, detail, _) => {
            PbapError::from_dbus(name.as_str(), detail.as_deref(), context)
        }
        zbus::Error::FDO(inner) => {
            use zbus::DBusError;
            PbapError::from_dbus(inner.name().as_str(), inner.description(), context)
        }
        zbus::Error::InputOutput(_) => PbapError::Unavailable(context.to_string()),
        other => PbapError::Other(format!("{context}: {other}")),
    }
}

/// An open PBAP session with one phone.
pub struct PbapSession {
    conn: Connection,
    path: OwnedObjectPath,
    caps: Capabilities,
    temp_dir: PathBuf,
    transfer_counter: u32,
}

impl PbapSession {
    /// Opens a PBAP session with the phone at `destination`.
    pub async fn open(
        conn: &Connection,
        destination: &str,
        temp_dir: &Path,
    ) -> Result<Self, PbapError> {
        let client = proxy_for(conn, CLIENT_PATH, IFACE_CLIENT)
            .await
            .map_err(|e| map_error(e, "connecting to the phonebook service"))?;
        let mut args: HashMap<&str, Value<'static>> = HashMap::new();
        args.insert("Target", Value::from("pbap"));
        let path: OwnedObjectPath = client
            .call("CreateSession", &(destination, args))
            .await
            .map_err(|e| map_error(e, "opening the phonebook session"))?;

        // Discover what this obexd / phone combination actually offers.
        let caps = match proxy_for(conn, path.as_str(), IFACE_SESSION).await {
            Ok(proxy) => match proxy.introspect().await {
                Ok(xml) => capabilities_from_xml(&xml),
                Err(err) => {
                    warn!(%err, "cannot introspect the phonebook session");
                    Capabilities::default()
                }
            },
            Err(_) => Capabilities::default(),
        };
        if !caps.phonebook_access || !caps.select {
            let _ = client
                .call::<_, _, ()>("RemoveSession", &(path.clone(),))
                .await;
            return Err(PbapError::Unsupported(
                "the Bluetooth phonebook profile".to_string(),
            ));
        }
        debug!(?caps, session = %path, "PBAP session opened");
        Ok(Self {
            conn: conn.clone(),
            path,
            caps,
            temp_dir: temp_dir.to_path_buf(),
            transfer_counter: 0,
        })
    }

    pub fn capabilities(&self) -> Capabilities {
        self.caps
    }

    async fn phonebook(&self) -> Result<Proxy<'static>, PbapError> {
        proxy_for(&self.conn, self.path.as_str(), IFACE_PHONEBOOK)
            .await
            .map_err(|e| map_error(e, "accessing the phonebook"))
    }

    /// Selects a phonebook, for example `("int", "pb")`.
    pub async fn select(&self, location: &str, phonebook: &str) -> Result<(), PbapError> {
        let context = format!("selecting the {phonebook} phonebook");
        self.phonebook()
            .await?
            .call::<_, _, ()>("Select", &(location, phonebook))
            .await
            .map_err(|e| map_error(e, &context))
    }

    /// Number of entries in the selected phonebook.
    pub async fn get_size(&self) -> Result<u16, PbapError> {
        if !self.caps.get_size {
            return Err(PbapError::Unsupported("phonebook size queries".into()));
        }
        self.phonebook()
            .await?
            .call("GetSize", &())
            .await
            .map_err(|e| map_error(e, "reading the phonebook size"))
    }

    /// Lists `(handle, name)` pairs of the selected phonebook.
    pub async fn list(&self, filters: &Filters) -> Result<Vec<(String, String)>, PbapError> {
        if !self.caps.list {
            return Err(PbapError::Unsupported("listing phonebook entries".into()));
        }
        self.phonebook()
            .await?
            .call("List", &(filters.to_dict(),))
            .await
            .map_err(|e| map_error(e, "listing phonebook entries"))
    }

    /// Searches the selected phonebook by `name` or `number`.
    pub async fn search(
        &self,
        field: &str,
        value: &str,
        filters: &Filters,
    ) -> Result<Vec<(String, String)>, PbapError> {
        if !self.caps.search {
            return Err(PbapError::Unsupported("phonebook search".into()));
        }
        self.phonebook()
            .await?
            .call("Search", &(field, value, filters.to_dict()))
            .await
            .map_err(|e| map_error(e, "searching the phonebook"))
    }

    /// Downloads the whole selected phonebook as a vCard stream.
    pub async fn pull_all(&mut self, filters: &Filters) -> Result<Vec<u8>, PbapError> {
        if !self.caps.pull_all {
            return Err(PbapError::Unsupported("downloading the phonebook".into()));
        }
        let target = self.next_target("all");
        let (transfer, _props): (OwnedObjectPath, PropMap) = self
            .phonebook()
            .await?
            .call(
                "PullAll",
                &(target.to_string_lossy().as_ref(), filters.to_dict()),
            )
            .await
            .map_err(|e| map_error(e, "downloading the phonebook"))?;
        self.wait_for_transfer(transfer.as_str(), &target).await
    }

    /// Downloads a single vCard by handle (for example `12.vcf`).
    pub async fn pull(&mut self, vcard: &str, filters: &Filters) -> Result<Vec<u8>, PbapError> {
        if !self.caps.pull {
            return Err(PbapError::Unsupported("downloading single entries".into()));
        }
        let target = self.next_target("one");
        let (transfer, _props): (OwnedObjectPath, PropMap) = self
            .phonebook()
            .await?
            .call(
                "Pull",
                &(vcard, target.to_string_lossy().as_ref(), filters.to_dict()),
            )
            .await
            .map_err(|e| map_error(e, "downloading the entry"))?;
        self.wait_for_transfer(transfer.as_str(), &target).await
    }

    /// Ends the session; obexd tears down the Bluetooth PBAP connection.
    pub async fn close(self) {
        if let Ok(client) = proxy_for(&self.conn, CLIENT_PATH, IFACE_CLIENT).await {
            let _ = client
                .call::<_, _, ()>("RemoveSession", &(self.path.clone(),))
                .await;
        }
    }

    fn next_target(&mut self, kind: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        self.transfer_counter = self.transfer_counter.wrapping_add(1);
        self.temp_dir.join(format!(
            "bluecall-{kind}-{nanos}-{}.vcf",
            self.transfer_counter
        ))
    }

    /// Waits for an obexd transfer to finish and returns the file's bytes.
    async fn wait_for_transfer(&self, transfer: &str, target: &Path) -> Result<Vec<u8>, PbapError> {
        const TIMEOUT: Duration = Duration::from_secs(120);
        let signals = proxy_for(&self.conn, transfer, IFACE_PROPERTIES)
            .await
            .map_err(|e| map_error(e, "tracking the transfer"))?;
        let mut stream = signals
            .receive_all_signals()
            .await
            .map_err(|e| map_error(e, "tracking the transfer"))?;

        let read_status = || async {
            let proxy = proxy_for(&self.conn, transfer, IFACE_TRANSFER).await.ok()?;
            let props: PropMap = proxy.call("GetAll", &(IFACE_TRANSFER,)).await.ok()?;
            str_prop(&props, "Status")
        };
        let mut status = read_status().await.unwrap_or_else(|| "queued".to_string());
        let deadline = tokio::time::Instant::now() + TIMEOUT;
        loop {
            match status.as_str() {
                "complete" => break,
                "error" => {
                    let _ = std::fs::remove_file(target);
                    return Err(PbapError::Other(
                        "The phone refused or interrupted the transfer.".to_string(),
                    ));
                }
                _ => {}
            }
            tokio::select! {
                message = stream.next() => match message {
                    Some(message) => {
                        if let Ok((iface, changed, _)) = message.body().deserialize::<(String, PropMap, Vec<String>)>() {
                            if iface == IFACE_TRANSFER {
                                if let Some(value) = str_prop(&changed, "Status") {
                                    status = value;
                                }
                            }
                        }
                    }
                    None => {
                        // The connection or the transfer object is gone; a
                        // finished file is still valid.
                        if target.exists() {
                            break;
                        }
                        return Err(PbapError::Unavailable("the transfer".to_string()));
                    }
                },
                _ = tokio::time::sleep_until(deadline) => {
                    let _ = std::fs::remove_file(target);
                    return Err(PbapError::Other("The phonebook transfer timed out.".to_string()));
                }
            }
        }

        let data = std::fs::read(target).map_err(|err| {
            PbapError::Other(format!("cannot read the transferred phonebook data: {err}"))
        });
        // Contacts and call history never stay on disk.
        let _ = std::fs::remove_file(target);
        data
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = r#"<node>
 <interface name="org.bluez.obex.Session1">
  <method name="GetCapabilities"><arg name="capabilities" direction="out" type="s"/></method>
  <property name="Target" type="s" access="read"/>
 </interface>
 <interface name="org.bluez.obex.PhonebookAccess1">
  <method name="Select"><arg name="location" direction="in" type="s"/><arg name="phonebook" direction="in" type="s"/></method>
  <method name="PullAll"><arg name="targetfile" direction="in" type="s"/><arg name="filters" direction="in" type="a{sv}"/><arg name="transfer" direction="out" type="o"/><arg name="properties" direction="out" type="a{sv}"/></method>
  <method name="Pull"><arg name="vcard" direction="in" type="s"/></method>
  <method name="List"><arg name="vcard_listing" direction="out" type="a(ss)"/></method>
  <method name="Search"><arg name="field" direction="in" type="s"/></method>
  <method name="GetSize"><arg name="size" direction="out" type="q"/></method>
  <method name="ListFilterFields"><arg name="fields" direction="out" type="as"/></method>
 </interface>
 <interface name="org.freedesktop.DBus.Properties">
  <method name="Get"><arg name="interface_name" direction="in" type="s"/></method>
 </interface>
</node>"#;

    #[test]
    fn capabilities_are_discovered_from_introspection() {
        let caps = capabilities_from_xml(XML);
        assert!(caps.phonebook_access);
        assert!(caps.select && caps.pull_all && caps.pull && caps.list && caps.search);
        assert!(caps.get_size && caps.list_filter_fields);
        assert!(!caps.update_version);
    }

    #[test]
    fn sessions_without_phonebook_access_are_detected() {
        let caps = capabilities_from_xml(
            r#"<node><interface name="org.bluez.obex.Session1"><method name="GetCapabilities"/></interface></node>"#,
        );
        assert!(!caps.phonebook_access);
        assert!(!caps.select);
        assert!(capabilities_from_xml("").eq(&Capabilities::default()));
    }

    #[test]
    fn methods_of_other_interfaces_are_not_mistaken_for_pbap() {
        let xml = r#"<node>
 <interface name="org.bluez.obex.PhonebookAccess1"><method name="Select"/></interface>
 <interface name="org.bluez.obex.Transfer1"><method name="PullAll"/></interface>
</node>"#;
        let caps = capabilities_from_xml(xml);
        assert!(caps.select);
        assert!(!caps.pull_all);
    }

    #[test]
    fn errors_are_classified_for_the_ui() {
        assert_eq!(
            PbapError::from_dbus("org.bluez.obex.Error.Forbidden", None, "x"),
            PbapError::Denied
        );
        assert_eq!(
            PbapError::from_dbus("org.bluez.obex.Error.NotAuthorized", None, "x"),
            PbapError::Denied
        );
        assert!(
            PbapError::from_dbus("org.bluez.obex.Error.NotSupported", None, "the cch folder")
                .is_unsupported()
        );
        assert!(matches!(
            PbapError::from_dbus("org.freedesktop.DBus.Error.ServiceUnknown", None, "x"),
            PbapError::Unavailable(_)
        ));
        let other = PbapError::from_dbus("org.bluez.obex.Error.Failed", Some("busy"), "x");
        assert_eq!(other, PbapError::Other("x: busy".into()));
        assert!(PbapError::Denied.to_string().contains("Contact sharing"));
    }

    #[test]
    fn filters_serialise_to_the_documented_keys() {
        let dict = Filters::contacts().to_dict();
        assert_eq!(dict.get("Format"), Some(&Value::from("vcard30")));
        assert_eq!(dict.get("MaxListCount"), Some(&Value::from(u16::MAX)));
        assert_eq!(dict.get("ListStartOffset"), Some(&Value::from(0u16)));
        assert!(dict.contains_key("Fields"));
        let minimal = Filters::minimal().to_dict();
        assert_eq!(minimal.get("Format"), Some(&Value::from("vcard21")));
        assert!(!minimal.contains_key("Fields"));
        assert!(!minimal.contains_key("Order"));
    }
}
