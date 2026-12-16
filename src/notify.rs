//! org.freedesktop.Notifications fallback: one notification per incoming call,
//! with Answer / Decline actions. KDE Plasma (and every other conformant host)
//! shows these natively.

use crate::events::NotifyEvent;
use futures_lite::StreamExt;
use std::collections::HashMap;
use zbus::zvariant::Value;
use zbus::{Connection, Message, MessageStream};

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
    let mut stream = MessageStream::from(conn.clone());
    loop {
        let item = match stream.next().await {
            Some(i) => i,
            None => return,
        };
        let msg: Message = match item {
            Ok(m) => m,
            Err(e) => {
                log_debug!("notify: stream error: {e}");
                return;
            }
        };
        let iface = msg.header().interface().map(|i| i.as_str().to_string());
        let member = msg.header().member().map(|m| m.as_str().to_string());
        let sender = msg.header().sender().map(|s| s.as_str().to_string());
        if sender != Some(SERVICE.to_string()) {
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
