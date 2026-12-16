//! The orchestrator: consumes all watcher events, maintains the call book,
//! computes UI directives, drives notifications, mute and the tray.
//!
//! Fully event driven (tokio::select over channels) — no polling loops. The
//! only timers are one-shot delayed hides after a call ends and the tray's
//! slow retry while no StatusNotifierWatcher host exists.

use crate::config::Config;
use crate::events::{
    AppEvent, AudioEvent, BluezEvent, Command, HfpState, LinkStatus, MuteState, NotifyEvent,
    TelephonyEvent,
};
use crate::mute::{MuteAction, MuteController};
use crate::pipewire_audio::AudioSnapshot;
use crate::state::{CallBook, CallerInfo, PillPresenter, UiDirective};
use crate::tray::dbusmenu::MenuEvent;
use crate::tray::TrayShared;
use crate::zvalue::{mac_from_bluez_path, normalize_mac};
use std::collections::HashMap;
use std::sync::Arc;
use zbus::Connection;

pub type Sink = Arc<dyn Fn(AppEvent) + Send + Sync>;

#[derive(Debug, Clone, Default)]
struct AgIdent {
    mac: Option<String>,
    /// Kept for richer status lines later; not shown yet.
    #[allow(dead_code)]
    alias: Option<String>,
}

#[derive(Debug, Clone)]
pub enum Internal {
    HideEnded,
    NotificationId { call_path: String, id: u32 },
}

/// Channels the orchestrator consumes; public so tests can drive the core.
pub struct Channels {
    pub telephony_rx: tokio::sync::mpsc::Receiver<TelephonyEvent>,
    pub bluez_rx: tokio::sync::mpsc::Receiver<BluezEvent>,
    pub audio_rx: tokio::sync::mpsc::Receiver<AudioEvent>,
    pub notify_rx: tokio::sync::mpsc::Receiver<NotifyEvent>,
    pub cmd_rx: tokio::sync::mpsc::UnboundedReceiver<Command>,
    pub menu_rx: tokio::sync::mpsc::UnboundedReceiver<MenuEvent>,
    pub internal_rx: tokio::sync::mpsc::UnboundedReceiver<Internal>,
}

pub struct Orchestrator {
    conn: Connection,
    /// BlueZ lives on the *system* bus; everything else on the session bus.
    bluez_conn: Option<Connection>,
    config: Config,
    sink: Sink,
    book: CallBook,
    presenter: PillPresenter,
    mute: MuteController,
    telephony_available: bool,
    hfp_role: Option<bool>,
    ags: HashMap<String, AgIdent>,
    bluez_snap: crate::bluez::BluezSnapshot,
    audio_snap: Option<Arc<AudioSnapshot>>,
    notification_ids: HashMap<String, u32>,
    tray: Option<Arc<TrayShared>>,
    shown_call: Option<String>,
    live_calls_before: bool,
    internal_tx: tokio::sync::mpsc::UnboundedSender<Internal>,
}

impl Orchestrator {
    pub async fn new(
        conn: Connection,
        bluez_conn: Option<Connection>,
        config: Config,
        sink: Sink,
        tray: Option<Arc<TrayShared>>,
    ) -> (
        Arc<tokio::sync::Mutex<Orchestrator>>,
        tokio::sync::mpsc::UnboundedReceiver<Internal>,
    ) {
        let (internal_tx, internal_rx) = tokio::sync::mpsc::unbounded_channel();
        let orch = Orchestrator {
            conn,
            bluez_conn,
            config,
            sink,
            book: CallBook::new(),
            presenter: PillPresenter::new(),
            mute: MuteController::new(),
            telephony_available: false,
            hfp_role: None,
            ags: HashMap::new(),
            bluez_snap: Default::default(),
            audio_snap: None,
            notification_ids: HashMap::new(),
            tray,
            shown_call: None,
            live_calls_before: false,
            internal_tx,
        };
        (Arc::new(tokio::sync::Mutex::new(orch)), internal_rx)
    }

    /// Main event loop — returns when the core should stop.
    pub async fn run(me: Arc<tokio::sync::Mutex<Orchestrator>>, ch: Channels) {
        {
            let mut me = me.lock().await;
            me.bootstrap().await;
        }
        let Channels {
            mut telephony_rx,
            mut bluez_rx,
            mut audio_rx,
            mut notify_rx,
            mut cmd_rx,
            mut menu_rx,
            mut internal_rx,
        } = ch;

        loop {
            tokio::select! {
                ev = telephony_rx.recv() => {
                    let Some(ev) = ev else { break };
                    let mut me = me.lock().await;
                    me.on_telephony(ev).await;
                }
                ev = bluez_rx.recv() => {
                    let Some(ev) = ev else { break };
                    let mut me = me.lock().await;
                    me.on_bluez(ev).await;
                }
                ev = audio_rx.recv() => {
                    let Some(ev) = ev else { break };
                    let mut me = me.lock().await;
                    me.on_audio(ev).await;
                }
                ev = notify_rx.recv() => {
                    let Some(ev) = ev else { break };
                    let mut me = me.lock().await;
                    me.on_notify(ev).await;
                }
                ev = cmd_rx.recv() => {
                    let Some(ev) = ev else { break };
                    let quit = matches!(ev, Command::Quit);
                    {
                        let mut me = me.lock().await;
                        me.on_command(ev).await;
                    }
                    if quit {
                        me.lock().await.emit(AppEvent::Quit);
                        break;
                    }
                }
                ev = menu_rx.recv() => {
                    let Some(ev) = ev else { break };
                    let quit = {
                        let mut me = me.lock().await;
                        me.on_menu(ev).await
                    };
                    if quit {
                        me.lock().await.emit(AppEvent::Quit);
                        break;
                    }
                }
                ev = internal_rx.recv() => {
                    let Some(ev) = ev else { break };
                    let mut me = me.lock().await;
                    match ev {
                        Internal::HideEnded => me.hide_ended_pill(),
                        Internal::NotificationId { call_path, id } => {
                            me.notification_ids.insert(call_path, id);
                        }
                    }
                }
            }
        }
    }

    fn emit(&self, ev: AppEvent) {
        (self.sink)(ev);
    }

    async fn bootstrap(&mut self) {
        self.telephony_available = crate::telephony::probe(&self.conn).await.available;
        if let Some(sys) = &self.bluez_conn {
            self.bluez_snap = crate::bluez::snapshot_now(sys).await;
        }
        self.audio_snap = Some(Arc::new(
            crate::pipewire_audio::full_snapshot(&self.conn).await,
        ));
        self.sync_uplink();
        self.refresh_status().await;
        self.update_tray().await;
    }

    // ---- status ---------------------------------------------------------

    fn current_phone_mac(&self) -> Option<String> {
        // Prefer an AG whose device we can identify.
        for ident in self.ags.values() {
            if let Some(mac) = &ident.mac {
                return Some(mac.clone());
            }
        }
        // Fall back to BlueZ: the connected phone.
        self.bluez_snap
            .pick_phone(&self.config.preferred_phone)
            .filter(|p| p.connected)
            .map(|p| p.mac)
    }

    fn compute_status(&self) -> LinkStatus {
        let phone = self.bluez_snap.pick_phone(&self.config.preferred_phone);
        let adapter_missing = !self.bluez_snap.adapter_present;
        let hfp = if adapter_missing {
            HfpState::AdapterMissing
        } else if phone.is_none() {
            HfpState::NoHfpPaired
        } else if !phone.as_ref().map(|p| p.connected).unwrap_or(false) {
            HfpState::PhoneDisconnected
        } else if self.ags.is_empty() {
            HfpState::HfpDisconnected
        } else {
            HfpState::HfpConnected
        };
        LinkStatus {
            telephony_service: self.telephony_available,
            hfp_role_enabled: self.hfp_role,
            hfp,
            phone,
        }
    }

    async fn refresh_status(&mut self) {
        let status = self.compute_status();
        self.emit(AppEvent::Status(status.clone()));
        if let Some(tray) = &self.tray {
            let ready = status.ready();
            let summary = status.summary();
            let phone_line = match &status.phone {
                Some(p) => format!("Phone: {}", p.display_name),
                None => "No phone".to_string(),
            };
            tray.update(crate::tray::TrayView {
                status_line: summary.clone(),
                phone_line,
                tooltip_title: "BlueCall".to_string(),
                tooltip_body: summary,
                attention: !self.book.is_empty(),
                autostart: self.config.autostart,
            })
            .await;
            let _ = ready;
        }
    }

    async fn update_tray(&mut self) {
        let status = self.compute_status();
        if let Some(tray) = &self.tray {
            tray.update(crate::tray::TrayView {
                status_line: status.summary(),
                phone_line: match &status.phone {
                    Some(p) => format!("Phone: {}", p.display_name),
                    None => "No phone".to_string(),
                },
                tooltip_title: "BlueCall".to_string(),
                tooltip_body: status.summary(),
                attention: !self.book.is_empty(),
                autostart: self.config.autostart,
            })
            .await;
        }
    }

    // ---- telephony ------------------------------------------------------

    async fn on_telephony(&mut self, ev: TelephonyEvent) {
        log_debug!("telephony event: {ev:?}");
        match ev {
            TelephonyEvent::ServiceUp {
                hfp_role_enabled, ..
            } => {
                self.telephony_available = true;
                self.hfp_role = hfp_role_enabled;
                self.refresh_status().await;
            }
            TelephonyEvent::ServiceDown => {
                self.telephony_available = false;
                self.hfp_role = None;
                self.ags.clear();
                // Calls are gone with the service; drop everything.
                let ended: Vec<(String, CallerInfo)> = self
                    .book
                    .all()
                    .filter(|c| c.phase.is_live())
                    .map(|c| (c.path.clone(), c.info.clone()))
                    .collect();
                self.book.clear();
                for (path, caller) in ended {
                    self.close_notification_for(&path).await;
                    if let Some(d) = self.presenter.call_ended(&path, &caller) {
                        self.emit(AppEvent::Pill(d));
                    }
                }
                self.schedule_hide();
                self.refresh_status().await;
            }
            TelephonyEvent::AgAdded {
                path,
                device_object_path,
                address,
                alias,
            } => {
                let mac = device_object_path
                    .as_deref()
                    .and_then(mac_from_bluez_path)
                    .or_else(|| address.as_deref().map(normalize_mac))
                    .filter(|m| m.len() == 12);
                self.ags.insert(path, AgIdent { mac, alias });
                self.refresh_status().await;
            }
            TelephonyEvent::AgRemoved { path } => {
                self.ags.remove(&path);
                self.refresh_status().await;
            }
            TelephonyEvent::CallAdded {
                path,
                state,
                line_identification,
                name,
            } => {
                let number = line_identification.clone();
                let changed = self
                    .book
                    .upsert(&path, state.as_deref(), line_identification, name);
                log_debug!(
                    "call {path}: state={state:?} number={} (changed={changed})",
                    crate::logger::redact_maybe_number(&number)
                );
                self.process_call_changes().await;
            }
            TelephonyEvent::CallRemoved { path } => {
                if let Some(rec) = self.book.get(&path).cloned() {
                    let caller = rec.info.clone();
                    if self.book.remove(&path) {
                        self.close_notification_for(&path).await;
                        if self.shown_call.as_deref() == Some(path.as_str()) {
                            if let Some(d) = self.presenter.call_ended(&path, &caller) {
                                self.emit(AppEvent::Pill(d));
                                self.schedule_hide();
                                self.shown_call = None;
                            }
                        }
                        self.process_call_changes().await;
                    }
                }
            }
            TelephonyEvent::CallPropsChanged {
                path,
                state,
                line_identification,
                name,
            } => {
                let changed = self
                    .book
                    .upsert(&path, state.as_deref(), line_identification, name);
                if changed {
                    log_debug!("call {path}: changed (state={state:?})");
                    self.process_call_changes().await;
                }
            }
        }
        self.update_tray().await;
    }

    /// After any call-book mutation: recompute the pill directive and apply
    /// side effects (notifications, mute restore).
    async fn process_call_changes(&mut self) {
        let (directive, effects) = self.presenter.compute(&self.book);
        if !matches!(directive, UiDirective::Nothing) {
            if let UiDirective::ShowIncoming { call_path, .. } = &directive {
                self.shown_call = Some(call_path.clone());
            } else if let UiDirective::ShowActive { call_path, .. } = &directive {
                self.shown_call = Some(call_path.clone());
            } else if let UiDirective::ShowHeld { call_path, .. } = &directive {
                self.shown_call = Some(call_path.clone());
            }
            self.emit(AppEvent::Pill(directive));
        }

        for effect in effects {
            match effect {
                crate::state::SideEffect::NotifyIncoming { call_path, caller } => {
                    if self.config.notifications_enabled {
                        self.send_incoming_notification(call_path, caller);
                    }
                }
                crate::state::SideEffect::CloseIncomingNotification { call_path } => {
                    self.close_notification_for(&call_path).await;
                }
            }
        }

        let live_now = self.book.has_live();
        if !live_now && self.live_calls_before {
            let actions = self.mute.restore();
            self.apply_mute_actions(actions);
        }
        self.live_calls_before = live_now;

        // Sync the uplink identity for the current phone.
        self.sync_uplink();
        self.emit_mute_state();
    }

    fn sync_uplink(&mut self) {
        let Some(mac) = self.current_phone_mac() else {
            self.mute.clear_uplink();
            return;
        };
        let Some(snap) = &self.audio_snap else {
            self.mute.clear_uplink();
            return;
        };
        if let Some(node) = snap.uplink_node_for_device(&mac) {
            self.mute.set_uplink(&mac, Some(&node.path), node.muted);
        } else {
            self.mute.clear_uplink();
        }
    }

    fn send_incoming_notification(&mut self, call_path: String, caller: CallerInfo) {
        if self.notification_ids.contains_key(&call_path) {
            return; // never duplicate notifications for the same call
        }
        let payload = crate::notify::IncomingNotificationPayload {
            caller_name: caller.display_name(),
            caller_number: caller.number.clone().unwrap_or_default(),
        };
        let conn = self.conn.clone();
        let internal = self.internal_tx.clone();
        tokio::spawn(async move {
            match crate::notify::notify_incoming(&conn, &payload, 0).await {
                Ok(id) => {
                    log_debug!("notification {id} shown for call");
                    let _ = internal.send(Internal::NotificationId { call_path, id });
                }
                Err(e) => log_warn!("notification failed: {e}"),
            }
        });
    }

    async fn close_notification_for(&mut self, call_path: &str) {
        if let Some(id) = self.notification_ids.remove(call_path) {
            crate::notify::close(&self.conn, id).await;
        }
    }

    fn schedule_hide(&mut self) {
        let tx = self.internal_tx.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(1600)).await;
            let _ = tx.send(Internal::HideEnded);
        });
    }

    fn hide_ended_pill(&mut self) {
        if self.presenter.hide_pending() {
            self.presenter.clear_shown();
            self.emit(AppEvent::Pill(UiDirective::Hide));
        }
    }

    // ---- bluez ----------------------------------------------------------

    async fn on_bluez(&mut self, ev: BluezEvent) {
        log_debug!("bluez event: {ev:?}");
        match ev {
            BluezEvent::Down => {
                self.bluez_snap = Default::default();
            }
            _ => {
                if let Some(sys) = &self.bluez_conn {
                    self.bluez_snap = crate::bluez::snapshot_now(sys).await;
                }
            }
        }
        self.sync_uplink();
        self.refresh_status().await;
    }

    // ---- audio ----------------------------------------------------------

    async fn on_audio(&mut self, ev: AudioEvent) {
        match ev {
            AudioEvent::Up => {}
            AudioEvent::Down => {
                self.audio_snap = None;
                self.mute.clear_uplink();
                self.emit_mute_state();
            }
            AudioEvent::SnapshotChanged(snap) => {
                self.audio_snap = Some(snap);
                let mac = self.current_phone_mac();
                if let (Some(mac), Some(snap)) = (mac, &self.audio_snap) {
                    if let Some(node) = snap.uplink_node_for_device(&mac) {
                        // Node (re)appeared: re-apply desired mute if any.
                        let actions = self.mute.reapply(&mac, Some(&node.path), node.muted);
                        if !actions.is_empty() {
                            self.apply_mute_actions(actions);
                        }
                    } else {
                        self.mute.clear_uplink();
                    }
                }
                self.emit_mute_state();
            }
        }
    }

    fn apply_mute_actions(&mut self, actions: Vec<MuteAction>) {
        for action in actions {
            let MuteAction::SetNodeMute { node_path, mute } = action;
            let conn = self.conn.clone();
            let sink = self.sink.clone();
            tokio::spawn(async move {
                match crate::pipewire_audio::set_node_mute(&conn, &node_path, mute).await {
                    Ok(actual) => {
                        log_debug!("mute set to {mute}; node reports {actual}");
                        (sink)(AppEvent::Mute(if actual {
                            MuteState::On
                        } else {
                            MuteState::Off
                        }));
                    }
                    Err(e) => {
                        log_warn!("mute action failed: {e}");
                    }
                }
            });
        }
    }

    fn emit_mute_state(&mut self) {
        let state = if !self.mute.uplink_available() {
            MuteState::Unavailable
        } else {
            match self.mute.actual() {
                Some(true) => MuteState::On,
                Some(false) => MuteState::Off,
                None => MuteState::Off,
            }
        };
        self.emit(AppEvent::Mute(state));
    }

    // ---- notifications --------------------------------------------------

    async fn on_notify(&mut self, ev: NotifyEvent) {
        match ev {
            NotifyEvent::ActionInvoked {
                notification_id,
                action,
            } => {
                // Map notification id → call path.
                let path = self
                    .notification_ids
                    .iter()
                    .find(|(_, id)| **id == notification_id)
                    .map(|(p, _)| p.clone());
                match (action.as_str(), path) {
                    ("answer", Some(path)) => {
                        self.do_call_action(&path, "Answer").await;
                    }
                    ("decline", Some(path)) => {
                        self.do_call_action(&path, "Hangup").await;
                    }
                    _ => {}
                }
            }
            NotifyEvent::Closed { notification_id } => {
                self.notification_ids.retain(|_, id| *id != notification_id);
            }
        }
    }

    // ---- commands -------------------------------------------------------

    async fn on_command(&mut self, cmd: Command) {
        match cmd {
            Command::Answer { call_path } => self.do_call_action(&call_path, "Answer").await,
            Command::Decline { call_path } => self.do_call_action(&call_path, "Hangup").await,
            Command::Hangup { call_path } => self.do_call_action(&call_path, "Hangup").await,
            Command::ToggleMute => {
                let (actions, outcome) = self.mute.toggle();
                match outcome {
                    crate::mute::MuteToggleOutcome::Unavailable => {
                        log_warn!(
                            "mute: no confident HFP uplink identified; refusing to mute anything"
                        );
                        self.emit(AppEvent::Mute(MuteState::Unavailable));
                    }
                    crate::mute::MuteToggleOutcome::NoCall => {}
                    crate::mute::MuteToggleOutcome::Pending => self.apply_mute_actions(actions),
                }
            }
            Command::TestNotification => {
                let conn = self.conn.clone();
                tokio::spawn(async move {
                    if let Err(e) = crate::notify::notify_simple(
                        &conn,
                        "BlueCall test",
                        "If you can read this, notifications work.",
                    )
                    .await
                    {
                        log_warn!("test notification failed: {e}");
                    }
                });
            }
            Command::SetConfig(new_config) => {
                self.apply_config(*new_config).await;
            }
            Command::Quit => {
                crate::set_quitting();
            }
        }
    }

    async fn do_call_action(&mut self, call_path: &str, method: &str) {
        log_debug!("orchestrator: {method} requested on {call_path}");
        match crate::telephony::call_method_on_call(&self.conn, call_path, method).await {
            Ok(()) => log_debug!("called {method} on call"),
            Err(e) => log_warn!("{method} on call failed: {e}"),
        }
    }

    async fn apply_config(&mut self, cfg: Config) {
        let autostart_changed = cfg.autostart != self.config.autostart;
        let pill_disabled = !cfg.pill_enabled && self.config.pill_enabled;
        let exe = std::env::current_exe()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| "/usr/bin/bluecall".to_string());
        self.config = cfg;
        if let Err(e) = self.config.save() {
            log_warn!("config save failed: {e}");
        }
        if autostart_changed {
            match crate::systemd::set_autostart(&self.conn, self.config.autostart, &exe).await {
                Ok(msg) => log_debug!("autostart: {msg}"),
                Err(e) => log_warn!("autostart toggle failed: {e}"),
            }
        }
        if pill_disabled {
            self.emit(AppEvent::Pill(UiDirective::Hide));
        }
        self.emit(AppEvent::Config(Box::new(self.config.clone())));
        self.update_tray().await;
    }

    // ---- tray menu ------------------------------------------------------

    async fn on_menu(&mut self, ev: MenuEvent) -> bool {
        match ev {
            MenuEvent::OpenSettings => {
                self.emit(AppEvent::OpenSettings);
            }
            MenuEvent::TestNotification => self.on_command(Command::TestNotification).await,
            MenuEvent::ToggleAutostart(want) => {
                let mut cfg = self.config.clone();
                cfg.autostart = want;
                self.on_command(Command::SetConfig(Box::new(cfg))).await;
            }
            MenuEvent::Quit => {
                crate::set_quitting();
                return true;
            }
        }
        false
    }
}

/// Build and run the whole core on the current tokio runtime.
///
/// Returns `Ok(())` when the event loop ends (bus death or explicit quit) so
/// the caller can reconnect or exit. Returns `Err` when the session bus cannot
/// be reached at all.
pub async fn start_core(
    sink: Sink,
    cmd_rx: Option<tokio::sync::mpsc::UnboundedReceiver<Command>>,
) -> Result<(), String> {
    let conn = Connection::session().await.map_err(|e| e.to_string())?;
    // BlueZ lives on the system bus; its absence must not kill the app.
    let bluez_conn = match Connection::system().await {
        Ok(c) => Some(c),
        Err(e) => {
            log_warn!("system bus unreachable ({e}); Bluetooth status will be limited");
            None
        }
    };

    let (menu_tx, menu_rx) = tokio::sync::mpsc::unbounded_channel();
    let (tel_tx, tel_rx) = tokio::sync::mpsc::channel::<TelephonyEvent>(128);
    let (blz_tx, blz_rx) = tokio::sync::mpsc::channel::<BluezEvent>(128);
    let (aud_tx, aud_rx) = tokio::sync::mpsc::channel::<AudioEvent>(128);
    let (ntf_tx, ntf_rx) = tokio::sync::mpsc::channel::<NotifyEvent>(128);

    let config = crate::config::Config::load().0;

    // Tray (also serves the dbusmenu).
    let tray = crate::tray::run(conn.clone(), menu_tx).await;

    let (orch, internal_rx) =
        Orchestrator::new(conn.clone(), bluez_conn.clone(), config, sink, Some(tray)).await;

    tokio::spawn(crate::telephony::run_watcher(conn.clone(), tel_tx));
    if let Some(sys) = bluez_conn {
        tokio::spawn(crate::bluez::run_watcher(sys, blz_tx));
    } else {
        // No system bus: emit a Down so the status logic settles.
        let _ = blz_tx.send(BluezEvent::Down).await;
    }
    tokio::spawn(crate::pipewire_audio::run_watcher(conn.clone(), aud_tx));
    tokio::spawn(crate::notify::run_watcher(conn.clone(), ntf_tx));

    let ch = Channels {
        telephony_rx: tel_rx,
        bluez_rx: blz_rx,
        audio_rx: aud_rx,
        notify_rx: ntf_rx,
        cmd_rx: match cmd_rx {
            Some(rx) => rx,
            None => {
                // No UI attached: keep the channel open but empty.
                let (_t, r) = tokio::sync::mpsc::unbounded_channel::<Command>();
                r
            }
        },
        menu_rx,
        internal_rx,
    };
    Orchestrator::run(orch, ch).await;
    log_info!("core event loop ended");
    Ok(())
}
