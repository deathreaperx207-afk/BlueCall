//! The complete application state and the selectors the UI reads from it.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::config::Settings;
use crate::contacts::{Contact, ContactStore};
use crate::core::event::DialerTab;
use crate::core::model::{
    normalize_address, AdapterInfo, AudioRoute, AudioStatus, BluetoothStatus, CallInfo, CallState,
    CallerId, GatewayInfo, PhoneInfo,
};
use crate::core::time::Timestamp;
use crate::recents::{RecentsFilter, RecentsStore};

/// How long the "Call ended" pill stays on screen.
pub const ENDED_DISPLAY_MS: u64 = 1_800;
/// How long to wait for a call object after the phone accepted `Dial()`.
pub const DIAL_TIMEOUT_MS: u64 = 15_000;
/// How long to wait for the phone to release the audio link.
pub const TRANSFER_TO_PHONE_TIMEOUT_MS: u64 = 6_000;
/// How long to wait for the phone to re-establish the audio link.
pub const TRANSFER_TO_LAPTOP_TIMEOUT_MS: u64 = 12_000;
/// Contacts are re-read at most this often unless a refresh is forced.
pub const CONTACTS_TTL_MS: u64 = 10 * 60 * 1_000;

/// A call placed from BlueCall that the phone has not announced yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingDial {
    pub gateway: String,
    pub number: String,
    pub requested_at: Timestamp,
    /// The gateway replied to `Dial()` successfully.
    pub accepted: bool,
}

/// The last call that ended, kept briefly for the "Call ended" state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EndedCall {
    pub title: String,
    pub number: Option<String>,
    pub ended_at: Timestamp,
    /// The call did not end: the Bluetooth/HFP link went away mid-call.
    pub lost: bool,
}

/// Microphone mute state, always mirroring the real PipeWire node.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MuteState {
    pub available: bool,
    pub muted: bool,
    /// Why the control is unavailable.
    pub reason: Option<String>,
}

/// Call-audio routing between the laptop and the phone.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TransferState {
    pub supported: bool,
    /// Why the control is unavailable.
    pub reason: Option<String>,
    /// A transfer is in progress and has not been verified yet.
    pub busy: bool,
    /// Where the audio is being moved to.
    pub target: Option<AudioRoute>,
    /// Where the audio verifiably is right now.
    pub route: AudioRoute,
    pub last_error: Option<String>,
    /// Gateway the transfer applies to.
    pub gateway: Option<String>,
}

/// Floating controller state that is not derived from calls.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OverlayState {
    /// The controller is currently on screen (or is being shown).
    pub shown: bool,
    pub expanded: bool,
    /// The compositor can show the overlay at all.
    pub supported: bool,
    /// Human-readable reason when `supported` is false.
    pub unsupported_reason: String,
}

/// Contacts cached for one phone.
#[derive(Clone, Debug, Default)]
pub struct ContactsEntry {
    pub store: Arc<ContactStore>,
    pub loading: bool,
    pub error: Option<String>,
    pub loaded_at: Option<Timestamp>,
    pub from_disk: bool,
}

/// Call history cached for one phone.
#[derive(Clone, Debug, Default)]
pub struct RecentsEntry {
    pub store: Arc<RecentsStore>,
    pub loading: bool,
    pub error: Option<String>,
    /// Limitations the phone reported (for example a missing folder).
    pub notes: Vec<String>,
    pub loaded_at: Option<Timestamp>,
}

/// State of the full dialer window.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DialerState {
    pub visible: bool,
    pub tab: DialerTab,
    pub input: String,
    /// DTMF tones typed during the current call (display only).
    pub tones: String,
    pub recents_filter: RecentsFilter,
    pub contacts_query: String,
    pub recents_query: String,
    /// Contact whose details are open, if any.
    pub open_contact: Option<String>,
}

/// Coarse phase of the call shown by the floating controller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallPhase {
    Ringing,
    Dialing,
    Active,
    Held,
    Ended,
}

/// A second, waiting call shown alongside the primary one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WaitingCall {
    pub title: String,
    pub number: Option<String>,
    pub gateway: String,
    pub path: String,
}

/// Everything the floating controller needs to draw itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallView {
    pub phase: CallPhase,
    pub state: CallState,
    /// Caller name, number, or "Unknown caller".
    pub title: String,
    /// The number, when it is known and not already shown as the title.
    pub number: Option<String>,
    pub gateway: Option<String>,
    pub path: Option<String>,
    pub started_at: Timestamp,
    pub active_since: Option<Timestamp>,
    pub waiting: Option<WaitingCall>,
}

/// The whole application state. The reducer is the only writer.
#[derive(Clone, Debug, Default)]
pub struct AppState {
    pub settings: Settings,

    // Bluetooth
    pub bluez_available: bool,
    pub adapters: BTreeMap<String, AdapterInfo>,
    pub phones: BTreeMap<String, PhoneInfo>,

    // Telephony
    pub telephony_available: bool,
    pub telephony_api_ok: bool,
    pub telephony_note: String,
    pub gateways: BTreeMap<String, GatewayInfo>,
    pub calls: BTreeMap<String, CallInfo>,
    pub pending_dial: Option<PendingDial>,
    pub ended: Option<EndedCall>,
    /// Phone whose HFP audio nodes the audio actor is tracking.
    pub watched_phone: Option<String>,
    /// Call paths that already produced a notification.
    pub notified_calls: BTreeSet<String>,

    // Audio
    pub audio: AudioStatus,
    /// Phones whose HFP audio BlueCall is currently keeping alive.
    pub audio_active: BTreeSet<String>,
    pub mute: MuteState,
    pub transfer: TransferState,

    // Phonebook
    pub contacts: BTreeMap<String, ContactsEntry>,
    pub recents: BTreeMap<String, RecentsEntry>,

    // UI
    pub overlay: OverlayState,
    pub dialer: DialerState,
    pub system_reduced_motion: bool,

    // Change counters so views only rebuild when their data changed.
    pub link_version: u64,
    pub calls_version: u64,
    pub audio_version: u64,
    pub contacts_version: u64,
    pub recents_version: u64,
    pub dialer_version: u64,
    pub settings_version: u64,
}

fn state_rank(state: CallState) -> u8 {
    match state {
        CallState::Incoming => 5,
        CallState::Active => 4,
        CallState::Held => 3,
        CallState::Alerting => 2,
        CallState::Dialing => 1,
        CallState::Waiting => 0,
        CallState::Disconnected => 0,
    }
}

impl AppState {
    /// Address of the phone used for dialling and phonebook access.
    ///
    /// The explicitly selected phone wins; otherwise the best paired candidate
    /// (connected with HFP first) is used.
    pub fn selected_phone_address(&self) -> Option<String> {
        if let Some(address) = &self.settings.selected_phone {
            if self.phones.contains_key(address) {
                return Some(address.clone());
            }
        }
        self.phones
            .values()
            .filter(|p| p.paired)
            .max_by_key(|p| {
                (
                    p.connected && p.has_hfp(),
                    p.connected,
                    p.has_hfp(),
                    p.trusted,
                )
            })
            .map(|p| p.address.clone())
    }

    pub fn selected_phone(&self) -> Option<&PhoneInfo> {
        let address = self.selected_phone_address()?;
        self.phones.get(&address)
    }

    pub fn gateway_for_address(&self, address: &str) -> Option<&GatewayInfo> {
        let address = normalize_address(address);
        self.gateways.values().find(|g| g.address == address)
    }

    /// The gateway calls should be placed through.
    pub fn dial_gateway(&self) -> Option<&GatewayInfo> {
        if let Some(address) = self.selected_phone_address() {
            if let Some(gateway) = self.gateway_for_address(&address) {
                return Some(gateway);
            }
        }
        None
    }

    pub fn gateway_address(&self, path: &str) -> Option<String> {
        self.gateways.get(path).map(|g| g.address.clone())
    }

    /// The single user-visible connection state.
    pub fn link_status(&self) -> BluetoothStatus {
        if !self.bluez_available || self.adapters.is_empty() {
            return BluetoothStatus::BluetoothUnavailable;
        }
        let Some(address) = self.selected_phone_address() else {
            return BluetoothStatus::NoPairedPhone;
        };
        let Some(phone) = self.phones.get(&address) else {
            return BluetoothStatus::NoPairedPhone;
        };
        if !phone.connected {
            return BluetoothStatus::PhonePaired;
        }
        if self.gateway_for_address(&address).is_some() {
            if self.telephony_available && self.telephony_api_ok {
                BluetoothStatus::Ready
            } else {
                BluetoothStatus::HfpConnected
            }
        } else if !self.telephony_available || !self.telephony_api_ok {
            BluetoothStatus::TelephonyUnavailable
        } else {
            BluetoothStatus::HfpDisconnected
        }
    }

    /// Whether the HFP profile is connected for the selected phone.
    pub fn hfp_connected(&self) -> bool {
        matches!(
            self.link_status(),
            BluetoothStatus::HfpConnected | BluetoothStatus::Ready
        )
    }

    /// Whether the selected phone offers PBAP (contacts / call history).
    pub fn pbap_available(&self) -> bool {
        self.selected_phone().is_some_and(PhoneInfo::has_pbap)
    }

    /// True while any call exists (in any state).
    pub fn has_calls(&self) -> bool {
        !self.calls.is_empty() || self.pending_dial.is_some()
    }

    /// Whether clicks outside the expanded card are caught (to collapse it).
    ///
    /// Only ever true while a call is in progress: the moment the last call
    /// is gone - hung up here, ended by the other side, or lost with the
    /// link or the telephony service - nothing of BlueCall may be left
    /// between the pointer and the desktop.
    pub fn overlay_captures_outside_clicks(&self) -> bool {
        self.overlay.shown
            && self.overlay.expanded
            && self.has_calls()
            && self.settings.collapse_on_outside_click
    }

    /// The call the floating controller is about.
    pub fn primary_call(&self) -> Option<&CallInfo> {
        let selected_gateway = self
            .dial_gateway()
            .map(|g| g.path.clone())
            .unwrap_or_default();
        let key = |c: &&CallInfo| {
            (
                c.gateway == selected_gateway,
                state_rank(c.state),
                std::cmp::Reverse(c.first_seen),
            )
        };
        // A connected call always stays primary; ringing / outgoing calls only
        // become primary when nothing is connected.
        let connected = self
            .calls
            .values()
            .filter(|c| c.state.is_connected())
            .max_by_key(key);
        if connected.is_some() {
            return connected;
        }
        self.calls
            .values()
            .filter(|c| !c.state.is_terminal())
            .max_by_key(key)
    }

    fn contacts_for_gateway(&self, gateway: &str) -> Option<&ContactStore> {
        if !self.settings.match_callers_to_contacts {
            return None;
        }
        let address = self.gateway_address(gateway)?;
        self.contacts
            .get(&address)
            .map(|entry| entry.store.as_ref())
    }

    /// Resolves the display title and number for a call. Never invents data:
    /// the name comes from the network (HFP `Name`) or from a cached contact
    /// that actually has this number.
    pub fn resolve_caller(&self, call: &CallInfo) -> (String, Option<String>) {
        let id = CallerId::from_hfp(call.line_identification.as_deref(), call.name.as_deref());
        let (number, network_name) = match &id {
            CallerId::Known { number, name } => (number.clone(), name.clone()),
            CallerId::Withheld | CallerId::Unknown => (None, None),
        };
        if let Some(name) = network_name {
            return (name, number);
        }
        if let Some(number) = &number {
            if let Some(store) = self.contacts_for_gateway(&call.gateway) {
                if let Some(contact) = store.match_number(number) {
                    return (contact.display_name.clone(), Some(number.clone()));
                }
            }
            return (number.clone(), None);
        }
        ("Unknown caller".to_string(), None)
    }

    /// Builds the floating controller's view model, or `None` when idle.
    pub fn call_view(&self, _now: Timestamp) -> Option<CallView> {
        if let Some(call) = self.primary_call() {
            let (title, number) = self.resolve_caller(call);
            let phase = match call.state {
                CallState::Incoming | CallState::Waiting => CallPhase::Ringing,
                CallState::Dialing | CallState::Alerting => CallPhase::Dialing,
                CallState::Active => CallPhase::Active,
                CallState::Held => CallPhase::Held,
                CallState::Disconnected => CallPhase::Ended,
            };
            let waiting = if call.state.is_connected() {
                self.calls
                    .values()
                    .filter(|c| c.state.is_ringing())
                    .min_by_key(|c| c.first_seen)
                    .map(|c| {
                        let (title, number) = self.resolve_caller(c);
                        WaitingCall {
                            title,
                            number,
                            gateway: c.gateway.clone(),
                            path: c.path.clone(),
                        }
                    })
            } else {
                None
            };
            return Some(CallView {
                phase,
                state: call.state,
                title,
                number,
                gateway: Some(call.gateway.clone()),
                path: Some(call.path.clone()),
                started_at: call.first_seen,
                active_since: call.active_since,
                waiting,
            });
        }

        if let Some(pending) = &self.pending_dial {
            let title = self
                .contacts_for_gateway(&pending.gateway)
                .and_then(|store| store.match_number(&pending.number))
                .map(|c| c.display_name.clone())
                .unwrap_or_else(|| pending.number.clone());
            let number = (title != pending.number).then(|| pending.number.clone());
            return Some(CallView {
                phase: CallPhase::Dialing,
                state: CallState::Dialing,
                title,
                number,
                gateway: Some(pending.gateway.clone()),
                path: None,
                started_at: pending.requested_at,
                active_since: None,
                waiting: None,
            });
        }

        if let Some(ended) = &self.ended {
            return Some(CallView {
                phase: CallPhase::Ended,
                state: CallState::Disconnected,
                title: ended.title.clone(),
                number: ended.number.clone(),
                gateway: None,
                path: None,
                started_at: ended.ended_at,
                active_since: None,
                waiting: None,
            });
        }

        None
    }

    /// Whether the floating controller should be on screen.
    pub fn overlay_visible(&self, now: Timestamp) -> bool {
        self.settings.floating_enabled
            && self.overlay.supported
            && self.call_view(now).is_some()
            && self
                .ended
                .as_ref()
                .map(|e| now.saturating_since(e.ended_at).as_millis() < ENDED_DISPLAY_MS as u128)
                .unwrap_or(true)
    }

    /// Whether animations should run right now.
    pub fn animations_enabled(&self) -> bool {
        self.settings.animations_enabled(self.system_reduced_motion)
    }

    /// Contacts of the selected phone, if they have been loaded.
    pub fn selected_contacts(&self) -> Option<&ContactsEntry> {
        let address = self.selected_phone_address()?;
        self.contacts.get(&address)
    }

    pub fn selected_recents(&self) -> Option<&RecentsEntry> {
        let address = self.selected_phone_address()?;
        self.recents.get(&address)
    }

    /// Contacts suggested while typing a number (best matches first).
    pub fn dialer_suggestions(&self, limit: usize) -> Vec<Contact> {
        let input = self.dialer.input.trim();
        if input.is_empty() {
            return Vec::new();
        }
        let Some(entry) = self.selected_contacts() else {
            return Vec::new();
        };
        let mut by_number: Vec<Contact> = Vec::new();
        let mut by_name: Vec<Contact> = Vec::new();
        for contact in entry.store.search(input, 64) {
            if by_number.len() >= limit && by_name.len() >= limit {
                break;
            }
            let number_hit = contact
                .numbers
                .iter()
                .any(|n| crate::core::number::number_contains_fragment(&n.number, input));
            if number_hit && by_number.len() < limit {
                by_number.push(contact.clone());
            } else if by_name.len() < limit {
                by_name.push(contact.clone());
            }
        }
        by_number.extend(by_name);
        by_number.truncate(limit);
        by_number
    }

    /// The contact currently open in the details view.
    pub fn open_contact(&self) -> Option<&Contact> {
        let id = self.dialer.open_contact.as_deref()?;
        self.selected_contacts()?.store.iter().find(|c| c.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contacts::{Contact, ContactNumber};

    fn phone(address: &str, connected: bool, hfp: bool) -> PhoneInfo {
        PhoneInfo {
            address: address.into(),
            name: Some("Phone".into()),
            alias: None,
            icon: Some("phone".into()),
            paired: true,
            trusted: true,
            connected,
            uuids: if hfp {
                vec![crate::core::model::HFP_AG_UUID.into()]
            } else {
                Vec::new()
            },
            path: format!("/org/bluez/hci0/dev_{}", address.replace(':', "_")),
        }
    }

    fn gateway(path: &str, address: &str) -> GatewayInfo {
        GatewayInfo {
            path: path.into(),
            address: address.into(),
            transport_state: crate::core::model::TransportState::Idle,
            codec: Some(1),
            reject_sco: false,
            has_transport_interface: true,
            speaker_volume: 15,
            microphone_volume: 15,
        }
    }

    fn call(path: &str, state: CallState, number: Option<&str>) -> CallInfo {
        CallInfo {
            path: path.into(),
            gateway: "/org/pipewire/Telephony/ag0".into(),
            state,
            line_identification: number.map(str::to_string),
            name: None,
            incoming_line: None,
            multiparty: false,
            first_seen: Timestamp::from_millis(100),
            active_since: None,
        }
    }

    fn ready_state() -> AppState {
        let mut s = AppState {
            bluez_available: true,
            ..AppState::default()
        };
        s.adapters.insert(
            "/org/bluez/hci0".into(),
            AdapterInfo {
                path: "/org/bluez/hci0".into(),
                address: "00:11:22:33:44:55".into(),
                name: Some("hci0".into()),
                alias: None,
                powered: true,
            },
        );
        s.phones.insert(
            "AA:BB:CC:DD:EE:FF".into(),
            phone("AA:BB:CC:DD:EE:FF", true, true),
        );
        s.telephony_available = true;
        s.telephony_api_ok = true;
        s.gateways.insert(
            "/org/pipewire/Telephony/ag0".into(),
            gateway("/org/pipewire/Telephony/ag0", "AA:BB:CC:DD:EE:FF"),
        );
        s.overlay.supported = true;
        s
    }

    #[test]
    fn link_status_walks_through_every_state() {
        let mut s = AppState::default();
        assert_eq!(s.link_status(), BluetoothStatus::BluetoothUnavailable);

        s.bluez_available = true;
        assert_eq!(s.link_status(), BluetoothStatus::BluetoothUnavailable);
        s.adapters.insert(
            "/org/bluez/hci0".into(),
            AdapterInfo {
                path: "/org/bluez/hci0".into(),
                address: "00:11:22:33:44:55".into(),
                name: None,
                alias: None,
                powered: true,
            },
        );
        assert_eq!(s.link_status(), BluetoothStatus::NoPairedPhone);

        s.phones.insert(
            "AA:BB:CC:DD:EE:FF".into(),
            phone("AA:BB:CC:DD:EE:FF", false, true),
        );
        assert_eq!(s.link_status(), BluetoothStatus::PhonePaired);

        s.phones.get_mut("AA:BB:CC:DD:EE:FF").unwrap().connected = true;
        s.telephony_available = false;
        assert_eq!(s.link_status(), BluetoothStatus::TelephonyUnavailable);

        s.telephony_available = true;
        s.telephony_api_ok = true;
        assert_eq!(s.link_status(), BluetoothStatus::HfpDisconnected);

        s.gateways.insert(
            "/org/pipewire/Telephony/ag0".into(),
            gateway("/org/pipewire/Telephony/ag0", "AA:BB:CC:DD:EE:FF"),
        );
        assert_eq!(s.link_status(), BluetoothStatus::Ready);
        assert!(s.link_status().can_dial());

        s.telephony_api_ok = false;
        assert_eq!(s.link_status(), BluetoothStatus::HfpConnected);
        assert!(!s.link_status().is_ready());
    }

    #[test]
    fn phone_selection_prefers_connected_hfp_phones() {
        let mut s = AppState::default();
        s.phones.insert(
            "AA:AA:AA:AA:AA:AA".into(),
            phone("AA:AA:AA:AA:AA:AA", false, true),
        );
        s.phones.insert(
            "BB:BB:BB:BB:BB:BB".into(),
            phone("BB:BB:BB:BB:BB:BB", true, true),
        );
        s.phones.insert(
            "CC:CC:CC:CC:CC:CC".into(),
            phone("CC:CC:CC:CC:CC:CC", true, false),
        );
        assert_eq!(
            s.selected_phone_address().as_deref(),
            Some("BB:BB:BB:BB:BB:BB")
        );

        s.settings.selected_phone = Some("AA:AA:AA:AA:AA:AA".into());
        assert_eq!(
            s.selected_phone_address().as_deref(),
            Some("AA:AA:AA:AA:AA:AA")
        );
        // A selection that no longer exists falls back to auto-selection.
        s.settings.selected_phone = Some("DD:DD:DD:DD:DD:DD".into());
        assert_eq!(
            s.selected_phone_address().as_deref(),
            Some("BB:BB:BB:BB:BB:BB")
        );
    }

    #[test]
    fn primary_call_keeps_connected_calls_on_top() {
        let mut s = ready_state();
        s.calls.insert(
            "/c0".into(),
            call("/c0", CallState::Active, Some("+15550101234")),
        );
        s.calls.insert(
            "/c1".into(),
            call("/c1", CallState::Waiting, Some("+15550109999")),
        );
        let view = s.call_view(Timestamp::from_millis(500)).unwrap();
        assert_eq!(view.phase, CallPhase::Active);
        assert_eq!(view.path.as_deref(), Some("/c0"));
        let waiting = view.waiting.expect("waiting call must be exposed");
        assert_eq!(waiting.path, "/c1");
        assert_eq!(waiting.title, "+15550109999");
    }

    #[test]
    fn ringing_call_is_primary_when_nothing_is_connected() {
        let mut s = ready_state();
        s.calls
            .insert("/c1".into(), call("/c1", CallState::Incoming, None));
        s.calls
            .insert("/c2".into(), call("/c2", CallState::Dialing, Some("123")));
        let view = s.call_view(Timestamp::from_millis(500)).unwrap();
        assert_eq!(view.phase, CallPhase::Ringing);
        assert_eq!(view.path.as_deref(), Some("/c1"));
        assert_eq!(view.title, "Unknown caller");
        assert!(view.waiting.is_none());
    }

    #[test]
    fn caller_title_uses_network_name_then_contacts_then_number() {
        let mut s = ready_state();
        let mut c = call("/c0", CallState::Incoming, Some("+1 555 010 1234"));
        assert_eq!(s.resolve_caller(&c).0, "+1 555 010 1234");

        s.contacts.insert(
            "AA:BB:CC:DD:EE:FF".into(),
            ContactsEntry {
                store: Arc::new(ContactStore::new(vec![Contact {
                    id: "1".into(),
                    display_name: "Ada Lovelace".into(),
                    family_name: None,
                    given_name: None,
                    numbers: vec![ContactNumber::new("5550101234")],
                    photo_mime: None,
                    photo: None,
                }])),
                ..ContactsEntry::default()
            },
        );
        let (title, number) = s.resolve_caller(&c);
        assert_eq!(title, "Ada Lovelace");
        assert_eq!(number.as_deref(), Some("+1 555 010 1234"));

        // The network name wins over the contact book.
        c.name = Some("Grace".into());
        assert_eq!(s.resolve_caller(&c).0, "Grace");

        // Withheld and absent identities never show a fabricated number.
        c.name = None;
        c.line_identification = Some("withheld".into());
        assert_eq!(s.resolve_caller(&c), ("Unknown caller".to_string(), None));
        c.line_identification = None;
        assert_eq!(s.resolve_caller(&c).0, "Unknown caller");

        // Contact matching can be switched off.
        s.settings.match_callers_to_contacts = false;
        c.line_identification = Some("+1 555 010 1234".into());
        assert_eq!(s.resolve_caller(&c).0, "+1 555 010 1234");
    }

    #[test]
    fn pending_dial_is_shown_until_a_call_object_appears() {
        let mut s = ready_state();
        s.pending_dial = Some(PendingDial {
            gateway: "/org/pipewire/Telephony/ag0".into(),
            number: "+15550101234".into(),
            requested_at: Timestamp::from_millis(10),
            accepted: true,
        });
        let view = s.call_view(Timestamp::from_millis(20)).unwrap();
        assert_eq!(view.phase, CallPhase::Dialing);
        assert_eq!(view.title, "+15550101234");
        assert!(view.path.is_none());
    }

    #[test]
    fn ended_call_is_visible_only_for_the_display_window() {
        let mut s = ready_state();
        let now = Timestamp::from_millis(5_000);
        s.ended = Some(EndedCall {
            title: "Ada".into(),
            number: None,
            ended_at: Timestamp::from_millis(4_000),
            lost: false,
        });
        assert!(s.overlay_visible(now));
        let view = s.call_view(now).unwrap();
        assert_eq!(view.phase, CallPhase::Ended);

        let later = Timestamp::from_millis(4_000 + ENDED_DISPLAY_MS);
        assert!(!s.overlay_visible(later));

        s.settings.floating_enabled = false;
        assert!(!s.overlay_visible(now));
        s.settings.floating_enabled = true;
        s.overlay.supported = false;
        assert!(!s.overlay_visible(now));
    }

    #[test]
    fn idle_state_has_no_view_and_no_overlay() {
        let s = ready_state();
        assert!(s.call_view(Timestamp::ZERO).is_none());
        assert!(!s.overlay_visible(Timestamp::ZERO));
        assert!(!s.has_calls());
    }

    #[test]
    fn dialer_suggestions_rank_number_matches_first() {
        let mut s = ready_state();
        s.contacts.insert(
            "AA:BB:CC:DD:EE:FF".into(),
            ContactsEntry {
                store: Arc::new(ContactStore::new(vec![
                    Contact {
                        id: "1".into(),
                        display_name: "Ada 555".into(),
                        family_name: None,
                        given_name: None,
                        numbers: vec![ContactNumber::new("999")],
                        photo_mime: None,
                        photo: None,
                    },
                    Contact {
                        id: "2".into(),
                        display_name: "Grace Hopper".into(),
                        family_name: None,
                        given_name: None,
                        numbers: vec![ContactNumber::new("5550101234")],
                        photo_mime: None,
                        photo: None,
                    },
                ])),
                ..ContactsEntry::default()
            },
        );
        s.dialer.input = "555".into();
        let suggestions = s.dialer_suggestions(5);
        assert_eq!(suggestions.len(), 2);
        assert_eq!(suggestions[0].display_name, "Grace Hopper");
        assert_eq!(suggestions[1].display_name, "Ada 555");

        s.dialer.input.clear();
        assert!(s.dialer_suggestions(5).is_empty());
    }
}
