use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc, Mutex,
};
use std::time::Duration;

use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::mpsc;

use crate::audio::{self, AudioHandle};
use crate::bluetooth;
use crate::bus::{self, BusKind};
use crate::config::{self, Settings};
use crate::core::event::{
    AudioCommand, BluetoothCommand, DialerTab, Effect, Event, PbapCommand, SettingsEffect,
    TelephonyCommand, UiEffect,
};
use crate::core::model::{AudioRoute, BluetoothStatus};
use crate::core::reducer::reduce;
use crate::core::state::AppState;
use crate::core::time::{Clock, Timestamp};
use crate::notifications::{self, NotificationCommand};
use crate::pbap;
use crate::telephony;
use crate::{portal, power, recents::RecentsFilter};

#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "camelCase")]
pub enum UiCommand {
    Dial { number: String },
    Answer,
    Decline,
    HangUp,
    Dtmf { tone: String },
    SetMuted { muted: bool },
    TransferAudio,
    RefreshContacts,
    RefreshRecents,
    RefreshDevices,
    SetTab { tab: String },
    HideDialer,
    SetDialerInput { input: String },
    SearchContacts { query: String },
    SearchRecents { query: String },
    SetRecentsFilter { filter: String },
    UpdateSettings { settings: Settings },
    ExpandCall,
    CollapseCall,
    Shutdown,
}

pub(crate) type Snapshot = Arc<Mutex<String>>;
type TimerGeneration = Arc<AtomicU64>;

pub struct RuntimeHandle {
    pub(crate) commands: mpsc::UnboundedSender<UiCommand>,
    pub(crate) snapshot: Snapshot,
    pub(crate) runtime: tokio::runtime::Runtime,
    pub(crate) _control_connection: Option<zbus::Connection>,
}

impl RuntimeHandle {
    pub fn create() -> Result<Self, String> {
        crate::logging::init(false, false);
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("bluecall-qt-io")
            .enable_all()
            .build()
            .map_err(|e| format!("cannot start Tokio runtime: {e}"))?;
        let (event_tx, event_rx) = async_channel::unbounded::<Event>();
        let (command_tx, command_rx) = mpsc::unbounded_channel::<UiCommand>();
        let snapshot = Arc::new(Mutex::new("{}".to_owned()));
        let clock = Clock::new();

        let settings_path = config::settings_path();
        let mut settings = match settings_path.as_deref() {
            Some(path) => config::Settings::load_layered(
                path,
                std::path::Path::new(config::SYSTEM_DEFAULTS_PATH),
            )
            .0,
            None => Settings::default(),
        };
        settings.start_on_login = crate::autostart::is_enabled();
        let state = AppState {
            settings,
            ..AppState::default()
        };
        let persist_cache = Arc::new(std::sync::atomic::AtomicBool::new(
            state.settings.persist_cache,
        ));

        let control_connection = match runtime.block_on(crate::control::acquire(event_tx.clone())) {
            crate::control::Instance::Primary(connection) => Some(connection),
            crate::control::Instance::AlreadyRunning => {
                let _ = runtime.block_on(crate::control::send(crate::control::Request::ShowDialer { tab: None }));
                return Err("already running".to_owned());
            }
            crate::control::Instance::NoBus(reason) => {
                tracing::warn!(%reason, "no session bus; starting without single-instance control");
                None
            }
        };

        let guard = runtime.enter();
        let session_bus = bus::supervise(BusKind::Session);
        let system_bus = bus::supervise(BusKind::System);
        let telephony_commands = telephony::spawn(session_bus.clone(), event_tx.clone(), clock);
        let bluetooth_commands = bluetooth::spawn(system_bus.clone(), event_tx.clone());
        let pbap_commands = pbap::spawn(session_bus.clone(), event_tx.clone(), persist_cache.clone());
        let notification_commands = notifications::spawn(session_bus.clone(), event_tx.clone());
        portal::spawn(session_bus, event_tx.clone());
        power::spawn(system_bus, event_tx.clone());
        drop(guard);
        let audio = audio::spawn(event_tx.clone());

        let (floating_supported, floating_reason) = floating_capability();
        let _ = event_tx.try_send(Event::OverlayCapabilityChanged {
            supported: floating_supported,
            reason: floating_reason,
        });
        let _ = event_tx.try_send(Event::SystemResumed);

        write_snapshot(&snapshot, &state, clock.now(), false);
        runtime.spawn(run_loop(
            state,
            clock,
            event_tx,
            event_rx,
            command_rx,
            telephony_commands,
            bluetooth_commands,
            pbap_commands,
            notification_commands,
            audio,
            settings_path,
            persist_cache,
            snapshot.clone(),
        ));
        Ok(Self {
            commands: command_tx,
            snapshot,
            runtime,
            _control_connection: control_connection,
        })
    }
}

async fn run_loop(
    mut state: AppState,
    clock: Clock,
    event_tx: async_channel::Sender<Event>,
    mut event_rx: async_channel::Receiver<Event>,
    mut command_rx: mpsc::UnboundedReceiver<UiCommand>,
    telephony: mpsc::UnboundedSender<TelephonyCommand>,
    bluetooth: mpsc::UnboundedSender<BluetoothCommand>,
    pbap: mpsc::UnboundedSender<PbapCommand>,
    notifications: mpsc::UnboundedSender<NotificationCommand>,
    audio: AudioHandle,
    settings_path: Option<std::path::PathBuf>,
    persist_cache: Arc<std::sync::atomic::AtomicBool>,
    snapshot: Snapshot,
) {
    let timers: [TimerGeneration; 3] = std::array::from_fn(|_| Arc::new(AtomicU64::new(0)));
    let mut quitting = false;
    loop {
        let should_tick = state.calls.values().any(|c| c.state.is_connected());
        tokio::select! {
            command = command_rx.recv() => {
                let Some(command) = command else { break; };
                if matches!(&command, UiCommand::Shutdown) {
                    quitting = true;
                    break;
                }
                if let Some(event) = command_event(command, &state) {
                    process_event(event, &mut state, clock, &event_tx, &telephony, &bluetooth, &pbap, &notifications, &audio, &settings_path, &persist_cache, &timers);
                }
            }
            event = event_rx.recv() => {
                match event {
                    Ok(Event::QuitRequested) => { quitting = true; break; }
                    Ok(event) => process_event(event, &mut state, clock, &event_tx, &telephony, &bluetooth, &pbap, &notifications, &audio, &settings_path, &persist_cache, &timers),
                    Err(_) => break,
                }
            }
            _ = tokio::time::sleep(Duration::from_millis(500)), if should_tick => {
                process_event(Event::Tick(clock.now()), &mut state, clock, &event_tx, &telephony, &bluetooth, &pbap, &notifications, &audio, &settings_path, &persist_cache, &timers);
            }
        }
        write_snapshot(&snapshot, &state, clock.now(), false);
    }
    if quitting {
        write_snapshot(&snapshot, &state, clock.now(), true);
    }
    if quitting && state.mute.muted {
        audio.send(AudioCommand::SetMute { muted: false });
    }
    let _ = notifications.send(NotificationCommand::Close);
    drop(audio);
}

#[allow(clippy::too_many_arguments)]
fn process_event(
    event: Event,
    state: &mut AppState,
    clock: Clock,
    event_tx: &async_channel::Sender<Event>,
    telephony: &mpsc::UnboundedSender<TelephonyCommand>,
    bluetooth: &mpsc::UnboundedSender<BluetoothCommand>,
    pbap: &mpsc::UnboundedSender<PbapCommand>,
    notifications: &mpsc::UnboundedSender<NotificationCommand>,
    audio: &AudioHandle,
    settings_path: &Option<std::path::PathBuf>,
    persist_cache: &Arc<std::sync::atomic::AtomicBool>,
    timers: &[TimerGeneration; 3],
) {
    let effects = reduce(state, event, clock.now());
    for effect in effects {
        match effect {
            Effect::Telephony(command) => {
                let _ = telephony.send(command);
            }
            Effect::Bluetooth(command) => {
                let _ = bluetooth.send(command);
            }
            Effect::Pbap(command) => {
                let _ = pbap.send(command);
            }
            Effect::Audio(command) => audio.send(command),
            Effect::Ui(effect) => match effect {
                UiEffect::NotifyIncoming { title, number } => {
                    let _ = notifications.send(NotificationCommand::Incoming { title, number });
                }
                UiEffect::CloseNotification => {
                    let _ = notifications.send(NotificationCommand::Close);
                }
                UiEffect::ScheduleEndedHide { after_ms } => {
                    schedule_event(event_tx, &timers[0], after_ms, Event::EndedDisplayElapsed)
                }
                UiEffect::ScheduleDialTimeout { after_ms } => {
                    schedule_event(event_tx, &timers[1], after_ms, Event::DialTimedOut)
                }
                UiEffect::ScheduleTransferTimeout { after_ms } => {
                    schedule_event(event_tx, &timers[2], after_ms, Event::TransferTimedOut)
                }
                UiEffect::ShowOverlay
                | UiEffect::HideOverlay
                | UiEffect::SetExpanded { .. }
                | UiEffect::ShowDialer { .. }
                | UiEffect::HideDialer
                | UiEffect::Toast { .. } => {}
            },
            Effect::Settings(effect) => match effect {
                SettingsEffect::Save(settings) => {
                    persist_cache.store(settings.persist_cache, Ordering::Relaxed);
                    if let Some(path) = settings_path {
                        if let Err(error) = settings.save(path) {
                            tracing::warn!(%error, "cannot save BlueCall settings");
                        }
                    }
                }
                SettingsEffect::SetAutostart { enabled } => {
                    if let Err(error) = crate::autostart::set_enabled(enabled) {
                        tracing::warn!(%error, "cannot update the BlueCall autostart entry");
                    }
                }
            },
        }
    }
}

fn schedule_event(
    events: &async_channel::Sender<Event>,
    generation: &TimerGeneration,
    after_ms: u64,
    event: Event,
) {
    let generation_id = generation.fetch_add(1, Ordering::Relaxed) + 1;
    let generation = generation.clone();
    let events = events.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(after_ms)).await;
        if generation.load(Ordering::Relaxed) == generation_id {
            let _ = events.send(event).await;
        }
    });
}

fn command_event(command: UiCommand, state: &AppState) -> Option<Event> {
    Some(match command {
        UiCommand::Dial { number } => Event::UserDial { number },
        UiCommand::Answer => Event::UserAnswer,
        UiCommand::Decline => Event::UserDecline,
        UiCommand::HangUp => Event::UserHangup,
        UiCommand::Dtmf { tone } => {
            let mut chars = tone.chars();
            Event::UserDtmf { tone: chars.next()? }
        }
        UiCommand::SetMuted { muted } if muted != state.mute.muted => Event::UserMuteToggled,
        UiCommand::SetMuted { .. } => return None,
        UiCommand::TransferAudio => Event::UserTransferToggled,
        UiCommand::RefreshContacts => Event::ContactsRequested { refresh: true },
        UiCommand::RefreshRecents => Event::RecentsRequested { refresh: true },
        UiCommand::RefreshDevices => Event::SystemResumed,
        UiCommand::SetTab { tab } => {
            let tab = match tab.as_str() {
                "keypad" => DialerTab::Keypad,
                "recents" => DialerTab::Recents,
                "contacts" => DialerTab::Contacts,
                "settings" => DialerTab::Settings,
                _ => return None,
            };
            if state.dialer.visible {
                Event::DialerTabChanged(tab)
            } else {
                Event::DialerShown { tab: Some(tab) }
            }
        }
        UiCommand::HideDialer => Event::DialerHidden,
        UiCommand::SetDialerInput { input } => Event::DialerInputChanged { input },
        UiCommand::SearchContacts { query } => Event::ContactsQueryChanged { query },
        UiCommand::SearchRecents { query } => Event::RecentsQueryChanged { query },
        UiCommand::SetRecentsFilter { filter } => {
            let filter = match filter.as_str() {
                "all" => RecentsFilter::All,
                "incoming" => RecentsFilter::Incoming,
                "outgoing" => RecentsFilter::Outgoing,
                "missed" => RecentsFilter::Missed,
                _ => return None,
            };
            Event::RecentsFilterChanged(filter)
        }
        UiCommand::UpdateSettings { settings } => Event::SettingsChanged(settings),
        UiCommand::ExpandCall => Event::OverlayExpandRequested,
        UiCommand::CollapseCall => Event::OverlayCollapseRequested,
        UiCommand::Shutdown => return None,
    })
}

fn floating_capability() -> (bool, String) {
    let qt_platform = std::env::var("QT_QPA_PLATFORM").unwrap_or_default();
    let session_type = std::env::var("XDG_SESSION_TYPE").unwrap_or_default();
    if qt_platform.contains("wayland")
        || (qt_platform.is_empty()
            && (session_type == "wayland" || std::env::var_os("WAYLAND_DISPLAY").is_some()))
    {
        return (false, "Wayland layer-shell integration is not configured".to_owned());
    }
    if qt_platform.contains("xcb") {
        return (true, String::new());
    }
    if !qt_platform.is_empty() {
        return (
            false,
            "Qt platform plugin does not provide tested window positioning".to_owned(),
        );
    }
    if std::env::var_os("DISPLAY").is_some() || session_type == "x11" {
        (true, String::new())
    } else {
        (false, "No supported desktop display positioning backend".to_owned())
    }
}

fn write_snapshot(snapshot: &Snapshot, state: &AppState, now: Timestamp, quit_requested: bool) {
    let view = state.call_view(now);
    let has_call = view
        .as_ref()
        .is_some_and(|v| v.state != crate::core::model::CallState::Disconnected);
    let incoming = view.as_ref().is_some_and(|v| v.state.is_ringing());
    let duration = view
        .as_ref()
        .and_then(|v| v.active_since)
        .map(|start| crate::core::time::format_duration(now.saturating_since(start)))
        .unwrap_or_else(|| "00:00".to_owned());
    let phone = state.selected_phone();
    let hfp_status = if state.hfp_connected() { "Connected" } else { "Not connected" };
    let pbap_status = match phone {
        None => "No phone",
        Some(phone) if !phone.has_pbap() => "Not offered by phone",
        Some(_) if state.selected_contacts().is_some_and(|entry| entry.loading) => "Loading",
        Some(_) if state.selected_contacts().is_some_and(|entry| entry.error.is_some()) => "Access failed",
        Some(_) if state.selected_contacts().is_some_and(|entry| entry.loaded_at.is_some()) => "Available",
        Some(_) => "Offered by phone",
    };
    let telephony_status = if state.telephony_available && state.telephony_api_ok { "Available" } else { "Unavailable" };
    let audio_status = if !state.audio.connected { "Unavailable" } else if state.transfer.route == AudioRoute::Phone { "On phone" } else if state.audio.hfp.is_some() { "Available" } else { "Waiting for call" };
    let status_rows = vec![
        json!({"name":"Bluetooth", "value":state.link_status().label()}),
        json!({"name":"HFP", "value":hfp_status}),
        json!({"name":"PBAP", "value":pbap_status}),
        json!({"name":"Telephony", "value":telephony_status}),
        json!({"name":"Call audio", "value":audio_status}),
    ];
    let contacts_store = state.selected_contacts().map(|entry| &entry.store);
    let contacts = contacts_store
        .map(|store| {
            store
                .iter()
                .filter(|contact| contact.matches_query(&state.dialer.contacts_query))
                .map(|contact| {
                    json!({
                        "id": contact.id,
                        "name": contact.display_name,
                        "initials": contact.initials(),
                        "number": contact.primary_number().map(|n| n.number.as_str()).unwrap_or(""),
                    })
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let suggestions = state
        .dialer_suggestions(8)
        .into_iter()
        .map(|contact| {
            json!({
                "id": contact.id,
                "name": contact.display_name,
                "initials": contact.initials(),
                "number": contact.primary_number().map(|n| n.number.clone()).unwrap_or_default(),
            })
        })
        .collect::<Vec<_>>();
    let recents = state
        .selected_recents()
        .map(|entry| {
            entry
                .store
                .search(
                    state.dialer.recents_filter,
                    &state.dialer.recents_query,
                    contacts_store.map(|store| store.as_ref()),
                )
                .into_iter()
                .take(250)
                .map(|record| {
                    let title = record.display_title(contacts_store.map(|store| store.as_ref()));
                    let initials = title
                        .split_whitespace()
                        .filter_map(|word| word.chars().find(|c| c.is_alphanumeric()))
                        .take(2)
                        .collect::<String>()
                        .to_uppercase();
                    json!({
                        "id": record.id,
                        "name": title,
                        "initials": initials,
                        "number": record.number.clone().unwrap_or_default(),
                        "kind": record.kind.label(),
                        "timestamp": record.timestamp.map(|t| t.format()).unwrap_or_default(),
                        "duration": record.duration_secs.unwrap_or_default(),
                    })
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let call = view
        .as_ref()
        .map(|v| {
            json!({
                "phase": format!("{:?}", v.phase).to_ascii_lowercase(),
                "state": v.state.as_str(),
                "name": v.title,
                "number": v.number.clone().unwrap_or_default(),
                "waiting": v.waiting.as_ref().map(|w| json!({"name": w.title, "number": w.number.clone().unwrap_or_default()})),
            })
        })
        .unwrap_or(Value::Null);
    let snapshot_value = json!({
        "backendReady": true,
        "quitRequested": quit_requested,
        "floatingSupported": state.overlay.supported,
        "connectionStatus": state.link_status().label(),
        "callReady": state.link_status() == BluetoothStatus::Ready,
        "currentTab": state.dialer.tab.label().to_ascii_lowercase(),
        "dialerVisible": state.dialer.visible,
        "selectedPhone": phone.map(|p| p.display_name()).unwrap_or_else(|| "No paired phone".to_owned()),
        "callActive": has_call,
        "incomingCall": incoming,
        "callerName": view.as_ref().map(|v| v.title.clone()).unwrap_or_default(),
        "callerNumber": view.as_ref().and_then(|v| v.number.clone()).unwrap_or_default(),
        "callDuration": duration,
        "call": call,
        "muted": state.mute.muted,
        "muteAvailable": state.mute.available,
        "audioOnPhone": state.transfer.route == AudioRoute::Phone,
        "transferAvailable": state.transfer.supported,
        "audioRoute": format!("{:?}", state.transfer.route).to_ascii_lowercase(),
        "suggestions": suggestions,
        "contacts": contacts,
        "recents": recents,
        "contactsLoading": state.selected_contacts().is_some_and(|entry| entry.loading),
        "recentsLoading": state.selected_recents().is_some_and(|entry| entry.loading),
        "settings": serde_json::to_value(&state.settings).unwrap_or(Value::Null),
        "statusRows": status_rows,
    })
    .to_string();
    if let Ok(mut current) = snapshot.lock() {
        *current = snapshot_value;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tagged_ui_actions_parse_with_expected_camel_case() {
        assert!(matches!(serde_json::from_str::<UiCommand>(r#"{"action":"hangUp"}"#), Ok(UiCommand::HangUp)));
        assert!(matches!(serde_json::from_str::<UiCommand>(r#"{"action":"dial","number":"+15550123"}"#), Ok(UiCommand::Dial { .. })));
        assert!(serde_json::from_str::<UiCommand>(r#"{"action":"unmuteEverything"}"#).is_err());
    }
}
