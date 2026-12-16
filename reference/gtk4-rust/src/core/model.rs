//! Domain models shared by the services, the reducer and the UI.

use std::fmt;

use crate::core::time::Timestamp;

/// Hands-Free Audio Gateway — the role an Android phone advertises for calls.
pub const HFP_AG_UUID: &str = "0000111f-0000-1000-8000-00805f9b34fb";
/// Headset Audio Gateway — older voice profile, call control is HFP-only.
pub const HSP_AG_UUID: &str = "00001112-0000-1000-8000-00805f9b34fb";
/// Phonebook Access Profile (server side, i.e. the phone).
pub const PBAP_PSE_UUID: &str = "00001130-0000-1000-8000-00805f9b34fb";

/// Bluetooth addresses are compared case-insensitively.
pub fn normalize_address(address: &str) -> String {
    address.trim().to_ascii_uppercase()
}

/// Call states defined by `org.pipewire.Telephony.Call1`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CallState {
    Incoming,
    Waiting,
    Dialing,
    Alerting,
    Active,
    Held,
    Disconnected,
}

impl CallState {
    pub fn from_dbus(value: &str) -> Option<Self> {
        Some(match value.trim().to_ascii_lowercase().as_str() {
            "incoming" => CallState::Incoming,
            "waiting" => CallState::Waiting,
            "dialing" => CallState::Dialing,
            "alerting" => CallState::Alerting,
            "active" => CallState::Active,
            "held" => CallState::Held,
            "disconnected" => CallState::Disconnected,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            CallState::Incoming => "incoming",
            CallState::Waiting => "waiting",
            CallState::Dialing => "dialing",
            CallState::Alerting => "alerting",
            CallState::Active => "active",
            CallState::Held => "held",
            CallState::Disconnected => "disconnected",
        }
    }

    /// An unanswered call that is ringing on the phone.
    pub fn is_ringing(self) -> bool {
        matches!(self, CallState::Incoming | CallState::Waiting)
    }

    /// A call this device placed that has not been answered yet.
    pub fn is_outgoing(self) -> bool {
        matches!(self, CallState::Dialing | CallState::Alerting)
    }

    /// A call with an established audio path.
    pub fn is_connected(self) -> bool {
        matches!(self, CallState::Active | CallState::Held)
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, CallState::Disconnected)
    }
}

impl fmt::Display for CallState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A call object as reported by the telephony service.
#[derive(Clone, Debug, PartialEq)]
pub struct CallInfo {
    /// D-Bus object path, unique for the lifetime of the gateway connection.
    pub path: String,
    /// Object path of the audio gateway (phone) that owns the call.
    pub gateway: String,
    pub state: CallState,
    /// `LineIdentification`: CLIP for incoming calls, dialed number / COLP for
    /// outgoing ones. `None` when the network supplied nothing.
    pub line_identification: Option<String>,
    /// `Name`: caller name delivered by the network (CNAP), if any.
    pub name: Option<String>,
    /// `IncomingLine`: which of our numbers was dialled, when provided.
    pub incoming_line: Option<String>,
    pub multiparty: bool,
    pub first_seen: Timestamp,
    /// When the call first became `active`; drives the call timer.
    pub active_since: Option<Timestamp>,
}

impl CallInfo {
    /// Returns a copy with empty strings normalised to `None`.
    pub fn sanitized(mut self) -> Self {
        fn clean(value: Option<String>) -> Option<String> {
            value
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        }
        self.line_identification = clean(self.line_identification);
        self.name = clean(self.name);
        self.incoming_line = clean(self.incoming_line);
        self
    }

    /// True when the two calls carry the same network-provided data.
    pub fn same_content(&self, other: &CallInfo) -> bool {
        self.path == other.path
            && self.gateway == other.gateway
            && self.state == other.state
            && self.line_identification == other.line_identification
            && self.name == other.name
            && self.incoming_line == other.incoming_line
            && self.multiparty == other.multiparty
    }
}

/// What the phone told us about the remote party.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallerId {
    /// A number and/or a network-provided name.
    Known {
        number: Option<String>,
        name: Option<String>,
    },
    /// The network withheld the caller identity (CLIR / "withheld").
    Withheld,
    /// Nothing at all was provided.
    Unknown,
}

impl CallerId {
    /// Interprets the raw HFP properties.
    ///
    /// PipeWire documents a special `withheld` value for `LineIdentification`
    /// when the network refuses to send caller ID.
    pub fn from_hfp(line_identification: Option<&str>, name: Option<&str>) -> Self {
        let line = line_identification.map(str::trim).filter(|v| !v.is_empty());
        let name = name.map(str::trim).filter(|v| !v.is_empty());
        match line {
            Some(value) if value.eq_ignore_ascii_case("withheld") => CallerId::Withheld,
            Some(number) => CallerId::Known {
                number: Some(number.to_string()),
                name: name.map(str::to_string),
            },
            None if name.is_some() => CallerId::Known {
                number: None,
                name: name.map(str::to_string),
            },
            None => CallerId::Unknown,
        }
    }

    pub fn number(&self) -> Option<&str> {
        match self {
            CallerId::Known { number, .. } => number.as_deref(),
            _ => None,
        }
    }

    pub fn name(&self) -> Option<&str> {
        match self {
            CallerId::Known { name, .. } => name.as_deref(),
            _ => None,
        }
    }
}

/// Audio transport states of `org.pipewire.Telephony.AudioGatewayTransport1`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TransportState {
    #[default]
    Unknown,
    Error,
    Idle,
    Pending,
    Active,
}

impl TransportState {
    pub fn from_dbus(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "error" => TransportState::Error,
            "idle" => TransportState::Idle,
            "pending" => TransportState::Pending,
            "active" => TransportState::Active,
            _ => TransportState::Unknown,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            TransportState::Unknown => "unknown",
            TransportState::Error => "error",
            TransportState::Idle => "idle",
            TransportState::Pending => "pending",
            TransportState::Active => "active",
        }
    }
}

/// A connected audio gateway (an Android phone's HFP AG).
#[derive(Clone, Debug, PartialEq)]
pub struct GatewayInfo {
    pub path: String,
    /// Bluetooth address of the phone, normalised to upper case.
    pub address: String,
    pub transport_state: TransportState,
    pub codec: Option<u8>,
    /// `RejectSCO`: when set, the phone cannot establish call audio with us.
    pub reject_sco: bool,
    /// Whether the gateway implements `AudioGatewayTransport1` (PipeWire ≥ 1.4).
    pub has_transport_interface: bool,
    pub speaker_volume: u8,
    pub microphone_volume: u8,
}

/// A paired Bluetooth device that can act as a phone.
#[derive(Clone, Debug, PartialEq)]
pub struct PhoneInfo {
    pub address: String,
    pub name: Option<String>,
    pub alias: Option<String>,
    pub icon: Option<String>,
    pub paired: bool,
    pub trusted: bool,
    pub connected: bool,
    pub uuids: Vec<String>,
    /// Device object path (kept so the UI can request a refresh).
    pub path: String,
}

impl PhoneInfo {
    pub fn has_uuid(&self, uuid: &str) -> bool {
        self.uuids.iter().any(|u| u.eq_ignore_ascii_case(uuid))
    }

    /// The phone advertises the Hands-Free Audio Gateway role.
    pub fn has_hfp(&self) -> bool {
        self.has_uuid(HFP_AG_UUID)
    }

    pub fn has_hsp(&self) -> bool {
        self.has_uuid(HSP_AG_UUID)
    }

    pub fn has_pbap(&self) -> bool {
        self.has_uuid(PBAP_PSE_UUID)
    }

    /// Best human-readable label for the device.
    pub fn display_name(&self) -> String {
        self.alias
            .clone()
            .or_else(|| self.name.clone())
            .unwrap_or_else(|| self.address.clone())
    }
}

/// A local Bluetooth adapter.
#[derive(Clone, Debug, PartialEq)]
pub struct AdapterInfo {
    pub path: String,
    pub address: String,
    pub name: Option<String>,
    pub alias: Option<String>,
    pub powered: bool,
}

impl AdapterInfo {
    pub fn display_name(&self) -> String {
        self.alias
            .clone()
            .or_else(|| self.name.clone())
            .unwrap_or_else(|| self.address.clone())
    }
}

/// The user-visible connection state of the whole Bluetooth call stack.
///
/// The states are deliberately distinct: BlueCall never claims the phone is
/// ready until an HFP audio gateway object actually exists for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BluetoothStatus {
    /// No Bluetooth adapter, or BlueZ is not running.
    BluetoothUnavailable,
    /// Adapter present but no paired phone that offers HFP.
    NoPairedPhone,
    /// A phone is paired but not connected over Bluetooth.
    PhonePaired,
    /// The phone is connected but its HFP profile is not (e.g. "Calls" is off).
    HfpDisconnected,
    /// PipeWire's telephony service is not available on the session bus.
    TelephonyUnavailable,
    /// HFP is connected: the phone exposed an audio gateway.
    HfpConnected,
    /// HFP connected and the telephony service is healthy.
    Ready,
}

impl BluetoothStatus {
    pub fn label(self) -> &'static str {
        match self {
            BluetoothStatus::BluetoothUnavailable => "Bluetooth unavailable",
            BluetoothStatus::NoPairedPhone => "No paired phone",
            BluetoothStatus::PhonePaired => "Phone paired",
            BluetoothStatus::HfpDisconnected => "HFP disconnected",
            BluetoothStatus::TelephonyUnavailable => "Telephony service unavailable",
            BluetoothStatus::HfpConnected => "HFP connected",
            BluetoothStatus::Ready => "Ready",
        }
    }

    pub fn is_ready(self) -> bool {
        matches!(self, BluetoothStatus::Ready)
    }

    /// Whether calls can be placed right now.
    pub fn can_dial(self) -> bool {
        matches!(self, BluetoothStatus::HfpConnected | BluetoothStatus::Ready)
    }

    pub fn as_code(self) -> &'static str {
        match self {
            BluetoothStatus::BluetoothUnavailable => "bluetooth-unavailable",
            BluetoothStatus::NoPairedPhone => "no-paired-phone",
            BluetoothStatus::PhonePaired => "phone-paired",
            BluetoothStatus::HfpDisconnected => "hfp-disconnected",
            BluetoothStatus::TelephonyUnavailable => "telephony-unavailable",
            BluetoothStatus::HfpConnected => "hfp-connected",
            BluetoothStatus::Ready => "ready",
        }
    }
}

/// Where the call audio currently plays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AudioRoute {
    #[default]
    Unknown,
    Laptop,
    Phone,
}

/// Audio graph facts the reducer needs about the selected phone's HFP nodes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HfpAudioStatus {
    pub address: String,
    /// PipeWire node that sends our microphone to the phone (SCO sink).
    pub uplink_node: Option<u32>,
    /// PipeWire node that receives the caller's voice (SCO source).
    pub downlink_node: Option<u32>,
    /// Something feeds the uplink node (the laptop microphone path).
    pub uplink_linked: bool,
    /// The downlink path reaches a playback device.
    pub downlink_linked: bool,
    /// Real mute state of the uplink node, as reported by PipeWire.
    pub uplink_muted: bool,
    /// Number of links BlueCall created itself for this call.
    pub managed_links: usize,
}

impl HfpAudioStatus {
    pub fn nodes_present(&self) -> bool {
        self.uplink_node.is_some() || self.downlink_node.is_some()
    }
}

/// Snapshot of the PipeWire graph, produced by the audio actor.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AudioStatus {
    pub connected: bool,
    pub server_name: String,
    pub server_version: String,
    pub default_sink: Option<String>,
    pub default_source: Option<String>,
    /// HFP nodes of the phone the audio actor was last asked about.
    pub hfp: Option<HfpAudioStatus>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn call_states_parse_case_insensitively() {
        assert_eq!(CallState::from_dbus("Incoming"), Some(CallState::Incoming));
        assert_eq!(CallState::from_dbus(" waiting "), Some(CallState::Waiting));
        assert_eq!(CallState::from_dbus("held"), Some(CallState::Held));
        assert_eq!(CallState::from_dbus("unknown"), None);
        assert_eq!(CallState::from_dbus(""), None);
        assert_eq!(CallState::Active.as_str(), "active");
    }

    #[test]
    fn call_state_categories() {
        assert!(CallState::Incoming.is_ringing());
        assert!(CallState::Waiting.is_ringing());
        assert!(!CallState::Active.is_ringing());
        assert!(CallState::Dialing.is_outgoing());
        assert!(CallState::Alerting.is_outgoing());
        assert!(CallState::Active.is_connected());
        assert!(CallState::Held.is_connected());
        assert!(CallState::Disconnected.is_terminal());
    }

    fn call() -> CallInfo {
        CallInfo {
            path: "/org/pipewire/Telephony/ag0/call0".into(),
            gateway: "/org/pipewire/Telephony/ag0".into(),
            state: CallState::Incoming,
            line_identification: Some("  ".into()),
            name: Some("".into()),
            incoming_line: None,
            multiparty: false,
            first_seen: Timestamp::ZERO,
            active_since: None,
        }
    }

    #[test]
    fn sanitizing_drops_blank_properties() {
        let c = call().sanitized();
        assert_eq!(c.line_identification, None);
        assert_eq!(c.name, None);
        let mut c2 = call();
        c2.line_identification = Some(" +15550101234 ".into());
        c2.name = Some(" Ada ".into());
        let c2 = c2.sanitized();
        assert_eq!(c2.line_identification.as_deref(), Some("+15550101234"));
        assert_eq!(c2.name.as_deref(), Some("Ada"));
    }

    #[test]
    fn caller_id_recognises_withheld_numbers() {
        assert_eq!(
            CallerId::from_hfp(Some("withheld"), None),
            CallerId::Withheld
        );
        assert_eq!(
            CallerId::from_hfp(Some("WITHHELD"), Some("x")),
            CallerId::Withheld
        );
        assert_eq!(CallerId::from_hfp(None, None), CallerId::Unknown);
        assert_eq!(CallerId::from_hfp(Some(""), Some("")), CallerId::Unknown);
        let known = CallerId::from_hfp(Some("+15550101234"), Some("Ada"));
        assert_eq!(known.number(), Some("+15550101234"));
        assert_eq!(known.name(), Some("Ada"));
        let name_only = CallerId::from_hfp(None, Some("Ada"));
        assert_eq!(name_only.number(), None);
        assert_eq!(name_only.name(), Some("Ada"));
    }

    #[test]
    fn transport_states_parse() {
        assert_eq!(TransportState::from_dbus("active"), TransportState::Active);
        assert_eq!(TransportState::from_dbus("idle"), TransportState::Idle);
        assert_eq!(
            TransportState::from_dbus("pending"),
            TransportState::Pending
        );
        assert_eq!(TransportState::from_dbus("error"), TransportState::Error);
        assert_eq!(TransportState::from_dbus("nope"), TransportState::Unknown);
    }

    #[test]
    fn phone_capabilities_come_from_sdp_uuids() {
        let mut p = PhoneInfo {
            address: "AA:BB:CC:DD:EE:FF".into(),
            name: None,
            alias: None,
            icon: None,
            paired: true,
            trusted: true,
            connected: false,
            uuids: vec![HFP_AG_UUID.to_ascii_uppercase(), PBAP_PSE_UUID.into()],
            path: "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF".into(),
        };
        assert!(p.has_hfp());
        assert!(p.has_pbap());
        assert!(!p.has_hsp());
        p.uuids.clear();
        assert!(!p.has_hfp());
        assert_eq!(p.display_name(), "AA:BB:CC:DD:EE:FF");
    }

    #[test]
    fn addresses_are_normalised() {
        assert_eq!(
            normalize_address(" aa:bb:cc:dd:ee:ff "),
            "AA:BB:CC:DD:EE:FF"
        );
    }
}
