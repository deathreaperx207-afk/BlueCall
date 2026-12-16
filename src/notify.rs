//! org.freedesktop.Notifications fallback: one notification per incoming call,
//! with Answer / Decline actions. KDE Plasma (and every other conformant host)
//! shows these natively.

use crate::events::NotifyEvent;
use futures_lite::StreamExt;
use std::collections::HashMap;
use zbus::zvariant::Value;
use zbus::{Connection, MatchRule, Message, MessageStream};

pub const SERVICE: &str = "org.freedesktop.Notifications";
pub const PATH: &str = "/org/freedesktop/Notifications";
pub const IFACE: &str = "org.freedesktop.Notifications";

#[derive(Debug, Clone)]
pub struct IncomingNotificationPayload {
    pub caller_name: String,
    pub caller_number: String,
}

pub async fn notify_incoming(
    conn: &Connection,
    payload: &IncomingNotificationPayload,
    replaces_id: u32,
) -> Result<u32, String> {
    let actions: Vec<String> = vec![
        "answer".into(),
        "Answer".into(),
        "decline".into(),
        "Decline".into(),
    ];
    let hints: HashMap<String, Value> = HashMap::from([
        ("urgency".to_string(), Value::U8(1)), // normal
        ("category".to_string(), Value::Str("phone.call".into())),
        (
            "desktop-entry".to_string(),
            Value::Str("bluecall-settings".into()),
        ),
        ("resident".to_string(), Value::Bool(true)),
    ]);

    let body_text = payload_summary(payload);

    let reply = conn
        .call_method(
            Some(SERVICE),
            PATH,
            Some(IFACE),
            "Notify",
            &(
                crate::APP_NAME,             // app_name
                replaces_id,                 // replaces_id
                "bluecall",                  // app_icon
                payload.caller_name.clone(), // summary
                body_text,                   // body
                actions,                     // actions
                hints,                       // hints
                0i32, // expire_timeout: 0 = never expire (we close it ourselves)
            ),
        )
        .await
        .map_err(|e| format!("Notify failed: {e}"))?;
    reply
        .body()
        .deserialize::<u32>()
        .map_err(|e| format!("bad Notify reply: {e}"))
}

fn payload_summary(p: &IncomingNotificationPayload) -> String {
    format!("Incoming call from {}", p.caller_name)
}

pub async fn close(conn: &Connection, id: u32) {
    let _ = conn
        .call_method(
            Some(SERVICE),
            PATH,
            Some(IFACE),
            "CloseNotification",
            &(id,),
        )
        .await;
}

/// Test notification from the tray menu.
pub async fn notify_simple(conn: &Connection, summary: &str, body: &str) -> Result<u32, String> {
    let reply = conn
        .call_method(
            Some(SERVICE),
            PATH,
            Some(IFACE),
            "Notify",
            &(
                crate::APP_NAME,
                0u32,
                "bluecall",
                summary,
                body,
                Vec::<String>::new(),
                HashMap::<String, Value<'static>>::new(),
                4000i32,
            ),
        )
        .await
        .map_err(|e| format!("Notify failed: {e}"))?;
    reply.body().deserialize::<u32>().map_err(|e| e.to_string())
}

/// Listen for ActionInvoked / NotificationClosed forever.
pub async fn run_watcher(conn: Connection, tx: tokio::sync::mpsc::Sender<NotifyEvent>) {
    // Signals arrive only with a bus match rule (ActionInvoked/Closed come
    // from the notification daemon's connection). The rule must not pin the
    // sender by well-known name: the daemon resolves it to the owner's unique
    // name at AddMatch time, so the rule would go deaf after a daemon restart.
    let rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface(IFACE)
        .expect("static rule")
        .build();
    let mut stream = match MessageStream::for_match_rule(rule, &conn, Some(64)).await {
        Ok(s) => s,
        Err(e) => {
            log_warn!("notify: cannot register match rule ({e}); watcher exiting");
            return;
        }
    };
    loop {
        let item = stream.next().await;
        let msg: Message = match item {
            Some(Ok(m)) => m,
            Some(Err(e)) => {
                log_debug!("notify: stream error: {e}");
                return;
            }
            None => return,
        };
        let iface = msg.header().interface().map(|i| i.as_str().to_string());
        let member = msg.header().member().map(|m| m.as_str().to_string());
        let sender = msg.header().sender().map(|s| s.as_str().to_string());
        // Signal headers carry the sender's unique name; compare against the
        // daemon's current owner (re-resolved per signal, so a restart is
        // picked up without extra state).
        let owner = crate::telephony::get_name_owner(&conn, SERVICE).await;
        if sender.is_none() || sender != owner {
            continue;
        }
        match (iface.as_deref(), member.as_deref()) {
            (Some(IFACE), Some("ActionInvoked")) => {
                if let Ok((id, action)) = msg.body().deserialize::<(u32, String)>() {
                    let _ = tx
                        .send(NotifyEvent::ActionInvoked {
                            notification_id: id,
                            action,
                        })
                        .await;
                }
            }
            (Some(IFACE), Some("NotificationClosed")) => {
                if let Ok((id, _reason)) = msg.body().deserialize::<(u32, u32)>() {
                    let _ = tx
                        .send(NotifyEvent::Closed {
                            notification_id: id,
                        })
                        .await;
                }
            }
            _ => {}
        }
    }
}
