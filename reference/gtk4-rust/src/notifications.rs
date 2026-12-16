//! Desktop notifications through `org.freedesktop.Notifications`.
//!
//! The floating controller is the primary call interface; a notification is
//! only a fallback (or an optional extra). It never steals focus and stays
//! until the call state changes.

use std::collections::HashMap;

use futures_util::StreamExt;
use tokio::sync::mpsc;
use tracing::{debug, warn};
use zbus::proxy::{Builder as ProxyBuilder, CacheProperties, Proxy};
use zbus::zvariant::Value;

use crate::bus::{emit, BusHandle, EventSender};
use crate::core::event::Event;

const SERVICE: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
const INTERFACE: &str = "org.freedesktop.Notifications";

const ACTION_DEFAULT: &str = "default";
const ACTION_ANSWER: &str = "answer";
const ACTION_DECLINE: &str = "decline";

/// What the application asks the notification service to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotificationCommand {
    /// Show (or replace) the incoming-call notification.
    Incoming {
        title: String,
        number: Option<String>,
    },
    /// Remove the notification, if one is showing.
    Close,
}

/// Starts the notification actor.
pub fn spawn(bus: BusHandle, events: EventSender) -> mpsc::UnboundedSender<NotificationCommand> {
    let (tx, rx) = mpsc::unbounded_channel();
    tokio::spawn(run(bus, events, rx));
    tx
}

async fn run(
    bus: BusHandle,
    events: EventSender,
    mut commands: mpsc::UnboundedReceiver<NotificationCommand>,
) {
    let mut bus = bus;
    let mut shown_id: u32 = 0;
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
                    debug!(%err, "the notification service is not available");
                    if bus.changed().await.is_none() {
                        return;
                    }
                    continue;
                }
            },
            Err(err) => {
                warn!(%err, "invalid notification service name");
                return;
            }
        };
        let mut actions = match proxy.receive_signal("ActionInvoked").await {
            Ok(stream) => stream,
            Err(err) => {
                debug!(%err, "cannot watch notification actions");
                if bus.changed().await.is_none() {
                    return;
                }
                continue;
            }
        };
        loop {
            tokio::select! {
                _ = bus.changed() => break,
                action = actions.next() => match action {
                    Some(message) => {
                        if let Ok((id, key)) = message.body().deserialize::<(u32, String)>() {
                            if id == shown_id && shown_id != 0 {
                                match key.as_str() {
                                    ACTION_DEFAULT | ACTION_ANSWER => emit(&events, Event::UserAnswer),
                                    ACTION_DECLINE => emit(&events, Event::UserDecline),
                                    _ => {}
                                }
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
                command = commands.recv() => match command {
                    Some(NotificationCommand::Incoming { title, number }) => {
                        let body = match &number {
                            Some(number) if number != &title => format!("{title}\n{number}"),
                            _ => title.clone(),
                        };
                        let actions = [
                            ACTION_DEFAULT, "Answer",
                            ACTION_DECLINE, "Decline",
                        ];
                        let mut hints: HashMap<&str, Value<'static>> = HashMap::new();
                        hints.insert("urgency", Value::from(2u8)); // critical
                        hints.insert("category", Value::from("call"));
                        hints.insert("resident", Value::from(true));
                        hints.insert("transient", Value::from(false));
                        hints.insert("desktop-entry", Value::from("bluecall"));
                        let result = proxy
                            .call::<_, _, u32>(
                                "Notify",
                                &(
                                    "BlueCall",
                                    shown_id,
                                    "bluecall",
                                    "Incoming call",
                                    body,
                                    actions.as_slice(),
                                    hints,
                                    -1i32,
                                ),
                            )
                            .await;
                        match result {
                            Ok(id) => shown_id = id,
                            Err(err) => debug!(%err, "cannot show the incoming-call notification"),
                        }
                    }
                    Some(NotificationCommand::Close) => {
                        if shown_id != 0 {
                            let _ = proxy.call::<_, _, ()>("CloseNotification", &(shown_id,)).await;
                            shown_id = 0;
                        }
                    }
                    None => return,
                },
            }
        }
    }
}
