//! Single-instance handling and the command-line remote control.
//!
//! The running instance owns a well-known name on the session bus and serves
//! a tiny interface. `bluecall --toggle-dialer` and friends are just clients
//! of it. Nothing here is reachable from outside the user's own session bus.

use std::time::Duration;

use zbus::fdo::{RequestNameFlags, RequestNameReply};
use zbus::Connection;

use crate::bus::{emit, EventSender};
use crate::core::event::{DialerTab, Event};

pub const APP_NAME: &str = "io.github.bluecall.BlueCall";
pub const CONTROL_PATH: &str = "/io/github/bluecall/BlueCall";
pub const CONTROL_INTERFACE: &str = "io.github.bluecall.BlueCall1";

/// What a second process can ask the running instance to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    ToggleDialer,
    ShowDialer { tab: Option<DialerTab> },
    ShowSettings,
    Quit,
}

/// Parses a tab name given on the command line.
pub fn parse_tab(name: &str) -> Option<DialerTab> {
    match name.trim().to_ascii_lowercase().as_str() {
        "keypad" | "dialpad" => Some(DialerTab::Keypad),
        "recents" | "recent" | "history" => Some(DialerTab::Recents),
        "contacts" | "contact" => Some(DialerTab::Contacts),
        "settings" => Some(DialerTab::Settings),
        _ => None,
    }
}

fn tab_name(tab: DialerTab) -> &'static str {
    match tab {
        DialerTab::Keypad => "keypad",
        DialerTab::Recents => "recents",
        DialerTab::Contacts => "contacts",
        DialerTab::Settings => "settings",
    }
}

struct Control {
    events: EventSender,
}

#[zbus::interface(name = "io.github.bluecall.BlueCall1")]
impl Control {
    /// Opens the dialer, or hides it when it is open.
    async fn toggle_dialer(&self) {
        emit(&self.events, Event::DialerToggleRequested);
    }

    /// Opens the dialer. An empty or unknown tab keeps the last one.
    async fn show_dialer(&self, tab: &str) {
        emit(
            &self.events,
            Event::DialerShown {
                tab: parse_tab(tab),
            },
        );
    }

    async fn show_settings(&self) {
        emit(
            &self.events,
            Event::DialerShown {
                tab: Some(DialerTab::Settings),
            },
        );
    }

    async fn quit(&self) {
        emit(&self.events, Event::QuitRequested);
    }

    #[zbus(property, name = "Version")]
    fn version(&self) -> &str {
        env!("CARGO_PKG_VERSION")
    }
}

/// Result of trying to become the running instance.
pub enum Instance {
    /// This process is the instance; keep the connection alive.
    Primary(Connection),
    /// Another BlueCall already runs in this session.
    AlreadyRunning,
    /// The session bus is not reachable; BlueCall runs without remote control.
    NoBus(String),
}

/// Claims the instance name and starts serving the control interface.
pub async fn acquire(events: EventSender) -> Instance {
    match zbus::connection::Builder::session() {
        Ok(builder) => acquire_on(builder, events).await,
        Err(err) => Instance::NoBus(err.to_string()),
    }
}

/// [`acquire`] on the bus that `builder` connects to.
pub async fn acquire_on(builder: zbus::connection::Builder<'_>, events: EventSender) -> Instance {
    let attempt = async {
        // The object is served before the name is requested, so the name
        // never points at a connection that cannot answer yet.
        let conn = builder
            .serve_at(CONTROL_PATH, Control { events })?
            .build()
            .await?;
        // Never queue for the name: a queued process would take itself for
        // the running instance while the real one keeps the name.
        let reply = conn
            .request_name_with_flags(APP_NAME, RequestNameFlags::DoNotQueue.into())
            .await;
        match reply {
            Ok(RequestNameReply::PrimaryOwner | RequestNameReply::AlreadyOwner) => Ok(Some(conn)),
            Ok(RequestNameReply::InQueue | RequestNameReply::Exists)
            | Err(zbus::Error::NameTaken) => Ok(None),
            Err(err) => Err(err),
        }
    };
    match tokio::time::timeout(Duration::from_secs(10), attempt).await {
        Ok(Ok(Some(conn))) => Instance::Primary(conn),
        Ok(Ok(None)) => Instance::AlreadyRunning,
        Ok(Err(err)) => Instance::NoBus(err.to_string()),
        Err(_) => Instance::NoBus("the session bus did not answer".to_string()),
    }
}

/// Why a request could not be delivered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SendError {
    NotRunning,
    Bus(String),
}

impl std::fmt::Display for SendError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SendError::NotRunning => f.write_str("BlueCall is not running"),
            SendError::Bus(err) => write!(f, "cannot reach BlueCall: {err}"),
        }
    }
}

/// Sends a request to the running instance. Never starts one.
pub async fn send(request: Request) -> Result<(), SendError> {
    let conn = crate::bus::connect_session(Duration::from_secs(5))
        .await
        .map_err(|err| SendError::Bus(err.to_string()))?;
    send_on(&conn, request).await
}

/// [`send`] over an existing connection.
pub async fn send_on(conn: &Connection, request: Request) -> Result<(), SendError> {
    let dbus = zbus::fdo::DBusProxy::new(conn)
        .await
        .map_err(|err| SendError::Bus(err.to_string()))?;
    let name = zbus::names::BusName::try_from(APP_NAME).expect("valid bus name");
    let running = dbus
        .name_has_owner(name)
        .await
        .map_err(|err| SendError::Bus(err.to_string()))?;
    if !running {
        return Err(SendError::NotRunning);
    }
    let result = match &request {
        Request::ToggleDialer => {
            conn.call_method(
                Some(APP_NAME),
                CONTROL_PATH,
                Some(CONTROL_INTERFACE),
                "ToggleDialer",
                &(),
            )
            .await
        }
        Request::ShowDialer { tab } => {
            let tab = tab.map(tab_name).unwrap_or("");
            conn.call_method(
                Some(APP_NAME),
                CONTROL_PATH,
                Some(CONTROL_INTERFACE),
                "ShowDialer",
                &(tab,),
            )
            .await
        }
        Request::ShowSettings => {
            conn.call_method(
                Some(APP_NAME),
                CONTROL_PATH,
                Some(CONTROL_INTERFACE),
                "ShowSettings",
                &(),
            )
            .await
        }
        Request::Quit => {
            conn.call_method(
                Some(APP_NAME),
                CONTROL_PATH,
                Some(CONTROL_INTERFACE),
                "Quit",
                &(),
            )
            .await
        }
    };
    result
        .map(|_| ())
        .map_err(|err| SendError::Bus(err.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_names_round_trip() {
        for tab in [
            DialerTab::Keypad,
            DialerTab::Recents,
            DialerTab::Contacts,
            DialerTab::Settings,
        ] {
            assert_eq!(parse_tab(tab_name(tab)), Some(tab));
        }
        assert_eq!(parse_tab(" Contacts "), Some(DialerTab::Contacts));
        assert_eq!(parse_tab(""), None);
        assert_eq!(parse_tab("messages"), None);
    }
}
