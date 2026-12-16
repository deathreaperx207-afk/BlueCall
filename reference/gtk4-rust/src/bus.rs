//! Supervised D-Bus connections.
//!
//! A [`BusHandle`] is a cheap, cloneable view of a bus connection that is
//! re-established automatically with exponential backoff. Service actors wait
//! on the handle, so a `dbus-daemon` restart or a crashed service never leaves
//! them holding a dead connection.

use std::time::Duration;

use tokio::sync::watch;
use zbus::Connection;

use crate::core::backoff::Backoff;
use crate::core::event::Event;

/// Which bus a handle refers to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BusKind {
    Session,
    System,
}

/// How long a D-Bus method call may take before it is abandoned.
pub const METHOD_TIMEOUT: Duration = Duration::from_secs(20);

/// A live view of a (possibly reconnecting) bus connection.
#[derive(Clone)]
pub struct BusHandle {
    kind: BusKind,
    rx: watch::Receiver<Option<Connection>>,
}

impl BusHandle {
    /// A handle that never changes; used for tests and private connections.
    pub fn fixed(kind: BusKind, connection: Connection) -> Self {
        let (tx, rx) = watch::channel(Some(connection));
        // Keep the sender alive so `changed()` never reports closure.
        std::mem::forget(tx);
        Self { kind, rx }
    }

    /// A handle whose connection is published by the caller. Used by tools and
    /// tests that provide their own connection lifecycle.
    pub fn manual(kind: BusKind) -> (Self, watch::Sender<Option<Connection>>) {
        let (tx, rx) = watch::channel(None);
        (Self { kind, rx }, tx)
    }

    pub fn kind(&self) -> BusKind {
        self.kind
    }

    /// The current connection, if the bus is up.
    pub fn current(&self) -> Option<Connection> {
        self.rx.borrow().clone()
    }

    /// Waits until the bus is connected and returns the connection.
    pub async fn wait_ready(&mut self) -> Option<Connection> {
        loop {
            // `borrow_and_update` marks the value as seen, so a later
            // `changed()` only reports genuinely new connections.
            if let Some(conn) = self.rx.borrow_and_update().clone() {
                return Some(conn);
            }
            if self.rx.changed().await.is_err() {
                return None;
            }
        }
    }

    /// Waits for the next change of the connection.
    ///
    /// The outer `None` means the supervisor is gone and nothing will ever be
    /// published again; `Some(None)` means the bus is currently down and
    /// `Some(Some(_))` carries the new connection. Keeping the two apart
    /// matters: an actor that treated "bus down" as "supervisor gone" would
    /// stop for good the first time D-Bus restarts.
    pub async fn changed(&mut self) -> Option<Option<Connection>> {
        if self.rx.changed().await.is_err() {
            return None;
        }
        Some(self.rx.borrow_and_update().clone())
    }
}

/// Starts a supervisor task that keeps one bus connected.
///
/// Must be called from within a Tokio runtime.
pub fn supervise(kind: BusKind) -> BusHandle {
    let (tx, rx) = watch::channel(None);
    tokio::spawn(async move {
        let mut backoff = Backoff::new(Duration::from_millis(500), Duration::from_secs(30));
        // An outage is reported once, not on every retry.
        let mut reported = false;
        loop {
            let result = match kind {
                BusKind::Session => connect_session(METHOD_TIMEOUT).await,
                BusKind::System => connect_system(METHOD_TIMEOUT).await,
            };
            match result {
                Ok(conn) => {
                    backoff.reset();
                    reported = false;
                    tracing::info!(?kind, "connected to D-Bus");
                    if tx.send(Some(conn.clone())).is_err() {
                        return;
                    }
                    conn.closed().await;
                    tracing::warn!(?kind, "D-Bus connection closed");
                }
                Err(err) if reported => {
                    tracing::debug!(?kind, %err, "D-Bus is still not available");
                }
                Err(err) => {
                    reported = true;
                    tracing::warn!(?kind, %err, "D-Bus is not available; retrying quietly");
                }
            }
            if tx.send(None).is_err() {
                return;
            }
            tokio::time::sleep(backoff.next_delay()).await;
        }
    });
    BusHandle { kind, rx }
}

pub async fn connect_session(timeout: Duration) -> zbus::Result<Connection> {
    zbus::connection::Builder::session()?
        .method_timeout(timeout)
        .build()
        .await
}

pub async fn connect_system(timeout: Duration) -> zbus::Result<Connection> {
    zbus::connection::Builder::system()?
        .method_timeout(timeout)
        .build()
        .await
}

/// A D-Bus property dictionary (`a{sv}`).
pub type PropMap = std::collections::HashMap<String, zbus::zvariant::OwnedValue>;

/// Reads a string property, accepting both borrowed and owned variants.
pub fn str_prop(map: &PropMap, key: &str) -> Option<String> {
    let value = map.get(key)?;
    value
        .downcast_ref::<&str>()
        .ok()
        .map(str::to_string)
        .or_else(|| value.downcast_ref::<String>().ok())
}

/// Reads a byte property.
pub fn u8_prop(map: &PropMap, key: &str) -> Option<u8> {
    map.get(key)?.downcast_ref::<u8>().ok()
}

/// Reads a boolean property.
pub fn bool_prop(map: &PropMap, key: &str) -> Option<bool> {
    map.get(key)?.downcast_ref::<bool>().ok()
}

/// Reads a string-array property (`as`).
pub fn str_vec_prop(map: &PropMap, key: &str) -> Vec<String> {
    let Some(array) = map
        .get(key)
        .and_then(|v| v.downcast_ref::<zbus::zvariant::Array>().ok())
    else {
        return Vec::new();
    };
    array
        .inner()
        .iter()
        .filter_map(|v| {
            v.downcast_ref::<&str>()
                .ok()
                .map(str::to_string)
                .or_else(|| v.downcast_ref::<String>().ok())
        })
        .collect()
}

/// Interface name → properties, as returned for one object.
pub type IfaceMap = std::collections::HashMap<String, PropMap>;
/// Object path → interfaces, the `GetManagedObjects` reply.
pub type ManagedObjects = std::collections::HashMap<zbus::zvariant::OwnedObjectPath, IfaceMap>;

/// Compares two D-Bus values logically.
///
/// zvariant can represent the same data in more than one way (a value
/// wrapped in `Value::Value`, borrowed versus owned strings, an array typed
/// `av` versus `as`), so raw `==` is not a reliable "did this change?" test.
pub fn values_equal(a: &zbus::zvariant::Value<'_>, b: &zbus::zvariant::Value<'_>) -> bool {
    use zbus::zvariant::Value;
    match (a, b) {
        (Value::Value(inner), _) => values_equal(inner, b),
        (_, Value::Value(inner)) => values_equal(a, inner),
        (Value::Array(x), Value::Array(y)) => {
            x.inner().len() == y.inner().len()
                && x.inner()
                    .iter()
                    .zip(y.inner().iter())
                    .all(|(i, j)| values_equal(i, j))
        }
        (Value::Str(x), Value::Str(y)) => x.as_str() == y.as_str(),
        (x, y) => x == y,
    }
}

/// Logical equality of two property dictionaries.
pub fn prop_maps_equal(a: &PropMap, b: &PropMap) -> bool {
    a.len() == b.len()
        && a.iter()
            .all(|(key, value)| b.get(key).is_some_and(|other| values_equal(value, other)))
}

/// Applies a `PropertiesChanged` payload to a cached property map and reports
/// whether anything actually changed.
pub fn apply_changes(target: &mut PropMap, changed: PropMap, invalidated: &[String]) -> bool {
    let mut touched = false;
    for (key, value) in changed {
        if !target
            .get(&key)
            .is_some_and(|old| values_equal(old, &value))
        {
            touched = true;
        }
        target.insert(key, value);
    }
    for key in invalidated {
        if target.remove(key).is_some() {
            touched = true;
        }
    }
    touched
}

/// Reads a string-array property (`as`) from a property map.
pub fn str_vec_prop_of(key: &str) -> impl Fn(&PropMap) -> Vec<String> + '_ {
    move |map| str_vec_prop(map, key)
}

/// Sender used by every service to publish state changes.
pub type EventSender = async_channel::Sender<Event>;

/// Publishes an event without blocking. A closed channel means the
/// application is shutting down.
pub fn emit(events: &EventSender, event: Event) {
    if let Err(err) = events.try_send(event) {
        if err.is_closed() {
            tracing::debug!("event channel closed; dropping event");
        } else {
            tracing::warn!("event channel full; dropping event");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_disconnect_is_not_mistaken_for_the_supervisor_going_away() {
        let (mut bus, tx) = BusHandle::manual(BusKind::Session);
        assert!(bus.current().is_none());

        // The bus goes down: a change, but not the end of the supervisor.
        tx.send(None).unwrap();
        assert!(matches!(bus.changed().await, Some(None)));

        // Only dropping the publisher ends the stream of changes.
        drop(tx);
        assert!(bus.changed().await.is_none());
        assert!(bus.wait_ready().await.is_none());
    }
}
