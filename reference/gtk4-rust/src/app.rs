//! The application shell.
//!
//! It owns the single [`AppState`], feeds every event through the pure
//! reducer and turns the resulting effects into work for the service actors
//! and the two windows. All state changes happen on the GTK main thread; the
//! actors run on a small Tokio runtime (D-Bus) and a dedicated PipeWire
//! thread and only ever talk to the shell through the event channel.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use gtk::glib;
use gtk::prelude::*;
use tokio::sync::mpsc;
use tracing::{debug, info, warn};

use crate::audio::AudioHandle;
use crate::bus::{BusKind, EventSender};
use crate::config::Settings;
use crate::control::{self, Instance};
use crate::core::event::{
    AudioCommand, BluetoothCommand, Effect, Event, PbapCommand, SettingsEffect, TelephonyCommand,
    ToastKind, UiEffect,
};
use crate::core::model::BluetoothStatus;
use crate::core::reducer::reduce;
use crate::core::state::AppState;
use crate::core::time::{Clock, Timestamp};
use crate::notifications::NotificationCommand;
use crate::tray::{TrayHandle, TraySnapshot};
use crate::ui::dialer::DialerWindow;
use crate::ui::overlay::{Backend, Dispatch, FloatingController};

/// How often the call timer is refreshed while a call is connected. Nothing
/// ticks while BlueCall idles.
const TICK_INTERVAL: Duration = Duration::from_millis(500);

/// Options for a simulated run (development builds only).
#[cfg(feature = "sim")]
#[derive(Clone, Debug)]
pub struct SimOptions {
    pub scenario: String,
    /// Directory for screenshots; the run exits when the scenario finishes.
    pub shots: Option<PathBuf>,
}

#[derive(Clone, Debug, Default)]
pub struct Options {
    /// Started by the session (autostart): never opens a window, and exits
    /// quietly when BlueCall already runs.
    pub background: bool,
    #[cfg(feature = "sim")]
    pub sim: Option<SimOptions>,
}

/// One-shot timers. Only the most recently scheduled timer of each kind may
/// fire, so a stale timer can never cut a newer state short.
#[derive(Default)]
struct Timers {
    ended: Cell<u64>,
    dial: Cell<u64>,
    transfer: Cell<u64>,
}

struct App {
    state: Rc<RefCell<AppState>>,
    clock: Clock,
    events: EventSender,
    telephony: mpsc::UnboundedSender<TelephonyCommand>,
    bluetooth: mpsc::UnboundedSender<BluetoothCommand>,
    pbap: mpsc::UnboundedSender<PbapCommand>,
    notifications: mpsc::UnboundedSender<NotificationCommand>,
    audio: AudioHandle,
    tray: TrayHandle,
    overlay: FloatingController,
    dialer: DialerWindow,
    persist: Arc<AtomicBool>,
    settings_path: Option<PathBuf>,
    tray_snapshot: RefCell<Option<TraySnapshot>>,
    tick: RefCell<Option<glib::SourceId>>,
    timers: Rc<Timers>,
    main_loop: glib::MainLoop,
    quitting: Cell<bool>,
}

fn running_as_root() -> bool {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata("/proc/self")
        .map(|meta| meta.uid() == 0)
        .unwrap_or(false)
}

/// Builds the tray's view of the state.
pub fn tray_snapshot(state: &AppState) -> TraySnapshot {
    let status = state.link_status();
    let phone = state.selected_phone();
    let hfp = match status {
        BluetoothStatus::Ready | BluetoothStatus::HfpConnected => "Connected",
        BluetoothStatus::TelephonyUnavailable => "Telephony service unavailable",
        BluetoothStatus::BluetoothUnavailable | BluetoothStatus::NoPairedPhone => "No phone",
        _ => "Not connected",
    }
    .to_string();
    let pbap = match phone {
        None => "No phone".to_string(),
        Some(phone) if !phone.has_pbap() => "Not offered by the phone".to_string(),
        Some(_) => match state.selected_contacts() {
            Some(entry) if entry.loading => "Reading contacts…".to_string(),
            Some(entry) if entry.error.is_some() => "Access refused or failed".to_string(),
            Some(entry) if entry.loaded_at.is_some() => {
                format!("Contacts available ({})", entry.store.len())
            }
            _ => "Offered by the phone".to_string(),
        },
    };
    TraySnapshot {
        status: status.label().to_string(),
        phone: phone.map(|p| p.display_name().to_string()),
        hfp,
        pbap,
        attention: state.calls.values().any(|c| c.state.is_ringing()),
        autostart: state.settings.start_on_login,
    }
}

impl App {
    fn reduced_motion(&self) -> bool {
        !self.state.borrow().animations_enabled()
    }

    /// Applies a batch of events, then renders once.
    fn process(&self, batch: Vec<Event>) {
        let now = self.clock.now();
        for event in batch {
            if matches!(event, Event::QuitRequested) {
                self.quit();
                return;
            }
            let effects = {
                let mut state = self.state.borrow_mut();
                reduce(&mut state, event, now)
            };
            for effect in effects {
                self.apply(effect);
            }
        }
        self.render(now);
    }

    fn apply(&self, effect: Effect) {
        match effect {
            Effect::Telephony(command) => {
                let _ = self.telephony.send(command);
            }
            Effect::Audio(command) => self.audio.send(command),
            Effect::Pbap(command) => {
                let _ = self.pbap.send(command);
            }
            Effect::Bluetooth(command) => {
                let _ = self.bluetooth.send(command);
            }
            Effect::Ui(effect) => self.apply_ui(effect),
            Effect::Settings(effect) => self.apply_settings(effect),
        }
    }

    fn apply_ui(&self, effect: UiEffect) {
        let reduced = self.reduced_motion();
        match effect {
            UiEffect::ShowOverlay => {
                // The panel may have moved since the last call.
                let settings = self.state.borrow().settings.clone();
                self.overlay.configure(&settings);
                // Fill the pill before its first frame.
                self.render_overlay(self.clock.now());
                self.overlay.set_visible(true, reduced);
            }
            UiEffect::HideOverlay => self.overlay.set_visible(false, reduced),
            UiEffect::SetExpanded { expanded } => self.overlay.set_expanded(expanded, reduced),
            UiEffect::ShowDialer { .. } => {
                self.dialer.sync(&self.state.borrow(), self.clock.now());
                self.dialer.show(reduced);
            }
            UiEffect::HideDialer => self.dialer.hide(reduced),
            UiEffect::Toast { message, kind } => self.toast(&message, kind),
            UiEffect::NotifyIncoming { title, number } => {
                let _ = self
                    .notifications
                    .send(NotificationCommand::Incoming { title, number });
            }
            UiEffect::CloseNotification => {
                let _ = self.notifications.send(NotificationCommand::Close);
            }
            UiEffect::ScheduleEndedHide { after_ms } => {
                self.schedule(|t| &t.ended, after_ms, || Event::EndedDisplayElapsed);
            }
            UiEffect::ScheduleDialTimeout { after_ms } => {
                self.schedule(|t| &t.dial, after_ms, || Event::DialTimedOut);
            }
            UiEffect::ScheduleTransferTimeout { after_ms } => {
                self.schedule(|t| &t.transfer, after_ms, || Event::TransferTimedOut);
            }
        }
    }

    fn schedule(&self, select: fn(&Timers) -> &Cell<u64>, after_ms: u64, event: fn() -> Event) {
        let counter = select(&self.timers);
        let generation = counter.get() + 1;
        counter.set(generation);
        let timers = self.timers.clone();
        let events = self.events.clone();
        glib::timeout_add_local_once(Duration::from_millis(after_ms), move || {
            if select(&timers).get() == generation {
                let _ = events.try_send(event());
            }
        });
    }

    fn apply_settings(&self, effect: SettingsEffect) {
        match effect {
            SettingsEffect::Save(settings) => {
                self.persist
                    .store(settings.persist_cache, Ordering::Relaxed);
                self.overlay.configure(&settings);
                match &self.settings_path {
                    Some(path) => {
                        if let Err(err) = settings.save(path) {
                            warn!(%err, "cannot save the settings");
                            self.toast("Settings could not be saved", ToastKind::Warning);
                        }
                    }
                    None => debug!("no configuration directory; settings stay in memory"),
                }
            }
            SettingsEffect::SetAutostart { enabled } => {
                if let Err(err) = crate::autostart::set_enabled(enabled) {
                    warn!(%err, "cannot change the autostart entry");
                    self.toast("Start on login could not be changed", ToastKind::Warning);
                }
            }
        }
    }

    /// Shows a message wherever the user is looking. With no BlueCall window
    /// on screen there is nothing to attach it to, so it is dropped (and not
    /// logged: messages may mention numbers).
    fn toast(&self, message: &str, kind: ToastKind) {
        if self.dialer.is_visible() {
            self.dialer.toast(message, kind);
        } else if self.overlay.is_visible() {
            self.overlay.toast(message, kind);
        }
    }

    fn render_overlay(&self, now: Timestamp) {
        let state = self.state.borrow();
        // Derived from the state after every event rather than toggled by
        // individual transitions, so no way of ending a call can leave the
        // outside-click surface behind.
        self.overlay
            .set_outside_click_capture(state.overlay_captures_outside_clicks());
        if let Some(view) = state.call_view(now) {
            self.overlay.update(&view, &state, now);
        }
    }

    fn render(&self, now: Timestamp) {
        self.render_overlay(now);
        let ticking = {
            let state = self.state.borrow();
            if self.dialer.is_visible() {
                self.dialer.sync(&state, now);
            }
            let snapshot = tray_snapshot(&state);
            let mut last = self.tray_snapshot.borrow_mut();
            if last.as_ref() != Some(&snapshot) {
                self.tray.update(snapshot.clone());
                *last = Some(snapshot);
            }
            state.calls.values().any(|c| c.state.is_connected())
        };
        self.set_ticking(ticking);
    }

    /// Runs the call timer only while a call is connected.
    fn set_ticking(&self, ticking: bool) {
        let mut tick = self.tick.borrow_mut();
        match (ticking, tick.is_some()) {
            (true, false) => {
                let events = self.events.clone();
                let clock = self.clock;
                *tick = Some(glib::timeout_add_local(TICK_INTERVAL, move || {
                    let _ = events.try_send(Event::Tick(clock.now()));
                    glib::ControlFlow::Continue
                }));
            }
            (false, true) => {
                if let Some(source) = tick.take() {
                    source.remove();
                }
            }
            _ => {}
        }
    }

    fn quit(&self) {
        if self.quitting.replace(true) {
            return;
        }
        info!("quitting");
        // Never leave the phone's microphone path muted behind us.
        if self.state.borrow().mute.muted {
            self.audio.send(AudioCommand::SetMute { muted: false });
        }
        let _ = self.notifications.send(NotificationCommand::Close);
        self.set_ticking(false);
        self.main_loop.quit();
    }
}

/// Reports whether the floating controller can be shown in this session.
fn overlay_capability(backend: Backend) -> (bool, String) {
    let wayland = gtk::gdk::Display::default()
        .map(|display| display.backend().is_wayland())
        .unwrap_or(false);
    match (backend, wayland) {
        (Backend::LayerShell, _) | (Backend::X11, false) => (true, String::new()),
        (Backend::X11, true) => (
            false,
            "This Wayland compositor does not offer the layer-shell protocol, so a window cannot \
             be pinned to the screen corner. Incoming calls are shown as notifications instead."
                .to_string(),
        ),
    }
}

/// Runs BlueCall until it is asked to quit. Returns the process exit code.
pub fn run(options: Options) -> i32 {
    #[cfg(not(feature = "sim"))]
    if running_as_root() {
        eprintln!("bluecall: refusing to run as root; start it as your normal desktop user");
        return 1;
    }
    #[cfg(feature = "sim")]
    let _ = running_as_root;

    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("bluecall-io")
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(err) => {
            eprintln!("bluecall: cannot start the I/O runtime: {err}");
            return 1;
        }
    };
    let (events, events_rx) = async_channel::unbounded::<Event>();

    // Single instance. A second explicit launch opens the dialer of the
    // running instance; a second background launch does nothing.
    let _control = match runtime.block_on(control::acquire(events.clone())) {
        Instance::Primary(conn) => Some(conn),
        Instance::AlreadyRunning => {
            if options.background {
                return 0;
            }
            return match runtime.block_on(control::send(control::Request::ShowDialer { tab: None }))
            {
                Ok(()) => 0,
                Err(err) => {
                    eprintln!("bluecall: {err}");
                    1
                }
            };
        }
        Instance::NoBus(reason) => {
            warn!(%reason, "no session bus yet; continuing without remote control");
            None
        }
    };

    if let Err(err) = gtk::init() {
        eprintln!("bluecall: cannot open the display: {err}");
        return 1;
    }
    crate::ui::widgets::install_css();

    // Simulated services must exist before the actors look for them.
    #[cfg(feature = "sim")]
    let sim_services = match &options.sim {
        Some(_) => match runtime.block_on(sim::start()) {
            Ok(services) => Some(services),
            Err(err) => {
                eprintln!("bluecall: cannot start the simulated services: {err}");
                return 1;
            }
        },
        None => None,
    };

    // --- settings
    let settings_path = crate::config::settings_path();
    let mut settings = match &settings_path {
        Some(path) => {
            let (settings, warning) = Settings::load_layered(
                path,
                std::path::Path::new(crate::config::SYSTEM_DEFAULTS_PATH),
            );
            if let Some(warning) = warning {
                warn!("{warning}");
            }
            settings
        }
        None => Settings::default(),
    };
    settings.start_on_login = crate::autostart::is_enabled();
    let persist = Arc::new(AtomicBool::new(settings.persist_cache));

    let state = Rc::new(RefCell::new(AppState {
        settings: settings.clone(),
        ..AppState::default()
    }));
    let clock = Clock::new();

    // --- actors
    let guard = runtime.enter();
    let session = crate::bus::supervise(BusKind::Session);
    let system = crate::bus::supervise(BusKind::System);
    let telephony = crate::telephony::spawn(session.clone(), events.clone(), clock);
    let bluetooth = crate::bluetooth::spawn(system.clone(), events.clone());
    let pbap = crate::pbap::spawn(session.clone(), events.clone(), persist.clone());
    let notifications = crate::notifications::spawn(session.clone(), events.clone());
    crate::portal::spawn(session.clone(), events.clone());
    crate::power::spawn(system, events.clone());
    let tray = crate::tray::spawn(events.clone());
    drop(guard);
    let audio = crate::audio::spawn(events.clone());

    // --- interface
    let dispatch: Dispatch = {
        let events = events.clone();
        Rc::new(move |event| {
            let _ = events.try_send(event);
        })
    };
    let overlay = FloatingController::new(dispatch.clone());
    overlay.configure(&settings);
    let diagnostics: Rc<dyn Fn() -> String> = {
        let state = state.clone();
        Rc::new(move || match state.try_borrow() {
            Ok(state) => crate::diagnostics::summary(&state),
            Err(_) => String::new(),
        })
    };
    let dialer = DialerWindow::new(dispatch.clone(), diagnostics);

    let (supported, reason) = overlay_capability(overlay.backend());
    info!(
        backend = overlay.backend().label(),
        supported, "floating controller"
    );
    dispatch(Event::OverlayCapabilityChanged { supported, reason });

    let main_loop = glib::MainLoop::new(None, false);
    let app = Rc::new(App {
        state,
        clock,
        events: events.clone(),
        telephony,
        bluetooth,
        pbap,
        notifications,
        audio,
        tray,
        overlay,
        dialer,
        persist,
        settings_path,
        tray_snapshot: RefCell::new(None),
        tick: RefCell::new(None),
        timers: Rc::new(Timers::default()),
        main_loop: main_loop.clone(),
        quitting: Cell::new(false),
    });

    // Monitors coming and going move the controller's corner.
    if let Some(display) = gtk::gdk::Display::default() {
        let weak = Rc::downgrade(&app);
        display.monitors().connect_items_changed(move |_, _, _, _| {
            if let Some(app) = weak.upgrade() {
                let settings = app.state.borrow().settings.clone();
                app.overlay.configure(&settings);
            }
        });
    }

    // SIGINT / SIGTERM end the session cleanly.
    {
        use tokio::signal::unix::{signal, SignalKind};
        let events = events.clone();
        runtime.spawn(async move {
            let (Ok(mut interrupt), Ok(mut terminate)) = (
                signal(SignalKind::interrupt()),
                signal(SignalKind::terminate()),
            ) else {
                return;
            };
            tokio::select! {
                _ = interrupt.recv() => {}
                _ = terminate.recv() => {}
            }
            let _ = events.try_send(Event::QuitRequested);
        });
    }

    // The event pump: everything the actors and the interface report.
    {
        let app = app.clone();
        glib::MainContext::default().spawn_local(async move {
            while let Ok(event) = events_rx.recv().await {
                let mut batch = vec![event];
                while batch.len() < 256 {
                    match events_rx.try_recv() {
                        Ok(more) => batch.push(more),
                        Err(_) => break,
                    }
                }
                app.process(batch);
                if app.quitting.get() {
                    break;
                }
            }
        });
    }

    #[cfg(feature = "sim")]
    if let (Some(sim_options), Some(services)) = (&options.sim, sim_services) {
        sim::drive(&app, &runtime, services, sim_options, dispatch.clone());
    }
    let _ = &dispatch;

    info!(version = env!("CARGO_PKG_VERSION"), "BlueCall is running");
    main_loop.run();

    // Give the unmute and the notification close a moment to go out, then
    // stop the audio thread and the runtime.
    std::thread::sleep(Duration::from_millis(120));
    drop(app);
    runtime.shutdown_timeout(Duration::from_millis(500));
    0
}

/// Development-only glue between the application and the simulated phone.
#[cfg(feature = "sim")]
mod sim {
    use super::*;
    use crate::sim::bluez::{DeviceData, MockBluez};
    use crate::sim::obex::MockObex;
    use crate::sim::scenario;
    use crate::sim::telephony::MockTelephony;

    pub struct Services {
        pub telephony: MockTelephony,
        pub _bluez: MockBluez,
        pub _obex: MockObex,
    }

    /// Starts the stand-ins for BlueZ, obexd and PipeWire's telephony service
    /// on the buses of a private test session.
    pub async fn start() -> zbus::Result<Services> {
        let bluez = MockBluez::start_on_system_bus().await?;
        let adapter = bluez.add_adapter("hci0", "00:11:22:33:44:55").await?;
        let mut phone = DeviceData::phone(scenario::ADDRESS);
        phone.connected = true;
        bluez.add_device(&adapter, phone).await?;
        let obex = MockObex::start_on_session_bus().await?;
        scenario::populate_phonebooks(&obex);
        let telephony = MockTelephony::start_on_session_bus().await?;
        Ok(Services {
            telephony,
            _bluez: bluez,
            _obex: obex,
        })
    }

    pub fn drive(
        app: &Rc<App>,
        runtime: &tokio::runtime::Runtime,
        services: Services,
        options: &SimOptions,
        dispatch: Dispatch,
    ) {
        warn!("SIMULATION: calls, contacts and the phone are not real");
        if let Some(dir) = &options.shots {
            let _ = std::fs::create_dir_all(dir);
        }
        let shots = options.shots.clone();
        let weak = Rc::downgrade(app);
        let shot: Rc<dyn Fn(&str)> = Rc::new(move |name: &str| {
            let (Some(dir), Some(app)) = (&shots, weak.upgrade()) else {
                return;
            };
            if app.overlay.is_visible() {
                let path = dir.join(format!("{name}-controller.png"));
                if let Err(err) = crate::sim::shots::capture(app.overlay.window(), &path) {
                    warn!(%err, "controller screenshot failed");
                }
            }
            if app.dialer.is_visible() {
                let path = dir.join(format!("{name}-dialer.png"));
                if let Err(err) = crate::sim::shots::capture(app.dialer.window(), &path) {
                    warn!(%err, "dialer screenshot failed");
                }
            }
            crate::sim::shots::capture_screen(&dir.join(format!("{name}-screen.png")));
        });
        let done: Box<dyn FnOnce()> = if options.shots.is_some() {
            let dispatch = dispatch.clone();
            Box::new(move || dispatch(Event::QuitRequested))
        } else {
            Box::new(|| {})
        };
        let contact_id: crate::sim::scenario::ContactLookup = {
            let weak = Rc::downgrade(app);
            Rc::new(move |name: &str| {
                let app = weak.upgrade()?;
                let state = app.state.borrow();
                let entry = state.selected_contacts()?;
                entry
                    .store
                    .iter()
                    .find(|contact| contact.display_name == name)
                    .map(|contact| contact.id.clone())
            })
        };
        // The simulated services stay up for the rest of the process.
        let services: &'static Services = Box::leak(Box::new(services));
        scenario::run(
            runtime.handle().clone(),
            services.telephony.clone(),
            &options.scenario,
            scenario::Hooks {
                dispatch,
                shot,
                contact_id,
                done,
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::model::{AdapterInfo, PhoneInfo, HFP_AG_UUID, PBAP_PSE_UUID};

    #[test]
    fn tray_snapshot_reflects_the_link_state() {
        let mut state = AppState::default();
        let snapshot = tray_snapshot(&state);
        assert_eq!(snapshot.status, "Bluetooth unavailable");
        assert_eq!(snapshot.phone, None);
        assert_eq!(snapshot.hfp, "No phone");
        assert!(!snapshot.attention);

        state.bluez_available = true;
        state.adapters.insert(
            "/org/bluez/hci0".into(),
            AdapterInfo {
                path: "/org/bluez/hci0".into(),
                address: "00:11:22:33:44:55".into(),
                name: None,
                alias: None,
                powered: true,
            },
        );
        state.phones.insert(
            "AA:BB:CC:DD:EE:FF".into(),
            PhoneInfo {
                address: "AA:BB:CC:DD:EE:FF".into(),
                name: Some("Pixel".into()),
                alias: None,
                icon: Some("phone".into()),
                paired: true,
                trusted: true,
                connected: false,
                uuids: vec![HFP_AG_UUID.into(), PBAP_PSE_UUID.into()],
                path: "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF".into(),
            },
        );
        let snapshot = tray_snapshot(&state);
        assert_eq!(snapshot.phone.as_deref(), Some("Pixel"));
        assert_eq!(snapshot.hfp, "Not connected");
        assert_eq!(snapshot.pbap, "Offered by the phone");
        // Nothing claims readiness before HFP is verified.
        assert_ne!(snapshot.status, "Ready");
    }
}
