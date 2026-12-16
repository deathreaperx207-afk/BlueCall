//! Suspend / resume detection through `logind`.

use futures_util::StreamExt;
use tracing::{debug, warn};
use zbus::proxy::{Builder as ProxyBuilder, CacheProperties, Proxy};

use crate::bus::{emit, BusHandle, EventSender};
use crate::core::event::Event;

/// Emits [`Event::SystemResumed`] whenever the laptop wakes up, so every
/// service re-reads its state instead of trusting stale connections.
pub fn spawn(bus: BusHandle, events: EventSender) {
    tokio::spawn(async move {
        let mut bus = bus;
        loop {
            let Some(conn) = bus.wait_ready().await else {
                return;
            };
            let proxy = match ProxyBuilder::<Proxy<'static>>::new(&conn)
                .destination("org.freedesktop.login1")
                .and_then(|b| b.path("/org/freedesktop/login1"))
                .and_then(|b| b.interface("org.freedesktop.login1.Manager"))
                .map(|b| b.cache_properties(CacheProperties::No))
            {
                Ok(builder) => match builder.build().await {
                    Ok(proxy) => proxy,
                    Err(err) => {
                        debug!(%err, "logind is not available");
                        if bus.changed().await.is_none() {
                            return;
                        }
                        continue;
                    }
                },
                Err(err) => {
                    warn!(%err, "invalid logind name");
                    return;
                }
            };
            let mut signals = match proxy.receive_signal("PrepareForSleep").await {
                Ok(stream) => stream,
                Err(err) => {
                    debug!(%err, "cannot watch logind");
                    if bus.changed().await.is_none() {
                        return;
                    }
                    continue;
                }
            };
            loop {
                tokio::select! {
                    _ = bus.changed() => break,
                    message = signals.next() => match message {
                        Some(message) => {
                            if let Ok((going_to_sleep,)) = message.body().deserialize::<(bool,)>() {
                                if going_to_sleep {
                                    debug!("system is going to sleep");
                                } else {
                                    debug!("system resumed");
                                    emit(&events, Event::SystemResumed);
                                }
                            }
                        }
                        // The stream only ends with the connection; wait for the
                        // supervisor to replace it instead of retrying a dead one.
                        None => {
                            if bus.changed().await.is_none() {
                                return;
                            }
                            break;
                        }
                    },
                }
            }
        }
    });
}
