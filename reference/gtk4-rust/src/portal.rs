//! Desktop settings through the XDG desktop portal.
//!
//! Only one setting matters to BlueCall: whether the desktop wants reduced
//! motion (`org.freedesktop.interface.Settings.enable-animations`). KDE
//! Plasma publishes it through `xdg-desktop-portal-kde`.

use futures_util::StreamExt;
use tracing::{debug, warn};
use zbus::proxy::{Builder as ProxyBuilder, CacheProperties, Proxy};
use zbus::zvariant::OwnedValue;

use crate::bus::{emit, BusHandle, EventSender};
use crate::core::event::Event;

const SERVICE: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const INTERFACE: &str = "org.freedesktop.portal.Settings";
const NAMESPACE: &str = "org.freedesktop.interface.Settings";
const KEY: &str = "enable-animations";

/// Watches the portal's animation setting and reports changes.
pub fn spawn(bus: BusHandle, events: EventSender) {
    tokio::spawn(async move {
        let mut bus = bus;
        loop {
            let Some(conn) = bus.wait_ready().await else {
                return;
            };
            let proxy = match ProxyBuilder::<Proxy<'static>>::new(&conn)
                .destination(SERVICE)
                .and_then(|b| b.path(PATH))
                .and_then(|b| b.interface(INTERFACE))
                .map(|b| b.cache_properties(CacheProperties::No))
            {
                Ok(builder) => match builder.build().await {
                    Ok(proxy) => proxy,
                    Err(err) => {
                        warn!(%err, "cannot reach the desktop settings portal");
                        if bus.changed().await.is_none() {
                            return;
                        }
                        continue;
                    }
                },
                Err(err) => {
                    warn!(%err, "invalid portal name");
                    return;
                }
            };

            // Subscribe before reading so no change is missed in between.
            let mut changes = match proxy.receive_signal("SettingChanged").await {
                Ok(stream) => stream,
                Err(err) => {
                    warn!(%err, "cannot subscribe to portal setting changes");
                    if bus.changed().await.is_none() {
                        return;
                    }
                    continue;
                }
            };
            match proxy
                .call::<_, _, OwnedValue>("ReadOne", &(NAMESPACE, KEY))
                .await
            {
                Ok(value) => report(&events, &value),
                Err(err) => debug!(%err, "the desktop does not expose an animation setting"),
            }

            loop {
                tokio::select! {
                    _ = bus.changed() => break,
                    message = changes.next() => match message {
                        Some(message) => {
                            if let Ok((namespace, key, value)) =
                                message.body().deserialize::<(String, String, OwnedValue)>()
                            {
                                if namespace == NAMESPACE && key == KEY {
                                    report(&events, &value);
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

fn report(events: &EventSender, value: &OwnedValue) {
    let enabled = value
        .downcast_ref::<bool>()
        .ok()
        .or_else(|| value.downcast_ref::<i32>().ok().map(|v| v != 0))
        .or_else(|| value.downcast_ref::<u32>().ok().map(|v| v != 0));
    if let Some(animations) = enabled {
        emit(
            events,
            Event::ReducedMotionChanged {
                enabled: !animations,
            },
        );
    }
}
