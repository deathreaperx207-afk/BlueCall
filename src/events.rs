//! Events and commands flowing between the D-Bus watchers, the orchestrator and the UI.

use crate::config::Config;
use crate::state::{CallerInfo, UiDirective};

/// A phone (paired BlueZ device with a Hands-Free/Headset capability).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneInfo {
    /// Normalized Bluetooth MAC (lowercase hex, no separators).
    pub mac: String,
    pub alias: String,
    pub connected: bool,
    /// Human display name: alias if present, else MAC.
    pub display_name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HfpState {
    /// BlueZ adapter missing / bluetooth off.
    AdapterMissing,
    /// No paired device advertises a Hands-Free role.
    NoHfpPaired,
    /// Phone paired but not connected at all.
    PhoneDisconnected,
    /// Phone connected over e.g. A2DP but HFP profile not connected.
    HfpDisconnected,
    /// HFP profile connected (telephony AudioGateway visible).
    HfpConnected,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkStatus {
    /// Is org.pipewire.Telephony on the session bus?
    pub telephony_service: bool,
    /// Does its Manager say the HF role is enabled?
    pub hfp_role_enabled: Option<bool>,
    pub hfp: HfpState,
    pub phone: Option<PhoneInfo>,
}

impl LinkStatus {
    pub fn summary(&self) -> String {
        if !self.telephony_service {
            return "Telephony service unavailable".to_string();
        }
        match &self.phone {
            Some(p) => match self.hfp {
                HfpState::HfpConnected => format!("Ready — {}", p.display_name),
                HfpState::HfpDisconnected => {
                    format!("{} paired — calls profile not connected", p.display_name)
                }
                HfpState::PhoneDisconnected => format!("{} not connected", p.display_name),
                _ => "Paired phone not connected".to_string(),
            },
            None => match self.hfp {
                HfpState::AdapterMissing => "Bluetooth unavailable".to_string(),
                HfpState::NoHfpPaired => "Phone not paired".to_string(),
                _ => "Phone not paired".to_string(),
            },
        }
    }

    pub fn ready(&self) -> bool {
        self.telephony_service && self.hfp == HfpState::HfpConnected
    }
}

/// One event produced by the PipeWire Telephony watcher.
#[derive(Debug, Clone)]
pub enum TelephonyEvent {
    ServiceUp {
        hfp_role_enabled: Option<bool>,
        codecs: Vec<String>,
    },
    ServiceDown,
    AgAdded {
        path: String,
        /// BlueZ device object path, when the AG exports one (preferred identification).
        device_object_path: Option<String>,
        address: Option<String>,
        alias: Option<String>,
    },
    AgRemoved {
        path: String,
    },
    CallAdded {
        path: String,
        state: Option<String>,
        line_identification: Option<String>,
        name: Option<String>,
    },
    CallRemoved {
        path: String,
    },
    CallPropsChanged {
        path: String,
        state: Option<String>,
        line_identification: Option<String>,
        name: Option<String>,
    },
}

/// One event from the BlueZ watcher.
#[derive(Debug, Clone)]
pub enum BluezEvent {
    Up,
    Down,
    AdapterAdded,
    AdapterRemoved,
    DevicesChanged,
}

/// One event from the PipeWire audio-graph watcher.
#[derive(Debug, Clone)]
pub enum AudioEvent {
    Up,
    Down,
    SnapshotChanged(std::sync::Arc<crate::pipewire_audio::AudioSnapshot>),
}

/// Events from org.freedesktop.Notifications.
#[derive(Debug, Clone)]
pub enum NotifyEvent {
    ActionInvoked {
        notification_id: u32,
        action: String,
    },
    Closed {
        notification_id: u32,
    },
}

/// Everything the orchestrator can tell the UI/tray layer.
#[derive(Debug, Clone)]
pub enum AppEvent {
    Pill(UiDirective),
    Status(LinkStatus),
    /// Actual mute state of the HFP uplink node (after verification).
    Mute(MuteState),
    /// Config changed (position, pill visibility, autostart, ...).
    Config(Box<crate::config::Config>),
    /// User asked (via tray) to open the settings window.
    OpenSettings,
    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MuteState {
    /// We could not identify an HFP uplink confidently.
    Unavailable,
    Off,
    On,
}

impl MuteState {
    pub fn is_on(self) -> bool {
        matches!(self, MuteState::On)
    }
}

/// Commands from UI/tray into the core.
#[derive(Debug, Clone)]
pub enum Command {
    Answer { call_path: String },
    Decline { call_path: String },
    Hangup { call_path: String },
    ToggleMute,
    TestNotification,
    SetConfig(Box<Config>),
    Quit,
}

/// Convenience: display name for a caller.
pub fn caller_display(c: &CallerInfo) -> String {
    c.display_name()
}
