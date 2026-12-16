//! The pure state machine: `reduce` turns an [`Event`] into state changes and
//! the [`Effect`]s the shell must carry out. It performs no I/O and never
//! blocks, so call control is never delayed by rendering or animation.

use std::collections::BTreeSet;

use crate::config::NotificationMode;
use crate::contacts::ContactStore;
use crate::core::event::{
    AudioCommand, BluetoothCommand, CallOperation, DialerTab, Effect, Event, PbapCommand,
    SettingsEffect, TelephonyCommand, ToastKind, UiEffect,
};
use crate::core::model::{
    normalize_address, AudioRoute, CallInfo, CallState, GatewayInfo, TransportState,
};
use crate::core::number::{is_dialable_char, is_dtmf_char, is_valid_dial_number, DIAL_MAX_LEN};
use crate::core::state::{
    AppState, CallPhase, EndedCall, PendingDial, TransferState, CONTACTS_TTL_MS, DIAL_TIMEOUT_MS,
    ENDED_DISPLAY_MS, TRANSFER_TO_LAPTOP_TIMEOUT_MS, TRANSFER_TO_PHONE_TIMEOUT_MS,
};
use crate::core::time::Timestamp;
use crate::recents::RecentsStore;

/// Applies one event. `now` is the monotonic time the event was received.
pub fn reduce(state: &mut AppState, event: Event, now: Timestamp) -> Vec<Effect> {
    let mut fx = Vec::new();
    match event {
        // ------------------------------------------------------------------
        // Bluetooth
        // ------------------------------------------------------------------
        Event::BluezAvailability { available } => {
            if state.bluez_available == available {
                return fx;
            }
            state.bluez_available = available;
            if !available {
                state.adapters.clear();
                state.phones.clear();
            }
            state.link_version += 1;
            sync_audio_watch(state, &mut fx);
        }
        Event::AdapterChanged(adapter) => {
            if state.adapters.get(&adapter.path) != Some(&adapter) {
                state.adapters.insert(adapter.path.clone(), adapter);
                state.link_version += 1;
            }
        }
        Event::AdapterRemoved { path } => {
            if state.adapters.remove(&path).is_some() {
                state.link_version += 1;
            }
        }
        Event::PhoneChanged(phone) => {
            let key = normalize_address(&phone.address);
            if state.phones.get(&key) != Some(&phone) {
                state.phones.insert(key, phone);
                state.link_version += 1;
                sync_audio_watch(state, &mut fx);
            }
        }
        Event::PhoneRemoved { address } => {
            let key = normalize_address(&address);
            if state.phones.remove(&key).is_some() {
                state.link_version += 1;
                sync_audio_watch(state, &mut fx);
            }
        }

        // ------------------------------------------------------------------
        // Telephony
        // ------------------------------------------------------------------
        Event::TelephonyAvailability {
            available,
            api_ok,
            note,
        } => {
            if state.telephony_available == available
                && state.telephony_api_ok == api_ok
                && state.telephony_note == note
            {
                return fx;
            }
            state.telephony_available = available;
            state.telephony_api_ok = api_ok;
            state.telephony_note = note;
            if !available {
                let paths: Vec<String> = state.calls.keys().cloned().collect();
                for path in paths {
                    end_call(state, &path, now, true, &mut fx);
                }
                state.gateways.clear();
                state.pending_dial = None;
                state.transfer = TransferState::default();
            }
            state.link_version += 1;
            sync_audio_activation(state, &mut fx);
            refresh_transfer_support(state);
            sync_overlay_visibility(state, &mut fx);
        }
        Event::GatewayChanged(gateway) => {
            let gateway = GatewayInfo {
                address: normalize_address(&gateway.address),
                ..gateway
            };
            if state.gateways.get(&gateway.path) == Some(&gateway) {
                return fx;
            }
            let is_new = !state.gateways.contains_key(&gateway.path);
            state.gateways.insert(gateway.path.clone(), gateway.clone());
            state.link_version += 1;
            update_route(state, &gateway);
            refresh_transfer_support(state);
            // Caller names come from the phone's own phonebook, so it is read
            // once when the hands-free link comes up (only if the user wants
            // callers matched to contacts and the phone offers PBAP).
            if is_new
                && state.settings.match_callers_to_contacts
                && state.pbap_available()
                && state.selected_phone_address().as_deref() == Some(gateway.address.as_str())
            {
                start_contacts_load(state, false, now, &mut fx);
            }
        }
        Event::GatewayRemoved { path } => {
            if state.gateways.remove(&path).is_some() {
                let call_paths: Vec<String> = state
                    .calls
                    .values()
                    .filter(|c| c.gateway == path)
                    .map(|c| c.path.clone())
                    .collect();
                for call_path in call_paths {
                    end_call(state, &call_path, now, true, &mut fx);
                }
                if state
                    .pending_dial
                    .as_ref()
                    .is_some_and(|p| p.gateway == path)
                {
                    state.pending_dial = None;
                    state.calls_version += 1;
                }
                if state.transfer.gateway.as_deref() == Some(path.as_str()) {
                    state.transfer = TransferState::default();
                }
                state.link_version += 1;
                sync_audio_activation(state, &mut fx);
                refresh_transfer_support(state);
                sync_overlay_visibility(state, &mut fx);
            }
        }
        Event::CallAdded(call) | Event::CallChanged(call) => {
            merge_call(state, call, now, &mut fx);
        }
        Event::CallRemoved { path } => {
            end_call(state, &path, now, false, &mut fx);
        }
        Event::CallOperationFailed { op, error } => match op {
            CallOperation::Dial => {
                if state.pending_dial.take().is_some() {
                    state.calls_version += 1;
                    sync_overlay_visibility(state, &mut fx);
                }
                toast(&mut fx, error, ToastKind::Error);
            }
            CallOperation::Transfer => {
                state.transfer.busy = false;
                state.transfer.target = None;
                state.transfer.last_error = Some(error);
                state.audio_version += 1;
            }
            _ => toast(&mut fx, error, ToastKind::Error),
        },
        Event::DialAccepted { gateway, number } => {
            if let Some(pending) = state.pending_dial.as_mut() {
                if pending.gateway == gateway && pending.number == number {
                    pending.accepted = true;
                }
            }
        }
        Event::DialTimedOut => {
            if state.pending_dial.take().is_some() {
                state.calls_version += 1;
                toast(
                    &mut fx,
                    "The phone did not start the call.".to_string(),
                    ToastKind::Warning,
                );
                sync_overlay_visibility(state, &mut fx);
            }
        }

        // ------------------------------------------------------------------
        // Audio graph
        // ------------------------------------------------------------------
        Event::AudioStatusChanged(status) => {
            let changed = state.audio != status;
            state.audio = status;
            refresh_mute(state);
            refresh_transfer_support(state);
            if changed {
                state.audio_version += 1;
            }
        }
        Event::AudioCommandFailed { operation, error } => {
            if operation == "transfer" {
                state.transfer.busy = false;
                state.transfer.target = None;
                state.transfer.last_error = Some(error.clone());
                state.audio_version += 1;
            }
            toast(&mut fx, error, ToastKind::Warning);
        }

        // ------------------------------------------------------------------
        // Call audio transfer
        // ------------------------------------------------------------------
        Event::TransferTimedOut => {
            if state.transfer.busy {
                let target = state.transfer.target.take();
                state.transfer.busy = false;
                state.transfer.last_error = Some(match target {
                    Some(AudioRoute::Phone) => {
                        "The phone did not release the call audio link.".to_string()
                    }
                    Some(AudioRoute::Laptop) => {
                        "The phone did not re-establish the call audio link.".to_string()
                    }
                    _ => "The audio transfer did not complete.".to_string(),
                });
                if let Some(gateway) = transfer_gateway(state) {
                    let route = passive_route(state, &gateway);
                    state.transfer.route = route;
                }
                state.audio_version += 1;
            }
        }

        // ------------------------------------------------------------------
        // Phonebook
        // ------------------------------------------------------------------
        Event::ContactsLoaded {
            address,
            contacts,
            from_cache,
        } => {
            let key = normalize_address(&address);
            let entry = state.contacts.entry(key).or_default();
            entry.store = std::sync::Arc::new(ContactStore::new(contacts));
            entry.loading = false;
            entry.error = None;
            entry.loaded_at = Some(now);
            entry.from_disk = from_cache;
            state.contacts_version += 1;
        }
        Event::ContactsFailed { address, error } => {
            let key = normalize_address(&address);
            let entry = state.contacts.entry(key).or_default();
            entry.loading = false;
            entry.error = Some(error);
            state.contacts_version += 1;
        }
        Event::RecentsLoaded {
            address,
            records,
            notes,
        } => {
            let key = normalize_address(&address);
            let entry = state.recents.entry(key).or_default();
            entry.store = std::sync::Arc::new(RecentsStore::new(records));
            entry.loading = false;
            entry.error = None;
            entry.notes = notes;
            entry.loaded_at = Some(now);
            state.recents_version += 1;
        }
        Event::RecentsFailed { address, error } => {
            let key = normalize_address(&address);
            let entry = state.recents.entry(key).or_default();
            entry.loading = false;
            entry.error = Some(error);
            state.recents_version += 1;
        }
        Event::CacheCleared => {
            state.contacts.clear();
            state.recents.clear();
            state.dialer.open_contact = None;
            state.contacts_version += 1;
            state.recents_version += 1;
            state.dialer_version += 1;
        }

        // ------------------------------------------------------------------
        // Floating controller
        // ------------------------------------------------------------------
        Event::OverlayToggleRequested => {
            if state.overlay.shown {
                set_expanded(state, !state.overlay.expanded, &mut fx);
            }
        }
        Event::OverlayExpandRequested => {
            if state.overlay.shown {
                set_expanded(state, true, &mut fx);
            }
        }
        Event::OverlayCollapseRequested => {
            if state.overlay.shown {
                set_expanded(state, false, &mut fx);
            }
        }
        Event::UserAnswer => {
            let Some(view) = state.call_view(now) else {
                return fx;
            };
            let Some(gateway) = view.gateway else {
                return fx;
            };
            match (view.state, view.path) {
                (CallState::Incoming, Some(path)) => {
                    fx.push(Effect::Telephony(TelephonyCommand::Answer {
                        gateway,
                        path,
                    }));
                }
                (CallState::Waiting, _) => {
                    fx.push(Effect::Telephony(TelephonyCommand::HoldAndAnswer {
                        gateway,
                    }));
                }
                (CallState::Active | CallState::Held, _) if view.waiting.is_some() => {
                    fx.push(Effect::Telephony(TelephonyCommand::HoldAndAnswer {
                        gateway,
                    }));
                }
                _ => {}
            }
        }
        Event::UserDecline => {
            let Some(view) = state.call_view(now) else {
                return fx;
            };
            let (Some(path), Some(gateway)) = (
                if view.state.is_ringing() {
                    view.path.clone()
                } else {
                    view.waiting.as_ref().map(|w| w.path.clone())
                },
                view.gateway,
            ) else {
                return fx;
            };
            fx.push(Effect::Telephony(TelephonyCommand::Hangup {
                gateway,
                path,
            }));
        }
        Event::UserHangup => {
            let Some(view) = state.call_view(now) else {
                return fx;
            };
            if let (Some(path), Some(gateway)) = (view.path, view.gateway) {
                fx.push(Effect::Telephony(TelephonyCommand::Hangup {
                    gateway,
                    path,
                }));
            }
        }
        Event::UserMuteToggled => {
            if !state.mute.available {
                if let Some(reason) = &state.mute.reason {
                    toast(&mut fx, reason.clone(), ToastKind::Info);
                }
                return fx;
            }
            fx.push(Effect::Audio(AudioCommand::SetMute {
                muted: !state.mute.muted,
            }));
        }
        Event::UserTransferToggled => {
            refresh_transfer_support(state);
            if !state.transfer.supported {
                if let Some(reason) = &state.transfer.reason {
                    toast(&mut fx, reason.clone(), ToastKind::Info);
                }
                return fx;
            }
            if state.transfer.busy {
                return fx;
            }
            let Some(view) = state.call_view(now) else {
                return fx;
            };
            let Some(gateway) = view.gateway else {
                return fx;
            };
            if !view.state.is_connected() {
                toast(
                    &mut fx,
                    "Call audio can only be moved during a connected call.".to_string(),
                    ToastKind::Info,
                );
                return fx;
            }
            let Some(address) = state.gateway_address(&gateway) else {
                return fx;
            };
            let transport = state
                .gateways
                .get(&gateway)
                .map(|g| g.transport_state)
                .unwrap_or_default();
            let target = match (state.transfer.route, transport) {
                (AudioRoute::Laptop, _) => AudioRoute::Phone,
                (AudioRoute::Phone, _) => AudioRoute::Laptop,
                (AudioRoute::Unknown, TransportState::Idle | TransportState::Error) => {
                    AudioRoute::Laptop
                }
                (AudioRoute::Unknown, _) => AudioRoute::Phone,
            };
            state.transfer.busy = true;
            state.transfer.target = Some(target);
            state.transfer.gateway = Some(gateway.clone());
            state.transfer.last_error = None;
            state.audio_version += 1;
            match target {
                AudioRoute::Phone => {
                    fx.push(Effect::Telephony(TelephonyCommand::SetRejectSco {
                        gateway: gateway.clone(),
                        reject: true,
                    }));
                    fx.push(Effect::Audio(AudioCommand::SuspendHfp { address }));
                    fx.push(Effect::Ui(UiEffect::ScheduleTransferTimeout {
                        after_ms: TRANSFER_TO_PHONE_TIMEOUT_MS,
                    }));
                }
                AudioRoute::Laptop => {
                    fx.push(Effect::Telephony(TelephonyCommand::SetRejectSco {
                        gateway: gateway.clone(),
                        reject: false,
                    }));
                    fx.push(Effect::Telephony(TelephonyCommand::ActivateTransport {
                        gateway,
                    }));
                    fx.push(Effect::Ui(UiEffect::ScheduleTransferTimeout {
                        after_ms: TRANSFER_TO_LAPTOP_TIMEOUT_MS,
                    }));
                }
                AudioRoute::Unknown => {}
            }
        }

        // ------------------------------------------------------------------
        // Dialer
        // ------------------------------------------------------------------
        Event::DialerToggleRequested => {
            if state.dialer.visible {
                hide_dialer(state, &mut fx);
            } else {
                show_dialer(state, None, &mut fx);
            }
        }
        Event::DialerShown { tab } => {
            show_dialer(state, tab, &mut fx);
        }
        Event::DialerHidden => {
            hide_dialer(state, &mut fx);
        }
        Event::DialerTabChanged(tab) => {
            if state.dialer.tab != tab || !state.dialer.visible {
                state.dialer.tab = tab;
                state.dialer.open_contact = None;
                state.dialer_version += 1;
            }
            if state.dialer.visible {
                ensure_tab_data(state, tab, now, &mut fx);
            }
        }
        Event::DialerInputChanged { input } => {
            let cleaned: String = input
                .chars()
                .filter(|c| is_dialable_char(*c))
                .take(DIAL_MAX_LEN)
                .collect();
            if cleaned != state.dialer.input {
                state.dialer.input = cleaned;
                state.dialer_version += 1;
            }
        }
        Event::UserDial { number } => {
            let number = number.trim().to_string();
            if !is_valid_dial_number(&number) {
                toast(
                    &mut fx,
                    "Enter a valid phone number.".to_string(),
                    ToastKind::Warning,
                );
                return fx;
            }
            let Some(gateway) = state.dial_gateway().map(|g| g.path.clone()) else {
                toast(
                    &mut fx,
                    "No phone is connected for calls.".to_string(),
                    ToastKind::Warning,
                );
                return fx;
            };
            state.pending_dial = Some(PendingDial {
                gateway: gateway.clone(),
                number: number.clone(),
                requested_at: now,
                accepted: false,
            });
            state.calls_version += 1;
            // The number has been handed to the phone; clear the field.
            state.dialer.input.clear();
            state.dialer_version += 1;
            fx.push(Effect::Telephony(TelephonyCommand::Dial {
                gateway,
                number,
            }));
            fx.push(Effect::Ui(UiEffect::ScheduleDialTimeout {
                after_ms: DIAL_TIMEOUT_MS,
            }));
            sync_overlay_visibility(state, &mut fx);
        }
        Event::DialerKeyPressed { key } => {
            if !is_dialable_char(key) {
                return fx;
            }
            let in_call = state
                .call_view(now)
                .is_some_and(|v| matches!(v.phase, CallPhase::Active | CallPhase::Held));
            if in_call {
                // Keys become DTMF tones; only the display keeps them.
                if !is_dtmf_char(key) {
                    return fx;
                }
                if state.dialer.tones.chars().count() >= 24 {
                    state.dialer.tones.clear();
                }
                state.dialer.tones.push(key);
                state.dialer_version += 1;
                fx.extend(reduce(state, Event::UserDtmf { tone: key }, now));
            } else {
                let mut input = state.dialer.input.clone();
                if input.chars().count() < DIAL_MAX_LEN {
                    input.push(key);
                }
                fx.extend(reduce(state, Event::DialerInputChanged { input }, now));
            }
        }
        Event::DialerBackspace => {
            let in_call = state
                .call_view(now)
                .is_some_and(|v| matches!(v.phase, CallPhase::Active | CallPhase::Held));
            if in_call {
                // Tones are already on their way to the phone.
                return fx;
            }
            let mut input = state.dialer.input.clone();
            input.pop();
            fx.extend(reduce(state, Event::DialerInputChanged { input }, now));
        }
        Event::DialerCallPressed => {
            let in_call = state
                .call_view(now)
                .is_some_and(|v| matches!(v.phase, CallPhase::Active | CallPhase::Held));
            if in_call {
                fx.extend(reduce(state, Event::UserHangup, now));
            } else {
                let number = state.dialer.input.clone();
                fx.extend(reduce(state, Event::UserDial { number }, now));
            }
        }
        Event::UserDtmf { tone } => {
            if !is_dtmf_char(tone) {
                return fx;
            }
            let Some(view) = state.call_view(now) else {
                return fx;
            };
            // Tones are only meaningful on an established call.
            if view.state != CallState::Active {
                return fx;
            }
            if let Some(gateway) = view.gateway {
                fx.push(Effect::Telephony(TelephonyCommand::SendTones {
                    gateway,
                    tones: tone.to_string(),
                }));
            }
        }
        Event::ContactsQueryChanged { query } => {
            if state.dialer.contacts_query != query {
                state.dialer.contacts_query = query;
                state.dialer_version += 1;
            }
        }
        Event::RecentsQueryChanged { query } => {
            if state.dialer.recents_query != query {
                state.dialer.recents_query = query;
                state.dialer_version += 1;
            }
        }
        Event::ContactOpened { id } => {
            if state.dialer.open_contact != id {
                state.dialer.open_contact = id;
                state.dialer_version += 1;
            }
        }
        Event::RecentsFilterChanged(filter) => {
            if state.dialer.recents_filter != filter {
                state.dialer.recents_filter = filter;
                state.dialer_version += 1;
            }
        }
        Event::ContactsRequested { refresh } => {
            start_contacts_load(state, refresh, now, &mut fx);
        }
        Event::RecentsRequested { refresh } => {
            start_recents_load(state, refresh, &mut fx);
        }
        Event::ClearCacheRequested => {
            state.contacts.clear();
            state.recents.clear();
            state.dialer.open_contact = None;
            state.contacts_version += 1;
            state.recents_version += 1;
            state.dialer_version += 1;
            fx.push(Effect::Pbap(PbapCommand::ClearCache));
        }

        // ------------------------------------------------------------------
        // Settings and system
        // ------------------------------------------------------------------
        Event::SettingsChanged(settings) => {
            let settings = settings.sanitized();
            if settings == state.settings {
                return fx;
            }
            let old = std::mem::replace(&mut state.settings, settings.clone());
            state.settings_version += 1;
            fx.push(Effect::Settings(SettingsEffect::Save(settings.clone())));
            if settings.start_on_login != old.start_on_login {
                fx.push(Effect::Settings(SettingsEffect::SetAutostart {
                    enabled: settings.start_on_login,
                }));
            }
            if settings.selected_phone != old.selected_phone {
                state.dialer.open_contact = None;
                state.dialer_version += 1;
                sync_audio_watch(state, &mut fx);
                refresh_transfer_support(state);
            }
            if settings.floating_enabled != old.floating_enabled {
                sync_overlay_visibility(state, &mut fx);
            }
            if old.persist_cache && !settings.persist_cache {
                // Turning persistence off also removes what was stored; the
                // contacts stay available in memory for this session.
                fx.push(Effect::Pbap(PbapCommand::ClearCache));
            }
        }
        Event::ReducedMotionChanged { enabled } => {
            if state.system_reduced_motion != enabled {
                state.system_reduced_motion = enabled;
                state.settings_version += 1;
            }
        }
        Event::OverlayCapabilityChanged { supported, reason } => {
            if state.overlay.supported != supported || state.overlay.unsupported_reason != reason {
                state.overlay.supported = supported;
                state.overlay.unsupported_reason = reason;
                state.settings_version += 1;
                sync_overlay_visibility(state, &mut fx);
            }
        }
        Event::AutostartToggled => {
            let mut settings = state.settings.clone();
            settings.start_on_login = !settings.start_on_login;
            return reduce(state, Event::SettingsChanged(settings), now);
        }
        Event::QuitRequested => {}
        Event::SystemResumed => {
            fx.push(Effect::Bluetooth(BluetoothCommand::Refresh));
            fx.push(Effect::Telephony(TelephonyCommand::Refresh));
            fx.push(Effect::Audio(AudioCommand::Refresh));
        }

        // ------------------------------------------------------------------
        // Timers
        // ------------------------------------------------------------------
        Event::EndedDisplayElapsed => {
            if state.ended.take().is_some() {
                state.calls_version += 1;
                sync_overlay_visibility(state, &mut fx);
            }
        }
        Event::Tick(_) => {}
    }
    fx
}

fn toast(fx: &mut Vec<Effect>, message: String, kind: ToastKind) {
    fx.push(Effect::Ui(UiEffect::Toast { message, kind }));
}

fn set_expanded(state: &mut AppState, expanded: bool, fx: &mut Vec<Effect>) {
    if state.overlay.expanded != expanded {
        state.overlay.expanded = expanded;
        state.calls_version += 1;
        fx.push(Effect::Ui(UiEffect::SetExpanded { expanded }));
    }
}

fn sync_overlay_visibility(state: &mut AppState, fx: &mut Vec<Effect>) {
    let want = state.settings.floating_enabled
        && state.overlay.supported
        && (state.has_calls() || state.ended.is_some());
    if want == state.overlay.shown {
        return;
    }
    state.overlay.shown = want;
    if want {
        fx.push(Effect::Ui(UiEffect::ShowOverlay));
    } else {
        state.overlay.expanded = false;
        fx.push(Effect::Ui(UiEffect::HideOverlay));
    }
}

/// Keeps the audio actor pointed at the selected phone's HFP nodes.
fn sync_audio_watch(state: &mut AppState, fx: &mut Vec<Effect>) {
    let selected = state.selected_phone_address();
    if selected != state.watched_phone {
        state.watched_phone = selected.clone();
        fx.push(Effect::Audio(AudioCommand::WatchPhone {
            address: selected,
        }));
    }
}

/// Tells the audio actor which phones have a call with audio.
fn sync_audio_activation(state: &mut AppState, fx: &mut Vec<Effect>) {
    let mut wanted: BTreeSet<String> = BTreeSet::new();
    for call in state.calls.values().filter(|c| c.state.is_connected()) {
        if let Some(address) = state.gateway_address(&call.gateway) {
            wanted.insert(address);
        }
    }
    let added: Vec<String> = wanted.difference(&state.audio_active).cloned().collect();
    let removed: Vec<String> = state.audio_active.difference(&wanted).cloned().collect();
    state.audio_active = wanted;
    let manage_routing = state.settings.manage_audio_routing;
    for address in added {
        fx.push(Effect::Audio(AudioCommand::SetCallActive {
            address,
            active: true,
            manage_routing,
        }));
    }
    for address in removed {
        fx.push(Effect::Audio(AudioCommand::SetCallActive {
            address,
            active: false,
            manage_routing,
        }));
    }
}

/// Recomputes mute availability and the real mute state from the graph.
fn refresh_mute(state: &mut AppState) {
    let hfp = state
        .audio
        .hfp
        .as_ref()
        .filter(|h| Some(h.address.as_str()) == state.watched_phone.as_deref());
    let (available, muted, reason) = if !state.audio.connected {
        (false, false, Some("PipeWire is not running.".to_string()))
    } else {
        match hfp {
            Some(h) if h.uplink_node.is_some() => (true, h.uplink_muted, None),
            Some(_) => (
                false,
                false,
                Some(
                    "The phone's outgoing audio path was not found in the PipeWire graph."
                        .to_string(),
                ),
            ),
            None => (
                false,
                false,
                Some("No call audio path for the selected phone.".to_string()),
            ),
        }
    };
    state.mute.available = available;
    state.mute.muted = muted;
    state.mute.reason = reason;
}

fn transfer_gateway(state: &AppState) -> Option<GatewayInfo> {
    let path = state
        .transfer
        .gateway
        .clone()
        .or_else(|| state.primary_call().map(|c| c.gateway.clone()))?;
    state.gateways.get(&path).cloned()
}

/// Route implied by the gateway's transport when no transfer is in flight.
fn passive_route(state: &AppState, gateway: &GatewayInfo) -> AudioRoute {
    match gateway.transport_state {
        TransportState::Active => AudioRoute::Laptop,
        // We moved the audio to the phone and the link is still down.
        TransportState::Idle if state.transfer.route == AudioRoute::Phone => AudioRoute::Phone,
        _ => AudioRoute::Unknown,
    }
}

fn update_route(state: &mut AppState, gateway: &GatewayInfo) {
    let relevant = match &state.transfer.gateway {
        Some(path) => path == &gateway.path,
        None => state
            .primary_call()
            .is_some_and(|c| c.gateway == gateway.path),
    };
    if !relevant {
        return;
    }
    if state.transfer.busy {
        let verified = match state.transfer.target {
            Some(AudioRoute::Phone) => gateway.transport_state == TransportState::Idle,
            Some(AudioRoute::Laptop) => gateway.transport_state == TransportState::Active,
            _ => false,
        };
        if verified {
            let route = state.transfer.target.take().unwrap_or(AudioRoute::Unknown);
            let call_alive = state
                .calls
                .values()
                .any(|c| c.gateway == gateway.path && c.state.is_connected());
            state.transfer.busy = false;
            if call_alive {
                state.transfer.route = route;
                state.transfer.last_error = None;
            } else {
                // Never claim success for a call that no longer exists.
                state.transfer.route = AudioRoute::Unknown;
                state.transfer.last_error =
                    Some("The call ended before the audio was moved.".to_string());
            }
            state.audio_version += 1;
        }
    } else {
        let route = passive_route(state, gateway);
        if route != state.transfer.route {
            state.transfer.route = route;
            state.audio_version += 1;
        }
    }
}

fn refresh_transfer_support(state: &mut AppState) {
    let gateway = transfer_gateway(state);
    let (supported, reason) = match gateway {
        None => (false, None),
        Some(g) if !g.has_transport_interface => (
            false,
            Some(
                "This PipeWire version does not expose call audio transfer controls \
                 (PipeWire 1.4 or newer is required)."
                    .to_string(),
            ),
        ),
        Some(_) if !state.audio.connected => (false, Some("PipeWire is not running.".to_string())),
        Some(_) => (true, None),
    };
    if state.transfer.supported != supported || state.transfer.reason != reason {
        state.transfer.supported = supported;
        state.transfer.reason = reason;
        state.audio_version += 1;
    }
}

fn maybe_notify(state: &mut AppState, call: &CallInfo, fx: &mut Vec<Effect>) {
    if !state.notified_calls.insert(call.path.clone()) {
        return;
    }
    let overlay_ok = state.settings.floating_enabled && state.overlay.supported;
    let want = match state.settings.notifications {
        NotificationMode::Never => false,
        NotificationMode::Always => true,
        NotificationMode::Fallback => !overlay_ok,
    };
    if want {
        let (title, number) = state.resolve_caller(call);
        fx.push(Effect::Ui(UiEffect::NotifyIncoming { title, number }));
    }
}

fn merge_call(state: &mut AppState, incoming: CallInfo, now: Timestamp, fx: &mut Vec<Effect>) {
    let mut call = incoming.sanitized();
    if call.state.is_terminal() {
        end_call(state, &call.path, now, false, fx);
        return;
    }
    let prev = state.calls.get(&call.path).cloned();
    if prev.as_ref().is_some_and(|p| p.same_content(&call)) {
        // Duplicate delivery of an event we already applied.
        return;
    }

    let is_new = prev.is_none();
    let prev_state = prev.as_ref().map(|p| p.state);
    call.first_seen = prev.as_ref().map(|p| p.first_seen).unwrap_or(now);
    call.active_since = match prev.as_ref().and_then(|p| p.active_since) {
        Some(since) => Some(since),
        None if call.state == CallState::Active => Some(now),
        None => None,
    };

    // An outgoing call we just dialled may come back without the number.
    if is_new && call.state.is_outgoing() && call.line_identification.is_none() {
        if let Some(pending) = state.pending_dial.as_ref() {
            if pending.gateway == call.gateway {
                call.line_identification = Some(pending.number.clone());
            }
        }
    }
    if is_new {
        if let Some(pending) = &state.pending_dial {
            if pending.gateway == call.gateway {
                state.pending_dial = None;
            }
        }
    }

    let path = call.path.clone();
    let gateway = call.gateway.clone();
    state.calls.insert(path, call.clone());
    state.calls_version += 1;

    if is_new && call.state.is_ringing() {
        let during_call = state
            .calls
            .values()
            .any(|other| other.path != call.path && other.state.is_connected());
        if during_call {
            // A second call is answered or declined from the card, next to
            // the controls of the call that is already running.
            if state.overlay.shown {
                set_expanded(state, true, fx);
            }
        } else if state.overlay.expanded {
            // A fresh incoming call always starts as the compact pill.
            set_expanded(state, false, fx);
        }
        maybe_notify(state, &call, fx);
    }
    if prev_state.is_some_and(|s| s.is_ringing()) && !call.state.is_ringing() {
        fx.push(Effect::Ui(UiEffect::CloseNotification));
    }

    if let Some(gateway) = state.gateways.get(&gateway).cloned() {
        update_route(state, &gateway);
    }
    refresh_transfer_support(state);
    sync_audio_activation(state, fx);
    sync_overlay_visibility(state, fx);
}

fn end_call(state: &mut AppState, path: &str, now: Timestamp, lost: bool, fx: &mut Vec<Effect>) {
    let Some(call) = state.calls.remove(path) else {
        return;
    };
    state.calls_version += 1;
    state.notified_calls.remove(path);
    let (title, number) = state.resolve_caller(&call);
    let no_other_calls = state.calls.is_empty() && state.pending_dial.is_none();
    if no_other_calls {
        state.ended = Some(EndedCall {
            title,
            number,
            ended_at: now,
            lost,
        });
        fx.push(Effect::Ui(UiEffect::ScheduleEndedHide {
            after_ms: ENDED_DISPLAY_MS,
        }));
    }
    fx.push(Effect::Ui(UiEffect::CloseNotification));
    sync_audio_activation(state, fx);
    if no_other_calls {
        reset_call_scoped_state(state, fx);
    }
    sync_overlay_visibility(state, fx);
}

/// Clears mute / transfer state once no call is left.
fn reset_call_scoped_state(state: &mut AppState, fx: &mut Vec<Effect>) {
    let transferred_address = if state.transfer.route == AudioRoute::Phone {
        state
            .transfer
            .gateway
            .as_deref()
            .and_then(|g| state.gateway_address(g))
    } else {
        None
    };
    // Moving the audio to the phone makes the gateway refuse the phone's
    // audio link. That must end with the call, or the next call would have
    // no audio on the laptop.
    let refusing_gateway = state.transfer.gateway.clone().filter(|path| {
        state
            .gateways
            .get(path)
            .is_some_and(|gateway| gateway.reject_sco || state.transfer.route == AudioRoute::Phone)
    });
    state.transfer = TransferState::default();
    state.audio_version += 1;
    state.dialer.tones.clear();
    state.dialer_version += 1;
    // A call must never leave the microphone muted for the next one.
    if state.mute.muted {
        fx.push(Effect::Audio(AudioCommand::SetMute { muted: false }));
    }
    if let Some(gateway) = refusing_gateway {
        fx.push(Effect::Telephony(TelephonyCommand::SetRejectSco {
            gateway,
            reject: false,
        }));
    }
    if let Some(address) = transferred_address {
        fx.push(Effect::Audio(AudioCommand::ResumeHfp { address }));
    }
    refresh_transfer_support(state);
}

fn show_dialer(state: &mut AppState, tab: Option<DialerTab>, fx: &mut Vec<Effect>) {
    if let Some(tab) = tab {
        state.dialer.tab = tab;
    }
    let tab = state.dialer.tab;
    state.dialer.visible = true;
    state.dialer.open_contact = None;
    state.dialer_version += 1;
    fx.push(Effect::Ui(UiEffect::ShowDialer { tab: Some(tab) }));
    ensure_tab_data(state, tab, Timestamp::ZERO, fx);
}

fn hide_dialer(state: &mut AppState, fx: &mut Vec<Effect>) {
    if state.dialer.visible {
        state.dialer.visible = false;
        state.dialer.open_contact = None;
        state.dialer_version += 1;
        fx.push(Effect::Ui(UiEffect::HideDialer));
    }
}

/// Loads phonebook data lazily when its tab becomes visible.
fn ensure_tab_data(state: &mut AppState, tab: DialerTab, now: Timestamp, fx: &mut Vec<Effect>) {
    match tab {
        DialerTab::Contacts => start_contacts_load(state, false, now, fx),
        DialerTab::Recents => start_recents_load(state, true, fx),
        DialerTab::Keypad | DialerTab::Settings => {}
    }
}

fn start_contacts_load(state: &mut AppState, refresh: bool, now: Timestamp, fx: &mut Vec<Effect>) {
    let Some(address) = state.selected_phone_address() else {
        return;
    };
    let entry = state.contacts.entry(address.clone()).or_default();
    if entry.loading {
        return;
    }
    let fresh = entry
        .loaded_at
        .is_some_and(|loaded| now.saturating_since(loaded).as_millis() < CONTACTS_TTL_MS as u128);
    if fresh && !refresh && entry.error.is_none() {
        return;
    }
    entry.loading = true;
    entry.error = None;
    state.contacts_version += 1;
    fx.push(Effect::Pbap(PbapCommand::LoadContacts { address, refresh }));
}

fn start_recents_load(state: &mut AppState, refresh: bool, fx: &mut Vec<Effect>) {
    let Some(address) = state.selected_phone_address() else {
        return;
    };
    let entry = state.recents.entry(address.clone()).or_default();
    if entry.loading {
        return;
    }
    if entry.loaded_at.is_some() && !refresh && entry.error.is_none() {
        return;
    }
    entry.loading = true;
    entry.error = None;
    state.recents_version += 1;
    fx.push(Effect::Pbap(PbapCommand::LoadRecents { address, refresh }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Position, ReducedMotion};
    use crate::contacts::Contact;
    use crate::core::event::CallOperation;
    use crate::core::model::HFP_AG_UUID;
    use crate::core::model::{AdapterInfo, AudioStatus, HfpAudioStatus, PhoneInfo};

    const GW: &str = "/org/pipewire/Telephony/ag0";
    const ADDR: &str = "AA:BB:CC:DD:EE:FF";

    struct Harness {
        state: AppState,
        now: u64,
    }

    impl Harness {
        fn new() -> Self {
            let mut state = AppState::default();
            state.overlay.supported = true;
            let mut h = Harness { state, now: 1_000 };
            h.apply(Event::BluezAvailability { available: true });
            h.apply(Event::AdapterChanged(AdapterInfo {
                path: "/org/bluez/hci0".into(),
                address: "00:11:22:33:44:55".into(),
                name: Some("hci0".into()),
                alias: None,
                powered: true,
            }));
            h.apply(Event::PhoneChanged(phone(true)));
            h.apply(Event::TelephonyAvailability {
                available: true,
                api_ok: true,
                note: String::new(),
            });
            h.apply(Event::GatewayChanged(gateway(TransportState::Idle)));
            h.apply(Event::AudioStatusChanged(audio(true, true, false)));
            h
        }

        fn apply(&mut self, event: Event) -> Vec<Effect> {
            self.now += 10;
            reduce(&mut self.state, event, Timestamp::from_millis(self.now))
        }

        fn now(&self) -> Timestamp {
            Timestamp::from_millis(self.now)
        }

        fn view(&self) -> Option<crate::core::state::CallView> {
            self.state.call_view(self.now())
        }
    }

    fn phone(connected: bool) -> PhoneInfo {
        PhoneInfo {
            address: ADDR.into(),
            name: Some("Pixel".into()),
            alias: None,
            icon: Some("phone".into()),
            paired: true,
            trusted: true,
            connected,
            uuids: vec![HFP_AG_UUID.into()],
            path: "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF".into(),
        }
    }

    fn gateway(transport: TransportState) -> GatewayInfo {
        GatewayInfo {
            path: GW.into(),
            address: ADDR.into(),
            transport_state: transport,
            codec: Some(2),
            reject_sco: false,
            has_transport_interface: true,
            speaker_volume: 15,
            microphone_volume: 15,
        }
    }

    fn audio(connected: bool, uplink: bool, muted: bool) -> AudioStatus {
        AudioStatus {
            connected,
            server_name: "pipewire-0".into(),
            server_version: "1.6.12".into(),
            default_sink: Some("alsa_output.pci".into()),
            default_source: Some("alsa_input.pci".into()),
            hfp: uplink.then(|| HfpAudioStatus {
                address: ADDR.into(),
                uplink_node: Some(42),
                downlink_node: Some(43),
                uplink_linked: true,
                downlink_linked: true,
                uplink_muted: muted,
                managed_links: 0,
            }),
        }
    }

    fn call(path: &str, state: CallState) -> CallInfo {
        CallInfo {
            path: path.into(),
            gateway: GW.into(),
            state,
            line_identification: Some("+15550101234".into()),
            name: None,
            incoming_line: None,
            multiparty: false,
            first_seen: Timestamp::ZERO,
            active_since: None,
        }
    }

    fn has_telephony(fx: &[Effect], pred: impl Fn(&TelephonyCommand) -> bool) -> bool {
        fx.iter()
            .any(|e| matches!(e, Effect::Telephony(c) if pred(c)))
    }

    fn has_ui(fx: &[Effect], pred: impl Fn(&UiEffect) -> bool) -> bool {
        fx.iter().any(|e| matches!(e, Effect::Ui(u) if pred(u)))
    }

    fn has_audio(fx: &[Effect], pred: impl Fn(&AudioCommand) -> bool) -> bool {
        fx.iter().any(|e| matches!(e, Effect::Audio(c) if pred(c)))
    }

    #[test]
    fn incoming_call_shows_the_pill_once_and_notifies_as_fallback() {
        let mut h = Harness::new();
        let fx = h.apply(Event::CallAdded(call("/c0", CallState::Incoming)));
        assert!(has_ui(&fx, |u| matches!(u, UiEffect::ShowOverlay)));
        assert!(
            !has_ui(&fx, |u| matches!(u, UiEffect::NotifyIncoming { .. })),
            "the pill is primary, so no duplicate notification"
        );
        let view = h.view().unwrap();
        assert_eq!(view.phase, crate::core::state::CallPhase::Ringing);
        assert_eq!(view.title, "+15550101234");

        // Delivering the same event again changes nothing.
        let fx = h.apply(Event::CallAdded(call("/c0", CallState::Incoming)));
        assert!(fx.is_empty(), "duplicate events must be no-ops: {fx:?}");
        let fx = h.apply(Event::CallChanged(call("/c0", CallState::Incoming)));
        assert!(fx.is_empty());
    }

    #[test]
    fn notification_fallback_when_the_overlay_is_unavailable() {
        let mut h = Harness::new();
        h.state.overlay.supported = false;
        let fx = h.apply(Event::CallAdded(call("/c0", CallState::Incoming)));
        assert!(has_ui(&fx, |u| matches!(
            u,
            UiEffect::NotifyIncoming { .. }
        )));
        assert!(!has_ui(&fx, |u| matches!(u, UiEffect::ShowOverlay)));
        // Never twice for the same call.
        h.apply(Event::CallChanged(call("/c0", CallState::Incoming)));
        let fx = h.apply(Event::CallAdded(call("/c0", CallState::Incoming)));
        assert!(!has_ui(&fx, |u| matches!(
            u,
            UiEffect::NotifyIncoming { .. }
        )));
    }

    #[test]
    fn answer_decline_and_hangup_target_the_right_call() {
        let mut h = Harness::new();
        h.apply(Event::CallAdded(call("/c0", CallState::Incoming)));
        let fx = h.apply(Event::UserAnswer);
        assert!(has_telephony(&fx, |c| matches!(
            c,
            TelephonyCommand::Answer { path, .. } if path == "/c0"
        )));

        let fx = h.apply(Event::UserDecline);
        assert!(has_telephony(&fx, |c| matches!(
            c,
            TelephonyCommand::Hangup { path, .. } if path == "/c0"
        )));

        // Once active, the same button ends the call.
        h.apply(Event::CallChanged(call("/c0", CallState::Active)));
        let fx = h.apply(Event::UserHangup);
        assert!(has_telephony(&fx, |c| matches!(
            c,
            TelephonyCommand::Hangup { path, .. } if path == "/c0"
        )));
    }

    #[test]
    fn call_timer_starts_when_the_call_becomes_active() {
        let mut h = Harness::new();
        h.apply(Event::CallAdded(call("/c0", CallState::Incoming)));
        h.apply(Event::CallChanged(call("/c0", CallState::Active)));
        let answered_at = h.now();
        let view = h.view().unwrap();
        assert_eq!(view.active_since, Some(answered_at));
        assert_eq!(view.phase, crate::core::state::CallPhase::Active);

        // Hold and resume must not restart the timer.
        h.apply(Event::CallChanged(call("/c0", CallState::Held)));
        h.apply(Event::CallChanged(call("/c0", CallState::Active)));
        assert_eq!(h.view().unwrap().active_since, Some(answered_at));

        // A repeated "active" event is ignored as a duplicate.
        let fx = h.apply(Event::CallChanged(call("/c0", CallState::Active)));
        assert!(fx.is_empty());
    }

    #[test]
    fn audio_is_activated_for_connected_calls_only() {
        let mut h = Harness::new();
        let fx = h.apply(Event::CallAdded(call("/c0", CallState::Incoming)));
        assert!(!has_audio(&fx, |c| matches!(
            c,
            AudioCommand::SetCallActive { .. }
        )));

        let fx = h.apply(Event::CallChanged(call("/c0", CallState::Active)));
        assert!(has_audio(&fx, |c| matches!(
            c,
            AudioCommand::SetCallActive { address, active: true, .. } if address == ADDR
        )));

        let fx = h.apply(Event::CallRemoved { path: "/c0".into() });
        assert!(has_audio(&fx, |c| matches!(
            c,
            AudioCommand::SetCallActive { address, active: false, .. } if address == ADDR
        )));
    }

    #[test]
    fn ended_call_is_shown_briefly_then_the_overlay_hides() {
        let mut h = Harness::new();
        h.apply(Event::CallAdded(call("/c0", CallState::Active)));
        let fx = h.apply(Event::CallRemoved { path: "/c0".into() });
        assert!(has_ui(&fx, |u| matches!(
            u,
            UiEffect::ScheduleEndedHide { .. }
        )));
        assert!(has_ui(&fx, |u| matches!(u, UiEffect::CloseNotification)));
        let view = h.view().unwrap();
        assert_eq!(view.phase, crate::core::state::CallPhase::Ended);
        assert!(
            h.state.overlay.shown,
            "no empty window: the ended pill is shown"
        );

        // Unknown paths are ignored.
        let fx = h.apply(Event::CallRemoved {
            path: "/nope".into(),
        });
        assert!(fx.is_empty());

        let fx = h.apply(Event::EndedDisplayElapsed);
        assert!(has_ui(&fx, |u| matches!(u, UiEffect::HideOverlay)));
        assert!(h.view().is_none());
        assert!(!h.state.overlay.shown);
    }

    #[test]
    fn waiting_call_is_detected_and_can_be_answered_or_declined() {
        let mut h = Harness::new();
        h.apply(Event::CallAdded(call("/c0", CallState::Active)));
        let fx = h.apply(Event::CallAdded(call("/c1", CallState::Waiting)));
        assert!(
            !has_ui(&fx, |u| matches!(u, UiEffect::ShowOverlay)),
            "already shown"
        );

        let view = h.view().unwrap();
        assert_eq!(view.path.as_deref(), Some("/c0"));
        assert_eq!(view.waiting.as_ref().unwrap().path, "/c1");

        let fx = h.apply(Event::UserAnswer);
        assert!(has_telephony(&fx, |c| matches!(
            c,
            TelephonyCommand::HoldAndAnswer { gateway } if gateway == GW
        )));

        let fx = h.apply(Event::UserDecline);
        assert!(has_telephony(&fx, |c| matches!(
            c,
            TelephonyCommand::Hangup { path, .. } if path == "/c1"
        )));
    }

    #[test]
    fn waiting_call_opens_the_card_and_a_lone_incoming_call_collapses_it() {
        let mut h = Harness::new();
        h.apply(Event::CallAdded(call("/c0", CallState::Active)));
        assert!(!h.state.overlay.expanded);

        // The second call's buttons live on the card, so it opens.
        let fx = h.apply(Event::CallAdded(call("/c1", CallState::Waiting)));
        assert!(has_ui(&fx, |u| matches!(
            u,
            UiEffect::SetExpanded { expanded: true }
        )));
        assert!(h.state.overlay.expanded);

        // With nothing else going on, a new incoming call is just the pill.
        h.apply(Event::CallRemoved { path: "/c1".into() });
        h.apply(Event::CallRemoved { path: "/c0".into() });
        h.state.ended = None;
        h.state.overlay.expanded = true;
        let fx = h.apply(Event::CallAdded(call("/c2", CallState::Incoming)));
        assert!(has_ui(&fx, |u| matches!(
            u,
            UiEffect::SetExpanded { expanded: false }
        )));
        assert!(!h.state.overlay.expanded);
        assert!(!h.state.dialer.visible, "calls never open the dialer");
    }

    #[test]
    fn contacts_are_read_once_when_the_hands_free_link_comes_up() {
        let pbap_phone = || PhoneInfo {
            uuids: vec![HFP_AG_UUID.into(), crate::core::model::PBAP_PSE_UUID.into()],
            ..phone(true)
        };
        let boot = |match_callers: bool, phone: PhoneInfo| {
            let mut state = AppState::default();
            state.settings.match_callers_to_contacts = match_callers;
            let mut h = Harness { state, now: 1_000 };
            h.apply(Event::BluezAvailability { available: true });
            h.apply(Event::PhoneChanged(phone));
            h.apply(Event::GatewayChanged(gateway(TransportState::Idle)))
        };
        let loads = |fx: &[Effect]| {
            fx.iter()
                .filter(|e| matches!(e, Effect::Pbap(PbapCommand::LoadContacts { .. })))
                .count()
        };

        assert_eq!(loads(&boot(true, pbap_phone())), 1);
        assert_eq!(
            loads(&boot(false, pbap_phone())),
            0,
            "matching is turned off"
        );
        assert_eq!(loads(&boot(true, phone(true))), 0, "the phone has no PBAP");

        // A property change on a known gateway does not pull again.
        let mut h = Harness::new();
        h.apply(Event::PhoneChanged(pbap_phone()));
        let fx = h.apply(Event::GatewayChanged(gateway(TransportState::Active)));
        assert_eq!(loads(&fx), 0);
    }

    #[test]
    fn outgoing_dial_flows_from_request_to_call_object() {
        let mut h = Harness::new();
        let fx = h.apply(Event::UserDial {
            number: "+15550101234".into(),
        });
        assert!(has_telephony(&fx, |c| matches!(
            c,
            TelephonyCommand::Dial { number, .. } if number == "+15550101234"
        )));
        assert!(has_ui(&fx, |u| matches!(u, UiEffect::ShowOverlay)));
        let view = h.view().unwrap();
        assert_eq!(view.phase, crate::core::state::CallPhase::Dialing);
        assert!(view.path.is_none(), "no call object yet");

        h.apply(Event::DialAccepted {
            gateway: GW.into(),
            number: "+15550101234".into(),
        });
        assert!(h.state.pending_dial.as_ref().unwrap().accepted);

        // The phone announces the call; it takes over from the pending dial.
        let mut outgoing = call("/c1", CallState::Dialing);
        outgoing.line_identification = None;
        h.apply(Event::CallAdded(outgoing));
        assert!(h.state.pending_dial.is_none());
        let view = h.view().unwrap();
        assert_eq!(view.title, "+15550101234");
        assert_eq!(view.path.as_deref(), Some("/c1"));

        // "Connected" is only shown after the phone reports the call active.
        assert_eq!(view.phase, crate::core::state::CallPhase::Dialing);
        h.apply(Event::CallChanged(call("/c1", CallState::Alerting)));
        assert_eq!(
            h.view().unwrap().phase,
            crate::core::state::CallPhase::Dialing
        );
        h.apply(Event::CallChanged(call("/c1", CallState::Active)));
        assert_eq!(
            h.view().unwrap().phase,
            crate::core::state::CallPhase::Active
        );
    }

    #[test]
    fn invalid_and_unavailable_dials_are_rejected_without_side_effects() {
        let mut h = Harness::new();
        let fx = h.apply(Event::UserDial {
            number: "call me".into(),
        });
        assert!(has_ui(&fx, |u| matches!(
            u,
            UiEffect::Toast {
                kind: ToastKind::Warning,
                ..
            }
        )));
        assert!(h.state.pending_dial.is_none());
        assert!(!h.state.overlay.shown);

        // Phone paired but HFP not connected: no gateway, no dial.
        h.apply(Event::GatewayRemoved { path: GW.into() });
        let fx = h.apply(Event::UserDial {
            number: "12345".into(),
        });
        assert!(!has_telephony(&fx, |c| matches!(
            c,
            TelephonyCommand::Dial { .. }
        )));
        assert!(has_ui(&fx, |u| matches!(u, UiEffect::Toast { .. })));
    }

    #[test]
    fn dial_failure_and_timeout_clear_the_outgoing_pill() {
        let mut h = Harness::new();
        h.apply(Event::UserDial {
            number: "12345".into(),
        });
        let fx = h.apply(Event::CallOperationFailed {
            op: CallOperation::Dial,
            error: "The phone rejected the number.".into(),
        });
        assert!(h.state.pending_dial.is_none());
        assert!(has_ui(&fx, |u| matches!(
            u,
            UiEffect::Toast {
                kind: ToastKind::Error,
                ..
            }
        )));
        assert!(has_ui(&fx, |u| matches!(u, UiEffect::HideOverlay)));

        h.apply(Event::UserDial {
            number: "12345".into(),
        });
        let fx = h.apply(Event::DialTimedOut);
        assert!(h.state.pending_dial.is_none());
        assert!(has_ui(&fx, |u| matches!(u, UiEffect::HideOverlay)));
    }

    #[test]
    fn dtmf_requires_an_active_call_and_valid_tones() {
        let mut h = Harness::new();
        h.apply(Event::CallAdded(call("/c0", CallState::Incoming)));
        let fx = h.apply(Event::UserDtmf { tone: '1' });
        assert!(fx.is_empty(), "no tones before the call is active");

        h.apply(Event::CallChanged(call("/c0", CallState::Active)));
        let fx = h.apply(Event::UserDtmf { tone: '1' });
        assert!(has_telephony(&fx, |c| matches!(
            c,
            TelephonyCommand::SendTones { tones, .. } if tones == "1"
        )));
        for tone in ['*', '#', 'A', 'D'] {
            let fx = h.apply(Event::UserDtmf { tone });
            assert!(has_telephony(&fx, |c| matches!(
                c,
                TelephonyCommand::SendTones { .. }
            )));
        }
        let fx = h.apply(Event::UserDtmf { tone: 'x' });
        assert!(fx.is_empty());
        let fx = h.apply(Event::UserDtmf { tone: '+' });
        assert!(fx.is_empty());
    }

    #[test]
    fn mute_mirrors_the_graph_and_is_reset_when_the_call_ends() {
        let mut h = Harness::new();
        h.apply(Event::CallAdded(call("/c0", CallState::Active)));
        assert!(h.state.mute.available);
        assert!(!h.state.mute.muted);

        let fx = h.apply(Event::UserMuteToggled);
        assert!(has_audio(&fx, |c| matches!(
            c,
            AudioCommand::SetMute { muted: true }
        )));

        // The UI only shows "muted" once PipeWire confirms it.
        assert!(!h.state.mute.muted);
        h.apply(Event::AudioStatusChanged(audio(true, true, true)));
        assert!(h.state.mute.muted);

        let fx = h.apply(Event::CallRemoved { path: "/c0".into() });
        assert!(has_audio(&fx, |c| matches!(
            c,
            AudioCommand::SetMute { muted: false }
        )));

        // No uplink node: the control is unavailable with an explanation.
        h.apply(Event::AudioStatusChanged(audio(true, false, false)));
        assert!(!h.state.mute.available);
        assert!(h.state.mute.reason.is_some());
        let fx = h.apply(Event::UserMuteToggled);
        assert!(!has_audio(&fx, |c| matches!(
            c,
            AudioCommand::SetMute { .. }
        )));
    }

    #[test]
    fn transfer_to_phone_is_reported_only_after_verification() {
        let mut h = Harness::new();
        h.apply(Event::CallAdded(call("/c0", CallState::Active)));
        h.apply(Event::GatewayChanged(gateway(TransportState::Active)));
        assert_eq!(h.state.transfer.route, AudioRoute::Laptop);
        assert!(h.state.transfer.supported);

        let fx = h.apply(Event::UserTransferToggled);
        assert!(has_telephony(&fx, |c| matches!(
            c,
            TelephonyCommand::SetRejectSco { reject: true, .. }
        )));
        assert!(has_audio(&fx, |c| matches!(
            c,
            AudioCommand::SuspendHfp { .. }
        )));
        assert!(has_ui(&fx, |u| matches!(
            u,
            UiEffect::ScheduleTransferTimeout { .. }
        )));
        assert!(h.state.transfer.busy);
        assert_eq!(
            h.state.transfer.route,
            AudioRoute::Laptop,
            "route must not change before the phone confirms"
        );

        // The gateway reports the audio link is gone.
        let mut idle = gateway(TransportState::Idle);
        idle.reject_sco = true;
        h.apply(Event::GatewayChanged(idle));
        assert!(!h.state.transfer.busy);
        assert_eq!(h.state.transfer.route, AudioRoute::Phone);
        assert_eq!(h.state.transfer.last_error, None);

        // And back to the laptop.
        let fx = h.apply(Event::UserTransferToggled);
        assert!(has_telephony(&fx, |c| matches!(
            c,
            TelephonyCommand::SetRejectSco { reject: false, .. }
        )));
        assert!(has_telephony(&fx, |c| matches!(
            c,
            TelephonyCommand::ActivateTransport { .. }
        )));
        assert_eq!(h.state.transfer.route, AudioRoute::Phone);
        h.apply(Event::GatewayChanged(gateway(TransportState::Active)));
        assert_eq!(h.state.transfer.route, AudioRoute::Laptop);
        assert!(!h.state.transfer.busy);
    }

    #[test]
    fn a_call_that_ends_on_the_phone_lets_the_next_one_have_audio_again() {
        let mut h = Harness::new();
        h.apply(Event::CallAdded(call("/c0", CallState::Active)));
        h.apply(Event::GatewayChanged(gateway(TransportState::Active)));
        h.apply(Event::UserTransferToggled);
        let mut idle = gateway(TransportState::Idle);
        idle.reject_sco = true;
        h.apply(Event::GatewayChanged(idle));
        assert_eq!(h.state.transfer.route, AudioRoute::Phone);

        let fx = h.apply(Event::CallRemoved { path: "/c0".into() });
        assert!(
            has_telephony(&fx, |c| matches!(
                c,
                TelephonyCommand::SetRejectSco { reject: false, .. }
            )),
            "the phone's audio link must not stay refused after the call"
        );

        // A call that never moved its audio does not touch the setting.
        let mut h = Harness::new();
        h.apply(Event::CallAdded(call("/c0", CallState::Active)));
        h.apply(Event::GatewayChanged(gateway(TransportState::Active)));
        let fx = h.apply(Event::CallRemoved { path: "/c0".into() });
        assert!(!has_telephony(&fx, |c| matches!(
            c,
            TelephonyCommand::SetRejectSco { .. }
        )));
    }

    #[test]
    fn a_failed_transfer_does_not_leave_the_audio_link_refused() {
        let mut h = Harness::new();
        h.apply(Event::CallAdded(call("/c0", CallState::Active)));
        h.apply(Event::GatewayChanged(gateway(TransportState::Active)));
        h.apply(Event::UserTransferToggled);
        // The setting was applied, but the link stayed up.
        let mut refusing = gateway(TransportState::Active);
        refusing.reject_sco = true;
        h.apply(Event::GatewayChanged(refusing));
        h.apply(Event::TransferTimedOut);
        assert_eq!(h.state.transfer.route, AudioRoute::Laptop);

        let fx = h.apply(Event::CallRemoved { path: "/c0".into() });
        assert!(has_telephony(&fx, |c| matches!(
            c,
            TelephonyCommand::SetRejectSco { reject: false, .. }
        )));
    }

    #[test]
    fn transfer_timeout_reports_an_error_and_keeps_the_real_route() {
        let mut h = Harness::new();
        h.apply(Event::CallAdded(call("/c0", CallState::Active)));
        h.apply(Event::GatewayChanged(gateway(TransportState::Active)));
        h.apply(Event::UserTransferToggled);
        let fx = h.apply(Event::TransferTimedOut);
        assert!(fx.is_empty());
        assert!(!h.state.transfer.busy);
        assert!(h.state.transfer.last_error.is_some());
        assert_eq!(h.state.transfer.route, AudioRoute::Laptop);

        // A stale timeout after the transfer completed is harmless.
        h.apply(Event::TransferTimedOut);
        assert_eq!(h.state.transfer.route, AudioRoute::Laptop);
    }

    #[test]
    fn transfer_is_disabled_without_transport_support() {
        let mut h = Harness::new();
        h.apply(Event::CallAdded(call("/c0", CallState::Active)));
        let mut old = gateway(TransportState::Active);
        old.has_transport_interface = false;
        h.apply(Event::GatewayChanged(old));
        assert!(!h.state.transfer.supported);
        assert!(h
            .state
            .transfer
            .reason
            .as_deref()
            .unwrap()
            .contains("PipeWire"));

        let fx = h.apply(Event::UserTransferToggled);
        assert!(!has_telephony(&fx, |c| matches!(
            c,
            TelephonyCommand::SetRejectSco { .. }
        )));
        assert!(has_ui(&fx, |u| matches!(u, UiEffect::Toast { .. })));
    }

    #[test]
    fn transfer_never_claims_success_for_a_call_that_ended() {
        let mut h = Harness::new();
        h.apply(Event::CallAdded(call("/c0", CallState::Active)));
        h.apply(Event::GatewayChanged(gateway(TransportState::Active)));
        h.apply(Event::UserTransferToggled);
        h.apply(Event::CallRemoved { path: "/c0".into() });
        h.apply(Event::GatewayChanged(gateway(TransportState::Idle)));
        assert_ne!(h.state.transfer.route, AudioRoute::Phone);
    }

    #[test]
    fn phone_disconnect_marks_the_call_lost_and_recovers_on_reconnect() {
        let mut h = Harness::new();
        h.apply(Event::CallAdded(call("/c0", CallState::Active)));
        let fx = h.apply(Event::PhoneChanged(phone(false)));
        assert!(
            fx.is_empty(),
            "a plain ACL disconnect does not end the call by itself"
        );

        // The gateway disappears when HFP drops.
        let fx = h.apply(Event::GatewayRemoved { path: GW.into() });
        assert!(has_ui(&fx, |u| matches!(
            u,
            UiEffect::ScheduleEndedHide { .. }
        )));
        let view = h.view().unwrap();
        assert_eq!(view.phase, crate::core::state::CallPhase::Ended);
        assert!(h.state.ended.as_ref().unwrap().lost);
        assert_eq!(
            h.state.link_status(),
            crate::core::model::BluetoothStatus::PhonePaired
        );

        // Reconnect: HFP comes back and the status recovers.
        h.apply(Event::PhoneChanged(phone(true)));
        h.apply(Event::GatewayChanged(gateway(TransportState::Idle)));
        assert_eq!(
            h.state.link_status(),
            crate::core::model::BluetoothStatus::Ready
        );
        h.apply(Event::EndedDisplayElapsed);
        assert!(h.view().is_none());
    }

    #[test]
    fn telephony_service_loss_clears_gateways_and_calls() {
        let mut h = Harness::new();
        h.apply(Event::CallAdded(call("/c0", CallState::Active)));
        let fx = h.apply(Event::TelephonyAvailability {
            available: false,
            api_ok: false,
            note: "PipeWire restarted".into(),
        });
        assert!(h.state.calls.is_empty());
        assert!(h.state.gateways.is_empty());
        assert!(has_audio(&fx, |c| matches!(
            c,
            AudioCommand::SetCallActive { active: false, .. }
        )));
        assert_eq!(
            h.state.link_status(),
            crate::core::model::BluetoothStatus::TelephonyUnavailable
        );
    }

    #[test]
    fn overlay_expand_and_collapse_never_touch_the_call() {
        let mut h = Harness::new();
        h.apply(Event::CallAdded(call("/c0", CallState::Active)));
        let fx = h.apply(Event::OverlayToggleRequested);
        assert!(has_ui(&fx, |u| matches!(
            u,
            UiEffect::SetExpanded { expanded: true }
        )));
        assert!(h.state.overlay.expanded);
        assert!(!fx.iter().any(|e| matches!(e, Effect::Telephony(_))));

        let fx = h.apply(Event::OverlayCollapseRequested);
        assert!(has_ui(&fx, |u| matches!(
            u,
            UiEffect::SetExpanded { expanded: false }
        )));
        assert!(!h.state.overlay.expanded);

        // A second call during this one keeps the card open: that is where
        // its answer and decline buttons are.
        h.apply(Event::OverlayExpandRequested);
        let fx = h.apply(Event::CallAdded(call("/c1", CallState::Incoming)));
        assert!(!has_ui(&fx, |u| matches!(u, UiEffect::SetExpanded { .. })));
        assert!(h.state.overlay.expanded);
        assert_eq!(h.state.calls.len(), 2);

        // Toggling while hidden does nothing.
        h.state.overlay.shown = false;
        let fx = h.apply(Event::OverlayToggleRequested);
        assert!(fx.is_empty());
    }

    #[test]
    fn outside_clicks_are_released_however_an_expanded_call_ends() {
        // Every way the last call can go away while the card is open.
        let endings: [(&str, Vec<Event>); 5] = [
            (
                "hung up here",
                vec![Event::UserHangup, Event::CallRemoved { path: "/c0".into() }],
            ),
            (
                "the other side hung up",
                vec![Event::CallRemoved { path: "/c0".into() }],
            ),
            (
                "the call reported that it disconnected",
                vec![Event::CallChanged(call("/c0", CallState::Disconnected))],
            ),
            (
                "the Bluetooth link dropped",
                vec![Event::GatewayRemoved { path: GW.into() }],
            ),
            (
                "the telephony service went away",
                vec![Event::TelephonyAvailability {
                    available: false,
                    api_ok: false,
                    note: String::new(),
                }],
            ),
        ];
        for (how, events) in endings {
            let mut h = Harness::new();
            h.apply(Event::CallAdded(call("/c0", CallState::Active)));
            h.apply(Event::OverlayExpandRequested);
            assert!(h.state.overlay_captures_outside_clicks(), "{how}");

            for event in events {
                h.apply(event);
            }
            assert!(!h.state.has_calls(), "{how}");
            assert!(
                !h.state.overlay_captures_outside_clicks(),
                "{how}: released as soon as the call is gone"
            );
            // The card says that the call ended for a moment ...
            assert!(h.state.overlay.shown, "{how}");

            // ... then goes away, collapsed for the next call.
            let fx = h.apply(Event::EndedDisplayElapsed);
            assert!(has_ui(&fx, |u| matches!(u, UiEffect::HideOverlay)), "{how}");
            assert!(!h.state.overlay.shown, "{how}");
            assert!(!h.state.overlay.expanded, "{how}");
            assert!(!h.state.overlay_captures_outside_clicks(), "{how}");

            // The next call starts as the pill and catches nothing.
            h.apply(Event::TelephonyAvailability {
                available: true,
                api_ok: true,
                note: String::new(),
            });
            h.apply(Event::GatewayChanged(gateway(TransportState::Idle)));
            h.apply(Event::CallAdded(call("/c1", CallState::Incoming)));
            assert!(h.state.overlay.shown, "{how}");
            assert!(!h.state.overlay.expanded, "{how}");
            assert!(!h.state.overlay_captures_outside_clicks(), "{how}");
        }
    }

    #[test]
    fn outside_clicks_are_only_caught_for_an_open_card_during_a_call() {
        let mut h = Harness::new();
        assert!(!h.state.overlay_captures_outside_clicks());

        h.apply(Event::CallAdded(call("/c0", CallState::Active)));
        assert!(
            !h.state.overlay_captures_outside_clicks(),
            "the pill never catches clicks"
        );
        h.apply(Event::OverlayExpandRequested);
        assert!(h.state.overlay_captures_outside_clicks());
        h.apply(Event::OverlayCollapseRequested);
        assert!(!h.state.overlay_captures_outside_clicks());

        // While another call is still up, the open card keeps the behaviour.
        h.apply(Event::OverlayExpandRequested);
        h.apply(Event::CallAdded(call("/c1", CallState::Waiting)));
        h.apply(Event::CallRemoved { path: "/c0".into() });
        assert!(h.state.has_calls());
        assert!(h.state.overlay_captures_outside_clicks());

        // The setting turns it off altogether.
        let mut settings = h.state.settings.clone();
        settings.collapse_on_outside_click = false;
        h.apply(Event::SettingsChanged(settings));
        assert!(h.state.overlay.expanded);
        assert!(!h.state.overlay_captures_outside_clicks());
    }

    #[test]
    fn dialer_opens_only_on_request_and_loads_data_lazily() {
        let mut h = Harness::new();
        assert!(!h.state.dialer.visible);
        h.apply(Event::CallAdded(call("/c0", CallState::Incoming)));
        assert!(!h.state.dialer.visible, "calls never open the dialer");

        let fx = h.apply(Event::DialerToggleRequested);
        assert!(has_ui(&fx, |u| matches!(u, UiEffect::ShowDialer { .. })));
        assert!(h.state.dialer.visible);

        let fx = h.apply(Event::DialerTabChanged(DialerTab::Contacts));
        assert!(fx
            .iter()
            .any(|e| matches!(e, Effect::Pbap(PbapCommand::LoadContacts { .. }))));
        assert!(h.state.contacts.get(ADDR).unwrap().loading);

        // A second switch while loading does not start another pull.
        h.apply(Event::DialerTabChanged(DialerTab::Keypad));
        let fx = h.apply(Event::DialerTabChanged(DialerTab::Contacts));
        assert!(!fx.iter().any(|e| matches!(e, Effect::Pbap(_))));

        h.apply(Event::ContactsLoaded {
            address: ADDR.into(),
            contacts: vec![Contact {
                id: "1".into(),
                display_name: "Ada".into(),
                family_name: None,
                given_name: None,
                numbers: vec![crate::contacts::ContactNumber::new("5550101234")],
                photo_mime: None,
                photo: None,
            }],
            from_cache: false,
        });
        let fx = h.apply(Event::DialerTabChanged(DialerTab::Keypad));
        assert!(fx.is_empty());
        let fx = h.apply(Event::DialerTabChanged(DialerTab::Contacts));
        assert!(
            !fx.iter().any(|e| matches!(e, Effect::Pbap(_))),
            "fresh cache"
        );

        // Recents are refreshed every time the tab opens.
        let fx = h.apply(Event::DialerTabChanged(DialerTab::Recents));
        assert!(fx.iter().any(|e| matches!(
            e,
            Effect::Pbap(PbapCommand::LoadRecents { refresh: true, .. })
        )));

        let fx = h.apply(Event::DialerToggleRequested);
        assert!(has_ui(&fx, |u| matches!(u, UiEffect::HideDialer)));
    }

    #[test]
    fn keypad_keys_dial_or_send_tones_depending_on_the_call() {
        let mut h = Harness::new();
        for key in ['1', '2', '+', '#'] {
            h.apply(Event::DialerKeyPressed { key });
        }
        assert_eq!(h.state.dialer.input, "12+#");
        h.apply(Event::DialerBackspace);
        assert_eq!(h.state.dialer.input, "12+");
        // Letters and punctuation never reach the number field.
        h.apply(Event::DialerKeyPressed { key: 'a' });
        h.apply(Event::DialerKeyPressed { key: ' ' });
        assert_eq!(h.state.dialer.input, "12+");

        // No number: nothing to dial.
        h.apply(Event::DialerInputChanged {
            input: String::new(),
        });
        let fx = h.apply(Event::DialerCallPressed);
        assert!(has_ui(&fx, |u| matches!(u, UiEffect::Toast { .. })));
        assert!(!has_telephony(&fx, |c| matches!(
            c,
            TelephonyCommand::Dial { .. }
        )));

        h.apply(Event::DialerInputChanged {
            input: "555".into(),
        });
        let fx = h.apply(Event::DialerCallPressed);
        assert!(has_telephony(&fx, |c| matches!(
            c,
            TelephonyCommand::Dial { number, .. } if number == "555"
        )));

        // During a connected call the same keys send tones.
        h.apply(Event::CallAdded(call("/c0", CallState::Active)));
        let fx = h.apply(Event::DialerKeyPressed { key: '9' });
        assert!(has_telephony(&fx, |c| matches!(
            c,
            TelephonyCommand::SendTones { tones, .. } if tones == "9"
        )));
        assert_eq!(h.state.dialer.tones, "9");
        assert!(
            h.state.dialer.input.is_empty(),
            "tones never touch the number field"
        );
        // Backspace cannot unsend a tone.
        h.apply(Event::DialerBackspace);
        assert_eq!(h.state.dialer.tones, "9");

        let fx = h.apply(Event::DialerCallPressed);
        assert!(has_telephony(&fx, |c| matches!(
            c,
            TelephonyCommand::Hangup { .. }
        )));

        // A ringing call is not connected: keys still dial.
        h.apply(Event::CallRemoved { path: "/c0".into() });
        h.apply(Event::EndedDisplayElapsed);
        h.apply(Event::CallAdded(call("/c1", CallState::Incoming)));
        h.apply(Event::DialerKeyPressed { key: '1' });
        assert_eq!(h.state.dialer.input, "1");
    }

    #[test]
    fn search_queries_and_open_contact_are_part_of_the_dialer_state() {
        let mut h = Harness::new();
        h.apply(Event::ContactsQueryChanged {
            query: "ada".into(),
        });
        h.apply(Event::RecentsQueryChanged {
            query: "555".into(),
        });
        h.apply(Event::ContactOpened {
            id: Some("1".into()),
        });
        assert_eq!(h.state.dialer.contacts_query, "ada");
        assert_eq!(h.state.dialer.recents_query, "555");
        assert_eq!(h.state.dialer.open_contact.as_deref(), Some("1"));
        assert_eq!(
            h.state.open_contact().map(|c| c.id.as_str()),
            None,
            "not loaded"
        );

        // Switching tab closes the details view.
        h.apply(Event::DialerTabChanged(DialerTab::Keypad));
        assert_eq!(h.state.dialer.open_contact, None);
    }

    #[test]
    fn dialer_input_is_filtered_and_limited() {
        let mut h = Harness::new();
        h.apply(Event::DialerInputChanged {
            input: "+1 (555) abc 010-1234".into(),
        });
        assert_eq!(h.state.dialer.input, "+15550101234");
        h.apply(Event::DialerInputChanged {
            input: "9".repeat(200),
        });
        assert_eq!(h.state.dialer.input.len(), DIAL_MAX_LEN);
    }

    #[test]
    fn settings_changes_are_persisted_and_applied() {
        let mut h = Harness::new();
        h.apply(Event::CallAdded(call("/c0", CallState::Incoming)));
        assert!(h.state.overlay.shown);

        let mut settings = h.state.settings.clone();
        settings.floating_enabled = false;
        settings.start_on_login = false;
        settings.position = Position::TopLeft;
        let fx = h.apply(Event::SettingsChanged(settings));
        assert!(fx
            .iter()
            .any(|e| matches!(e, Effect::Settings(SettingsEffect::Save(_)))));
        assert!(fx.iter().any(|e| matches!(
            e,
            Effect::Settings(SettingsEffect::SetAutostart { enabled: false })
        )));
        assert!(has_ui(&fx, |u| matches!(u, UiEffect::HideOverlay)));

        // Re-applying the same settings is a no-op.
        let fx = h.apply(Event::SettingsChanged(h.state.settings.clone()));
        assert!(fx.is_empty());
    }

    #[test]
    fn turning_persistence_off_removes_the_stored_phonebook() {
        let mut h = Harness::new();
        let mut settings = h.state.settings.clone();
        settings.persist_cache = true;
        let fx = h.apply(Event::SettingsChanged(settings.clone()));
        assert!(!fx.contains(&Effect::Pbap(PbapCommand::ClearCache)));

        settings.persist_cache = false;
        let fx = h.apply(Event::SettingsChanged(settings));
        assert!(fx.contains(&Effect::Pbap(PbapCommand::ClearCache)));
    }

    #[test]
    fn autostart_toggle_flips_the_setting_and_is_persisted() {
        let mut h = Harness::new();
        assert!(h.state.settings.start_on_login);
        let fx = h.apply(Event::AutostartToggled);
        assert!(!h.state.settings.start_on_login);
        assert!(fx.iter().any(|e| matches!(
            e,
            Effect::Settings(SettingsEffect::SetAutostart { enabled: false })
        )));
        assert!(fx
            .iter()
            .any(|e| matches!(e, Effect::Settings(SettingsEffect::Save(_)))));
        let fx = h.apply(Event::QuitRequested);
        assert!(fx.is_empty());
    }

    #[test]
    fn reduced_motion_follows_the_desktop_setting() {
        let mut h = Harness::new();
        assert!(h.state.animations_enabled());
        h.apply(Event::ReducedMotionChanged { enabled: true });
        assert!(!h.state.animations_enabled());
        h.apply(Event::ReducedMotionChanged { enabled: false });
        assert!(h.state.animations_enabled());

        let mut settings = h.state.settings.clone();
        settings.reduced_motion = ReducedMotion::Never;
        h.apply(Event::SettingsChanged(settings));
        h.apply(Event::ReducedMotionChanged { enabled: true });
        assert!(h.state.animations_enabled());
    }

    #[test]
    fn audio_watch_follows_the_selected_phone() {
        let mut h = Harness::new();
        let mut other = phone(true);
        other.address = "11:22:33:44:55:66".into();
        other.path = "/org/bluez/hci0/dev_11_22_33_44_55_66".into();
        // The selected phone does not change just because another one paired.
        let fx = h.apply(Event::PhoneChanged(other));
        assert!(!has_audio(&fx, |c| matches!(
            c,
            AudioCommand::WatchPhone { .. }
        )));

        let mut settings = h.state.settings.clone();
        settings.selected_phone = Some("11:22:33:44:55:66".into());
        let fx = h.apply(Event::SettingsChanged(settings));
        assert!(has_audio(&fx, |c| matches!(
            c,
            AudioCommand::WatchPhone { address: Some(a) } if a == "11:22:33:44:55:66"
        )));

        let fx = h.apply(Event::PhoneRemoved {
            address: "11:22:33:44:55:66".into(),
        });
        assert!(has_audio(&fx, |c| matches!(
            c,
            AudioCommand::WatchPhone { address: Some(a) } if a == ADDR
        )));
    }

    #[test]
    fn resume_asks_every_service_to_refresh() {
        let mut h = Harness::new();
        let fx = h.apply(Event::SystemResumed);
        assert!(fx.contains(&Effect::Bluetooth(BluetoothCommand::Refresh)));
        assert!(fx.contains(&Effect::Telephony(TelephonyCommand::Refresh)));
        assert!(fx.contains(&Effect::Audio(AudioCommand::Refresh)));
    }

    #[test]
    fn cache_clearing_resets_phonebook_state() {
        let mut h = Harness::new();
        h.apply(Event::DialerTabChanged(DialerTab::Contacts));
        h.apply(Event::ContactsLoaded {
            address: ADDR.into(),
            contacts: Vec::new(),
            from_cache: false,
        });
        assert!(h.state.contacts.contains_key(ADDR));
        let fx = h.apply(Event::ClearCacheRequested);
        assert!(h.state.contacts.is_empty());
        assert!(fx.contains(&Effect::Pbap(PbapCommand::ClearCache)));
    }
}
