//! Events flowing into the state machine and the effects it asks the shell to
//! perform. Both are plain data so the reducer stays pure and testable.

use serde::{Deserialize, Serialize};

use crate::config::Settings;
use crate::contacts::Contact;
use crate::core::model::{AdapterInfo, AudioStatus, CallInfo, GatewayInfo, PhoneInfo};
use crate::core::time::Timestamp;
use crate::recents::{CallRecord, RecentsFilter};

/// Sections of the full dialer window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DialerTab {
    #[default]
    Keypad,
    Recents,
    Contacts,
    Settings,
}

impl DialerTab {
    pub fn label(self) -> &'static str {
        match self {
            DialerTab::Keypad => "Keypad",
            DialerTab::Recents => "Recents",
            DialerTab::Contacts => "Contacts",
            DialerTab::Settings => "Settings",
        }
    }
}

/// Severity of a transient message shown in the dialer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Warning,
    Error,
}

/// A call-control request that failed at the D-Bus level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallOperation {
    Answer,
    Hangup,
    HoldAndAnswer,
    Dial,
    SendTones,
    Transfer,
}

/// Everything that can change application state.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    // --- Bluetooth (BlueZ, system bus) ---
    BluezAvailability {
        available: bool,
    },
    AdapterChanged(AdapterInfo),
    AdapterRemoved {
        path: String,
    },
    PhoneChanged(PhoneInfo),
    PhoneRemoved {
        address: String,
    },

    // --- Telephony (PipeWire, session bus) ---
    TelephonyAvailability {
        available: bool,
        api_ok: bool,
        note: String,
    },
    GatewayChanged(GatewayInfo),
    GatewayRemoved {
        path: String,
    },
    CallAdded(CallInfo),
    CallChanged(CallInfo),
    CallRemoved {
        path: String,
    },
    CallOperationFailed {
        op: CallOperation,
        error: String,
    },
    DialAccepted {
        gateway: String,
        number: String,
    },
    DialTimedOut,

    // --- Audio graph (PipeWire) ---
    AudioStatusChanged(AudioStatus),
    AudioCommandFailed {
        operation: String,
        error: String,
    },

    // --- Call audio transfer ---
    TransferTimedOut,

    // --- Phonebook (OBEX PBAP) ---
    ContactsLoaded {
        address: String,
        contacts: Vec<Contact>,
        from_cache: bool,
    },
    ContactsFailed {
        address: String,
        error: String,
    },
    RecentsLoaded {
        address: String,
        records: Vec<CallRecord>,
        notes: Vec<String>,
    },
    RecentsFailed {
        address: String,
        error: String,
    },
    CacheCleared,

    // --- User intent: floating controller ---
    OverlayToggleRequested,
    OverlayExpandRequested,
    OverlayCollapseRequested,
    UserAnswer,
    UserDecline,
    UserHangup,
    UserMuteToggled,
    UserTransferToggled,

    // --- User intent: dialer ---
    DialerToggleRequested,
    DialerShown {
        tab: Option<DialerTab>,
    },
    DialerHidden,
    DialerTabChanged(DialerTab),
    DialerInputChanged {
        input: String,
    },
    UserDial {
        number: String,
    },
    /// A keypad key was pressed (digits, `+`, `*`, `#`).
    DialerKeyPressed {
        key: char,
    },
    /// The keypad's backspace key.
    DialerBackspace,
    /// The keypad's call / end-call button.
    DialerCallPressed,
    UserDtmf {
        tone: char,
    },
    RecentsFilterChanged(RecentsFilter),
    /// Free-text search in the contacts list.
    ContactsQueryChanged {
        query: String,
    },
    /// Free-text search in the call history.
    RecentsQueryChanged {
        query: String,
    },
    /// Open a contact's details (`None` closes them).
    ContactOpened {
        id: Option<String>,
    },
    ContactsRequested {
        refresh: bool,
    },
    RecentsRequested {
        refresh: bool,
    },
    ClearCacheRequested,

    // --- Settings and system ---
    SettingsChanged(Settings),
    ReducedMotionChanged {
        enabled: bool,
    },
    OverlayCapabilityChanged {
        supported: bool,
        reason: String,
    },
    SystemResumed,
    /// The user toggled "Start on login" (tray or settings).
    AutostartToggled,
    /// The application should exit.
    QuitRequested,

    // --- Timers ---
    EndedDisplayElapsed,
    Tick(Timestamp),
}

/// Requests for the telephony actor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TelephonyCommand {
    Answer {
        gateway: String,
        path: String,
    },
    Hangup {
        gateway: String,
        path: String,
    },
    HoldAndAnswer {
        gateway: String,
    },
    ReleaseAndAnswer {
        gateway: String,
    },
    HangupAll {
        gateway: String,
    },
    Dial {
        gateway: String,
        number: String,
    },
    SendTones {
        gateway: String,
        tones: String,
    },
    /// `AudioGatewayTransport1.RejectSCO`
    SetRejectSco {
        gateway: String,
        reject: bool,
    },
    /// `AudioGatewayTransport1.Activate()`
    ActivateTransport {
        gateway: String,
    },
    /// Re-read gateways and calls.
    Refresh,
}

/// Requests for the PipeWire audio actor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AudioCommand {
    /// Report the graph again.
    Refresh,
    /// Track the HFP nodes of this phone (or stop tracking with `None`).
    WatchPhone {
        address: Option<String>,
    },
    /// A call with audio is in progress (or has ended) on this phone.
    SetCallActive {
        address: String,
        active: bool,
        manage_routing: bool,
    },
    SetMute {
        muted: bool,
    },
    /// Release the HFP audio transport so the phone takes the audio back.
    SuspendHfp {
        address: String,
    },
    /// Start HFP nodes that are still present but suspended.
    ResumeHfp {
        address: String,
    },
}

/// Requests for the PBAP actor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PbapCommand {
    LoadContacts { address: String, refresh: bool },
    LoadRecents { address: String, refresh: bool },
    ClearCache,
}

/// Requests for the Bluetooth actor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BluetoothCommand {
    Refresh,
}

/// Things the UI layer must do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UiEffect {
    ShowOverlay,
    HideOverlay,
    SetExpanded {
        expanded: bool,
    },
    ShowDialer {
        tab: Option<DialerTab>,
    },
    HideDialer,
    Toast {
        message: String,
        kind: ToastKind,
    },
    NotifyIncoming {
        title: String,
        number: Option<String>,
    },
    CloseNotification,
    ScheduleEndedHide {
        after_ms: u64,
    },
    ScheduleDialTimeout {
        after_ms: u64,
    },
    ScheduleTransferTimeout {
        after_ms: u64,
    },
}

/// Things the settings layer must do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettingsEffect {
    Save(Settings),
    SetAutostart { enabled: bool },
}

/// A side effect produced by the reducer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    Telephony(TelephonyCommand),
    Audio(AudioCommand),
    Pbap(PbapCommand),
    Bluetooth(BluetoothCommand),
    Ui(UiEffect),
    Settings(SettingsEffect),
}
