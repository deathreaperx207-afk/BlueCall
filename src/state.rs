//! Pure call-state machine and pill presentation logic — no I/O, fully unit tested.
//!
//! The orchestrator feeds `TelephonyEvent`s into a [`CallBook`] and asks the
//! [`PillPresenter`] what the UI should do. Privacy note: `Debug` impls redact
//! phone numbers so accidental logging never leaks them.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallPhase {
    Incoming,
    Waiting,
    Dialing,
    Alerting,
    Active,
    Held,
    Disconnected,
}

impl CallPhase {
    /// Parse the PipeWire Telephony `State` string.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "incoming" => Some(CallPhase::Incoming),
            "waiting" => Some(CallPhase::Waiting),
            "dialing" => Some(CallPhase::Dialing),
            "alerting" => Some(CallPhase::Alerting),
            "active" => Some(CallPhase::Active),
            "held" => Some(CallPhase::Held),
            "disconnected" => Some(CallPhase::Disconnected),
            _ => None,
        }
    }

    pub fn is_live(self) -> bool {
        !matches!(self, CallPhase::Disconnected)
    }

    /// Subtitle shown on the pill.
    pub fn subtitle(self) -> &'static str {
        match self {
            CallPhase::Incoming => "Incoming call",
            CallPhase::Waiting => "Call waiting",
            CallPhase::Dialing | CallPhase::Alerting => "Calling…",
            CallPhase::Active => "Call in progress",
            CallPhase::Held => "On hold",
            CallPhase::Disconnected => "Call ended",
        }
    }
}

#[derive(Clone)]
pub struct CallerInfo {
    pub number: Option<String>,
    pub name: Option<String>,
}

impl CallerInfo {
    pub fn empty() -> Self {
        Self {
            number: None,
            name: None,
        }
    }

    /// Large label: name when supplied, else the number, else "Unknown caller".
    pub fn display_name(&self) -> String {
        if let Some(n) = self.name.as_deref() {
            let t = n.trim();
            if !t.is_empty() {
                return t.to_string();
            }
        }
        if let Some(n) = self.number.as_deref() {
            let t = n.trim();
            if !t.is_empty() {
                return t.to_string();
            }
        }
        "Unknown caller".to_string()
    }

    /// Small label (the number, when it differs from the display name).
    /// The number to show as a *secondary* line. `None` when it would be
    /// redundant (no separate caller name, or name identical to the number).
    pub fn display_number(&self) -> Option<String> {
        let n = self.number.as_deref()?.trim().to_string();
        if n.is_empty() {
            return None;
        }
        match self.name.as_deref().map(str::trim) {
            Some(name) if name != n => Some(n),
            _ => None,
        }
    }

    pub fn with_name(mut self, name: Option<String>) -> Self {
        self.name = name.filter(|s| !s.trim().is_empty());
        self
    }

    pub fn with_number(mut self, number: Option<String>) -> Self {
        self.number = number.filter(|s| !s.trim().is_empty());
        self
    }
}

impl std::fmt::Debug for CallerInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CallerInfo")
            .field("name", &self.name)
            .field("number", &crate::logger::redact_maybe_number(&self.number))
            .finish()
    }
}

#[derive(Clone)]
pub struct CallRecord {
    pub path: String,
    pub phase: CallPhase,
    pub info: CallerInfo,
    /// When the call became active (for the elapsed timer).
    pub active_since: Option<Instant>,
}

impl CallRecord {
    pub fn elapsed(&self) -> Option<std::time::Duration> {
        self.active_since.map(|t| t.elapsed())
    }
}

impl std::fmt::Debug for CallRecord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CallRecord")
            .field("path", &self.path)
            .field("phase", &self.phase)
            .field("info", &self.info)
            .finish()
    }
}

/// Authoritative view of all telephony calls.
#[derive(Default)]
pub struct CallBook {
    calls: HashMap<String, CallRecord>,
}

impl CallBook {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.calls.len()
    }

    pub fn is_empty(&self) -> bool {
        self.calls.is_empty()
    }

    pub fn get(&self, path: &str) -> Option<&CallRecord> {
        self.calls.get(path)
    }

    pub fn all(&self) -> impl Iterator<Item = &CallRecord> {
        self.calls.values()
    }

    /// Upsert a call from (partial) telephony properties. Returns true when
    /// something *meaningful* changed (i.e. the duplicate-event filter).
    pub fn upsert(
        &mut self,
        path: &str,
        state: Option<&str>,
        number: Option<String>,
        name: Option<String>,
    ) -> bool {
        let parsed = state.and_then(CallPhase::parse);
        let number = number.filter(|s| !s.trim().is_empty());
        let name = name.filter(|s| !s.trim().is_empty());

        match self.calls.get_mut(path) {
            None => {
                let phase = parsed.unwrap_or(CallPhase::Disconnected);
                let active_since = matches!(phase, CallPhase::Active).then(Instant::now);
                self.calls.insert(
                    path.to_string(),
                    CallRecord {
                        path: path.to_string(),
                        phase,
                        info: CallerInfo::empty().with_number(number).with_name(name),
                        active_since,
                    },
                );
                true
            }
            Some(rec) => {
                let mut changed = false;
                if let Some(phase) = parsed {
                    if rec.phase != phase {
                        rec.phase = phase;
                        changed = true;
                        if phase == CallPhase::Active {
                            rec.active_since = Some(Instant::now());
                        } else if phase == CallPhase::Disconnected {
                            rec.active_since = None;
                        }
                    }
                }
                if number.is_some() && rec.info.number != number {
                    rec.info.number = number;
                    changed = true;
                }
                if name.is_some() && rec.info.name != name {
                    rec.info.name = name;
                    changed = true;
                }
                changed
            }
        }
    }

    pub fn remove(&mut self, path: &str) -> bool {
        self.calls.remove(path).is_some()
    }

    /// Drop calls that are no longer live (e.g. after a service restart).
    pub fn retain_live(&mut self) {
        self.calls.retain(|_, c| c.phase.is_live());
    }

    pub fn clear(&mut self) {
        self.calls.clear();
    }

    /// The call the pill should currently show, by priority:
    /// incoming/waiting > active/dialing/alerting > held.
    pub fn focus_call(&self) -> Option<&CallRecord> {
        let mut best: Option<&CallRecord> = None;
        let mut best_rank = 99u8;
        for c in self.calls.values() {
            let rank = match c.phase {
                CallPhase::Incoming | CallPhase::Waiting => 0,
                CallPhase::Active | CallPhase::Dialing | CallPhase::Alerting => 1,
                CallPhase::Held => 2,
                CallPhase::Disconnected => continue,
            };
            if rank < best_rank {
                best_rank = rank;
                best = Some(c);
            }
        }
        best
    }

    pub fn has_live(&self) -> bool {
        self.calls.values().any(|c| c.phase.is_live())
    }
}

impl std::fmt::Debug for CallBook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_map().entries(self.calls.iter()).finish()
    }
}

#[derive(Debug, Clone)]
pub enum UiDirective {
    Nothing,
    ShowIncoming {
        call_path: String,
        caller: CallerInfo,
        waiting: bool,
    },
    ShowActive {
        call_path: String,
        caller: CallerInfo,
    },
    ShowHeld {
        call_path: String,
        caller: CallerInfo,
    },
    ShowEnded {
        call_path: String,
        caller: CallerInfo,
    },
    Hide,
}

/// Actions the orchestrator must take alongside a directive.
#[derive(Debug, Clone)]
pub enum SideEffect {
    /// Show the fallback desktop notification (once per call).
    NotifyIncoming {
        call_path: String,
        caller: CallerInfo,
    },
    /// The call left the incoming phase; close its notification.
    CloseIncomingNotification { call_path: String },
}

#[derive(Clone, PartialEq, Debug, Default)]
enum Shown {
    #[default]
    Nothing,
    Incoming(String),
    Call(String),
    Ended(String),
}

/// Stateful presenter: turns book+status into UI directives with dedup rules.
#[derive(Default)]
pub struct PillPresenter {
    notified: HashSet<String>,
    shown: Shown,
    hide_pending: bool,
}

impl PillPresenter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Recompute the directive for the current book.
    ///
    /// `presented_end` should be true while the orchestrator is still in the
    /// grace period showing a "call ended" pill.
    pub fn compute(&mut self, book: &CallBook) -> (UiDirective, Vec<SideEffect>) {
        let mut effects = Vec::new();

        let focus = book.focus_call().cloned();

        // Close stale incoming notification for a call that left the
        // incoming phase or disappeared entirely.
        if let Shown::Incoming(path) = &self.shown {
            let still_incoming = focus
                .as_ref()
                .map(|c| {
                    c.path == *path && matches!(c.phase, CallPhase::Incoming | CallPhase::Waiting)
                })
                .unwrap_or(false);
            if !still_incoming {
                effects.push(SideEffect::CloseIncomingNotification {
                    call_path: path.clone(),
                });
            }
        }

        let directive = match &focus {
            None => {
                if let Shown::Ended(_) = self.shown {
                    UiDirective::Nothing // keep the ended pill until hide fires
                } else if matches!(self.shown, Shown::Nothing) {
                    UiDirective::Nothing
                } else {
                    // Hide only when the shown call has left the book. A call
                    // that is still present but disconnected keeps the pill
                    // alive — the ended flow (call_ended → ShowEnded → Hide)
                    // resolves it without a hide/show flicker.
                    let shown_gone = match &self.shown {
                        Shown::Incoming(p) | Shown::Call(p) | Shown::Ended(p) => {
                            book.get(p).is_none()
                        }
                        Shown::Nothing => true,
                    };
                    if shown_gone {
                        self.shown = Shown::Nothing;
                        UiDirective::Hide
                    } else {
                        UiDirective::Nothing
                    }
                }
            }
            Some(call) => {
                let new_kind = match call.phase {
                    CallPhase::Incoming | CallPhase::Waiting => {
                        if !self.notified.contains(&call.path) {
                            self.notified.insert(call.path.clone());
                            effects.push(SideEffect::NotifyIncoming {
                                call_path: call.path.clone(),
                                caller: call.info.clone(),
                            });
                        }
                        Shown::Incoming(call.path.clone())
                    }
                    CallPhase::Active | CallPhase::Dialing | CallPhase::Alerting => {
                        Shown::Call(call.path.clone())
                    }
                    CallPhase::Held => Shown::Call(call.path.clone()),
                    CallPhase::Disconnected => Shown::Nothing,
                };

                if self.same_shown(&new_kind, call.path.as_str()) {
                    UiDirective::Nothing
                } else {
                    self.shown = new_kind;
                    self.hide_pending = false;
                    match call.phase {
                        CallPhase::Incoming => UiDirective::ShowIncoming {
                            call_path: call.path.clone(),
                            caller: call.info.clone(),
                            waiting: false,
                        },
                        CallPhase::Waiting => UiDirective::ShowIncoming {
                            call_path: call.path.clone(),
                            caller: call.info.clone(),
                            waiting: true,
                        },
                        CallPhase::Active | CallPhase::Dialing | CallPhase::Alerting => {
                            UiDirective::ShowActive {
                                call_path: call.path.clone(),
                                caller: call.info.clone(),
                            }
                        }
                        CallPhase::Held => UiDirective::ShowHeld {
                            call_path: call.path.clone(),
                            caller: call.info.clone(),
                        },
                        CallPhase::Disconnected => UiDirective::Nothing,
                    }
                }
            }
        };

        (directive, effects)
    }

    /// When the last live call is gone, show the brief "call ended" pill.
    /// Returns Some(directive) exactly once per ended call.
    pub fn call_ended(&mut self, call_path: &str, caller: &CallerInfo) -> Option<UiDirective> {
        if matches!(&self.shown, Shown::Ended(p) if p == call_path) {
            return None;
        }
        self.shown = Shown::Ended(call_path.to_string());
        self.hide_pending = true;
        Some(UiDirective::ShowEnded {
            call_path: call_path.to_string(),
            caller: caller.clone(),
        })
    }

    pub fn hide_pending(&self) -> bool {
        self.hide_pending
    }

    pub fn clear_shown(&mut self) {
        self.shown = Shown::Nothing;
        self.hide_pending = false;
    }

    fn same_shown(&self, kind: &Shown, path: &str) -> bool {
        match (&self.shown, kind) {
            (Shown::Incoming(a), Shown::Incoming(b)) if a == b && path == a => true,
            (Shown::Call(a), Shown::Call(b)) if a == b && path == a => true,
            _ => false,
        }
    }

    /// Test hook: was a call already notified?
    pub fn is_notified(&self, path: &str) -> bool {
        self.notified.contains(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book_with(path: &str, phase: CallPhase, number: &str, name: Option<&str>) -> CallBook {
        let mut b = CallBook::new();
        b.upsert(
            path,
            Some(phase_str(phase)),
            Some(number.to_string()),
            name.map(String::from),
        );
        b
    }

    fn phase_str(p: CallPhase) -> &'static str {
        match p {
            CallPhase::Incoming => "incoming",
            CallPhase::Waiting => "waiting",
            CallPhase::Dialing => "dialing",
            CallPhase::Alerting => "alerting",
            CallPhase::Active => "active",
            CallPhase::Held => "held",
            CallPhase::Disconnected => "disconnected",
        }
    }

    #[test]
    fn parses_all_documented_states() {
        for s in [
            "incoming",
            "waiting",
            "dialing",
            "alerting",
            "active",
            "held",
            "disconnected",
        ] {
            assert!(CallPhase::parse(s).is_some(), "state {s} must parse");
        }
        assert_eq!(CallPhase::parse("bogus"), None);
        assert_eq!(CallPhase::parse(""), None);
    }

    #[test]
    fn caller_display_fallbacks() {
        let c = CallerInfo::empty()
            .with_name(Some("Mom".into()))
            .with_number(Some("+15551234567".into()));
        assert_eq!(c.display_name(), "Mom");
        assert_eq!(c.display_number().as_deref(), Some("+15551234567"));

        let c = CallerInfo::empty().with_number(Some("+15550001111".into()));
        assert_eq!(c.display_name(), "+15550001111");
        assert_eq!(c.display_number(), None);

        let c = CallerInfo::empty();
        assert_eq!(c.display_name(), "Unknown caller");
    }

    #[test]
    fn incoming_shows_once_and_notifies_once() {
        let mut b = book_with("/c1", CallPhase::Incoming, "+15551112222", Some("Mom"));
        let mut p = PillPresenter::new();
        let (d, fx) = p.compute(&b);
        assert!(matches!(
            d,
            UiDirective::ShowIncoming { waiting: false, .. }
        ));
        assert!(matches!(fx.as_slice(), [SideEffect::NotifyIncoming { .. }]));

        // Duplicate PropertiesChanged with identical content: no directive, no notify.
        b.upsert(
            "/c1",
            Some("incoming"),
            Some("+15551112222".into()),
            Some("Mom".into()),
        );
        let (d, fx) = p.compute(&b);
        assert!(matches!(d, UiDirective::Nothing));
        assert!(fx.is_empty());
        assert!(p.is_notified("/c1"));
    }

    #[test]
    fn answer_transition() {
        let mut b = book_with("/c1", CallPhase::Incoming, "+15550000000", None);
        let mut p = PillPresenter::new();
        let _ = p.compute(&b);

        b.upsert("/c1", Some("active"), None, None);
        let (d, fx) = p.compute(&b);
        assert!(matches!(d, UiDirective::ShowActive { .. }));
        assert!(
            matches!(fx.as_slice(), [SideEffect::CloseIncomingNotification { call_path } ] if call_path == "/c1")
        );
    }

    #[test]
    fn declined_call_shows_ended_then_hide() {
        let mut b = book_with("/c1", CallPhase::Incoming, "+15550000000", None);
        let mut p = PillPresenter::new();
        let _ = p.compute(&b);

        b.upsert("/c1", Some("disconnected"), None, None);
        let (d, _fx) = p.compute(&b);
        assert!(matches!(d, UiDirective::Nothing));

        let ended = p.call_ended("/c1", &b.get("/c1").unwrap().info);
        assert!(matches!(ended, Some(UiDirective::ShowEnded { .. })));
        // second time: no repeat
        assert!(p.call_ended("/c1", &b.get("/c1").unwrap().info).is_none());

        b.remove("/c1");
        let (d, fx) = p.compute(&b);
        assert!(matches!(d, UiDirective::Nothing));
        assert!(fx.is_empty());
        assert!(p.hide_pending());
    }

    #[test]
    fn waiting_call_is_supported() {
        let b = book_with("/c2", CallPhase::Waiting, "+15559998888", None);
        let mut p = PillPresenter::new();
        let (d, fx) = p.compute(&b);
        assert!(matches!(d, UiDirective::ShowIncoming { waiting: true, .. }));
        assert!(matches!(fx.as_slice(), [SideEffect::NotifyIncoming { .. }]));
    }

    #[test]
    fn held_call_shows_held() {
        let b = book_with("/c3", CallPhase::Held, "+15553334444", Some("Work"));
        let mut p = PillPresenter::new();
        let (d, _) = p.compute(&b);
        assert!(matches!(d, UiDirective::ShowHeld { .. }));
    }

    #[test]
    fn incoming_beats_active() {
        let mut b = CallBook::new();
        b.upsert("/a", Some("active"), Some("100".into()), None);
        let mut p = PillPresenter::new();
        let _ = p.compute(&b);

        b.upsert("/b", Some("incoming"), Some("200".into()), None);
        let (d, _) = p.compute(&b);
        assert!(matches!(d, UiDirective::ShowIncoming { .. }));
    }

    #[test]
    fn restore_mute_after_last_call_ends() {
        // The orchestrator triggers mute restore when the book goes empty;
        // presenter must not emit extra effects afterwards.
        let mut b = book_with("/c1", CallPhase::Active, "+1555", None);
        let mut p = PillPresenter::new();
        let _ = p.compute(&b);
        b.upsert("/c1", Some("disconnected"), None, None);
        let ended = p.call_ended(
            "/c1",
            &CallerInfo::empty().with_number(Some("+1555".into())),
        );
        assert!(ended.is_some());
        b.remove("/c1");
        let (_, fx) = p.compute(&b);
        assert!(fx.is_empty());
    }

    #[test]
    fn duplicate_call_added_is_ignored() {
        let mut b = CallBook::new();
        assert!(b.upsert("/x", Some("incoming"), Some("1".into()), None));
        assert!(!b.upsert("/x", Some("incoming"), Some("1".into()), None));
    }

    #[test]
    fn unknown_state_defaults_disconnected() {
        let mut b = CallBook::new();
        b.upsert("/x", Some("weird-state"), None, None);
        assert_eq!(b.get("/x").unwrap().phase, CallPhase::Disconnected);
        assert!(!b.has_live());
    }

    #[test]
    fn retain_live_drops_dead_calls() {
        let mut b = CallBook::new();
        b.upsert("/x", Some("active"), None, None);
        b.upsert("/y", Some("disconnected"), None, None);
        b.retain_live();
        assert!(b.get("/y").is_none());
        assert!(b.get("/x").is_some());
    }
}
