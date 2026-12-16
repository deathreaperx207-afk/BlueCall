//! Integration tests for the PipeWire telephony actor against a simulated
//! `org.pipewire.Telephony` service that speaks the real wire protocol.

use std::time::Duration;

use bluecall::bus::{BusHandle, BusKind};
use bluecall::core::event::{CallOperation, Event, TelephonyCommand, UiEffect};
use bluecall::core::model::{CallState, TransportState};
use bluecall::core::reducer::reduce;
use bluecall::core::state::AppState;
use bluecall::core::time::{Clock, Timestamp};
use bluecall::sim::telephony::{CallData, MockError, MockTelephony};
use bluecall::telephony;

const ADDR: &str = "AA:BB:CC:DD:EE:FF";
const WAIT: Duration = Duration::from_secs(5);

struct Harness {
    mock: MockTelephony,
    events: async_channel::Receiver<Event>,
    commands: tokio::sync::mpsc::UnboundedSender<TelephonyCommand>,
}

impl Harness {
    async fn start() -> Self {
        let (mock, conn) = MockTelephony::start().await.expect("mock starts");
        let (tx, rx) = async_channel::unbounded();
        let commands = telephony::spawn(BusHandle::fixed(BusKind::Session, conn), tx, Clock::new());
        let harness = Self {
            mock,
            events: rx,
            commands,
        };
        harness
            .expect("service availability", |e| {
                matches!(
                    e,
                    Event::TelephonyAvailability {
                        available: true,
                        api_ok: true,
                        ..
                    }
                )
                .then_some(())
            })
            .await;
        harness
    }

    /// Waits for the first event matching `pred`.
    async fn expect<T>(&self, what: &str, pred: impl Fn(&Event) -> Option<T>) -> T {
        let deadline = tokio::time::Instant::now() + WAIT;
        loop {
            let event = tokio::time::timeout_at(deadline, self.events.recv())
                .await
                .unwrap_or_else(|_| {
                    panic!(
                        "timed out waiting for {what}; mock log: {:?}",
                        self.mock.log()
                    )
                })
                .expect("event channel closed");
            if let Some(value) = pred(&event) {
                return value;
            }
        }
    }

    async fn wait_for_log(&self, entry: &str) {
        let deadline = tokio::time::Instant::now() + WAIT;
        loop {
            if self.mock.log().iter().any(|l| l == entry) {
                return;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for log entry {entry:?}; log: {:?}",
                self.mock.log()
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// Asserts that no event matching `pred` arrives within `window`.
    async fn expect_none(&self, what: &str, window: Duration, pred: impl Fn(&Event) -> bool) {
        let deadline = tokio::time::Instant::now() + window;
        while let Ok(Ok(event)) = tokio::time::timeout_at(deadline, self.events.recv()).await {
            assert!(!pred(&event), "unexpected {what}: {event:?}");
        }
    }
}

fn is_call_state(path: &str, state: CallState) -> impl Fn(&Event) -> Option<()> + '_ {
    move |event| match event {
        Event::CallAdded(c) | Event::CallChanged(c) if c.path == path && c.state == state => {
            Some(())
        }
        _ => None,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn discovers_gateways_and_calls_that_exist_at_startup() {
    let (mock, conn) = MockTelephony::start().await.unwrap();
    let gateway = mock.add_gateway(ADDR).await.unwrap();
    let call = mock
        .add_call(&gateway, CallData::active("+15550101234"))
        .await
        .unwrap();

    let (tx, rx) = async_channel::unbounded();
    let _commands = telephony::spawn(BusHandle::fixed(BusKind::Session, conn), tx, Clock::new());

    let mut seen_gateway = false;
    let mut seen_call = false;
    let deadline = tokio::time::Instant::now() + WAIT;
    while !(seen_gateway && seen_call) {
        let event = tokio::time::timeout_at(deadline, rx.recv())
            .await
            .expect("timed out")
            .unwrap();
        match event {
            Event::GatewayChanged(g) => {
                assert_eq!(g.path, gateway);
                assert_eq!(g.address, ADDR);
                assert!(g.has_transport_interface);
                assert_eq!(g.transport_state, TransportState::Idle);
                seen_gateway = true;
            }
            Event::CallAdded(c) => {
                assert_eq!(c.path, call);
                assert_eq!(c.gateway, gateway);
                assert_eq!(c.state, CallState::Active);
                assert_eq!(c.line_identification.as_deref(), Some("+15550101234"));
                seen_call = true;
            }
            _ => {}
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn incoming_call_is_detected_answered_and_ended() {
    let h = Harness::start().await;
    let gateway = h.mock.add_gateway(ADDR).await.unwrap();
    h.expect("gateway", |e| {
        matches!(e, Event::GatewayChanged(g) if g.path == gateway).then_some(())
    })
    .await;

    let call = h
        .mock
        .add_call(&gateway, CallData::incoming("+15550101234"))
        .await
        .unwrap();
    h.expect("incoming call", is_call_state(&call, CallState::Incoming))
        .await;

    h.commands
        .send(TelephonyCommand::Answer {
            gateway: gateway.clone(),
            path: call.clone(),
        })
        .unwrap();
    h.wait_for_log(&format!("Answer {call}")).await;
    h.expect(
        "call becomes active",
        is_call_state(&call, CallState::Active),
    )
    .await;
    assert_eq!(h.mock.call_state(&call).as_deref(), Some("active"));

    // The remote party hangs up: state first, then the object disappears.
    h.mock.set_call_state(&call, "disconnected").await.unwrap();
    h.expect(
        "disconnected",
        is_call_state(&call, CallState::Disconnected),
    )
    .await;
    h.mock.remove_call(&call).await.unwrap();
    h.expect("call removed", |e| {
        matches!(e, Event::CallRemoved { path } if path == &call).then_some(())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn declining_an_incoming_call_hangs_it_up() {
    let h = Harness::start().await;
    let gateway = h.mock.add_gateway(ADDR).await.unwrap();
    let call = h
        .mock
        .add_call(&gateway, CallData::incoming("+15550109999"))
        .await
        .unwrap();
    h.expect("incoming call", is_call_state(&call, CallState::Incoming))
        .await;

    h.commands
        .send(TelephonyCommand::Hangup {
            gateway: gateway.clone(),
            path: call.clone(),
        })
        .unwrap();
    h.wait_for_log(&format!("Hangup {call}")).await;
    h.expect("call removed", |e| {
        matches!(e, Event::CallRemoved { path } if path == &call).then_some(())
    })
    .await;
    assert_eq!(h.mock.call_state(&call), None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn outgoing_call_reports_dialing_alerting_and_active() {
    let h = Harness::start().await;
    let gateway = h.mock.add_gateway(ADDR).await.unwrap();
    h.expect("gateway", |e| {
        matches!(e, Event::GatewayChanged(_)).then_some(())
    })
    .await;

    h.commands
        .send(TelephonyCommand::Dial {
            gateway: gateway.clone(),
            number: "+15550101234".into(),
        })
        .unwrap();
    h.wait_for_log("Dial +15550101234").await;

    let (path, number) = h
        .expect("dial accepted", |e| match e {
            Event::DialAccepted { gateway: g, number } if g == &gateway => {
                Some((g.clone(), number.clone()))
            }
            _ => None,
        })
        .await;
    assert_eq!(number, "+15550101234");

    let call = h
        .expect("dialing call object", |e| match e {
            Event::CallAdded(c) if c.state == CallState::Dialing => Some(c.path.clone()),
            _ => None,
        })
        .await;
    assert_eq!(path, gateway);

    h.mock.set_call_state(&call, "alerting").await.unwrap();
    h.expect("alerting", is_call_state(&call, CallState::Alerting))
        .await;
    h.mock.set_call_state(&call, "active").await.unwrap();
    h.expect("active", is_call_state(&call, CallState::Active))
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn failed_operations_are_reported_as_friendly_errors() {
    let h = Harness::start().await;
    let gateway = h.mock.add_gateway(ADDR).await.unwrap();
    let call = h
        .mock
        .add_call(&gateway, CallData::incoming("+15550101234"))
        .await
        .unwrap();
    h.expect("incoming call", is_call_state(&call, CallState::Incoming))
        .await;

    h.mock.fail_next(MockError::InvalidState);
    h.commands
        .send(TelephonyCommand::Answer {
            gateway: gateway.clone(),
            path: call.clone(),
        })
        .unwrap();
    let error = h
        .expect("answer failure", |e| match e {
            Event::CallOperationFailed {
                op: CallOperation::Answer,
                error,
            } => Some(error.clone()),
            _ => None,
        })
        .await;
    assert!(error.contains("not in a state"), "{error}");

    // Invalid numbers are rejected before they reach the bus.
    h.commands
        .send(TelephonyCommand::Dial {
            gateway: gateway.clone(),
            number: "call me".into(),
        })
        .unwrap();
    let error = h
        .expect("dial failure", |e| match e {
            Event::CallOperationFailed {
                op: CallOperation::Dial,
                error,
            } => Some(error.clone()),
            _ => None,
        })
        .await;
    assert!(error.contains("rejected"), "{error}");
    assert!(!h.mock.log().iter().any(|l| l.starts_with("Dial")));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dtmf_tones_need_an_active_call() {
    let h = Harness::start().await;
    let gateway = h.mock.add_gateway(ADDR).await.unwrap();
    let call = h
        .mock
        .add_call(&gateway, CallData::incoming("+15550101234"))
        .await
        .unwrap();
    h.expect("incoming call", is_call_state(&call, CallState::Incoming))
        .await;

    h.commands
        .send(TelephonyCommand::SendTones {
            gateway: gateway.clone(),
            tones: "1".into(),
        })
        .unwrap();
    h.expect("tones rejected", |e| {
        matches!(
            e,
            Event::CallOperationFailed {
                op: CallOperation::SendTones,
                ..
            }
        )
        .then_some(())
    })
    .await;

    h.mock.set_call_state(&call, "active").await.unwrap();
    h.expect("active", is_call_state(&call, CallState::Active))
        .await;
    h.commands
        .send(TelephonyCommand::SendTones {
            gateway: gateway.clone(),
            tones: "1#*A".into(),
        })
        .unwrap();
    h.wait_for_log("SendTones 1#*A").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn transfer_controls_reject_and_activate_the_audio_transport() {
    let h = Harness::start().await;
    let gateway = h.mock.add_gateway(ADDR).await.unwrap();
    h.expect("gateway", |e| {
        matches!(e, Event::GatewayChanged(g) if g.path == gateway).then_some(())
    })
    .await;

    h.commands
        .send(TelephonyCommand::SetRejectSco {
            gateway: gateway.clone(),
            reject: true,
        })
        .unwrap();
    h.wait_for_log("Set RejectSCO true").await;
    assert!(h.mock.reject_sco(&gateway));
    h.expect("reject_sco property change", |e| {
        matches!(e, Event::GatewayChanged(g) if g.reject_sco).then_some(())
    })
    .await;

    h.commands
        .send(TelephonyCommand::ActivateTransport {
            gateway: gateway.clone(),
        })
        .unwrap();
    h.wait_for_log("Activate").await;
    h.expect("transport active", |e| {
        matches!(e, Event::GatewayChanged(g) if g.transport_state == TransportState::Active)
            .then_some(())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn gateway_removal_and_bus_loss_are_recovered_from() {
    let (mock, conn) = MockTelephony::start().await.unwrap();
    let (bus, bus_tx) = BusHandle::manual(BusKind::Session);
    bus_tx.send(Some(conn)).unwrap();
    let (tx, rx) = async_channel::unbounded();
    let _commands = telephony::spawn(bus, tx, Clock::new());
    async fn wait(
        rx: &async_channel::Receiver<Event>,
        what: &str,
        pred: impl Fn(&Event) -> bool,
    ) -> Event {
        let deadline = tokio::time::Instant::now() + WAIT;
        loop {
            let event = tokio::time::timeout_at(deadline, rx.recv())
                .await
                .unwrap_or_else(|_| panic!("timed out waiting for {what}"))
                .unwrap();
            if pred(&event) {
                return event;
            }
        }
    }
    wait(&rx, "availability", |e| {
        matches!(
            e,
            Event::TelephonyAvailability {
                available: true,
                api_ok: true,
                ..
            }
        )
    })
    .await;

    let gateway = mock.add_gateway(ADDR).await.unwrap();
    let call = mock
        .add_call(&gateway, CallData::active("+15550101234"))
        .await
        .unwrap();
    wait(
        &rx,
        "active call",
        |e| matches!(e, Event::CallAdded(c) if c.path == call && c.state == CallState::Active),
    )
    .await;

    mock.remove_gateway(&gateway).await.unwrap();
    wait(
        &rx,
        "gateway removed",
        |e| matches!(e, Event::GatewayRemoved { path } if path == &gateway),
    )
    .await;

    // PipeWire (and with it the D-Bus connection) goes away.
    mock.shutdown().await;
    wait(&rx, "service lost", |e| {
        matches!(
            e,
            Event::TelephonyAvailability {
                available: false,
                ..
            }
        )
    })
    .await;

    // The supervisor reports the bus as down, and only later publishes a new
    // connection. The actor must survive the gap and discover everything
    // again.
    bus_tx.send(None).unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let (mock, conn) = MockTelephony::start().await.unwrap();
    let gateway = mock.add_gateway(ADDR).await.unwrap();
    bus_tx.send(Some(conn)).unwrap();
    wait(&rx, "service back", |e| {
        matches!(
            e,
            Event::TelephonyAvailability {
                available: true,
                api_ok: true,
                ..
            }
        )
    })
    .await;
    wait(
        &rx,
        "gateway rediscovered",
        |e| matches!(e, Event::GatewayChanged(g) if g.path == gateway),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn incoming_call_drives_the_state_machine_end_to_end() {
    // Service → events → reducer → commands → service.
    let h = Harness::start().await;
    let mut state = AppState::default();
    state.overlay.supported = true;
    state.bluez_available = true;
    let now = Timestamp::from_millis(1_000);
    let mut effects = Vec::new();
    let apply = |state: &mut AppState, event: Event, effects: &mut Vec<_>| {
        effects.extend(reduce(state, event, now));
    };

    let gateway = h.mock.add_gateway(ADDR).await.unwrap();
    let gateway_event = h
        .expect("gateway", |e| {
            matches!(e, Event::GatewayChanged(_)).then_some(e.clone())
        })
        .await;
    apply(&mut state, gateway_event, &mut effects);

    let call = h
        .mock
        .add_call(&gateway, CallData::incoming("+15550101234"))
        .await
        .unwrap();
    let call_event = h
        .expect("incoming", |e| {
            matches!(e, Event::CallAdded(_)).then_some(e.clone())
        })
        .await;
    apply(&mut state, call_event, &mut effects);
    assert!(effects
        .iter()
        .any(|e| matches!(e, bluecall::core::event::Effect::Ui(UiEffect::ShowOverlay))));
    assert!(state.overlay.shown);

    // The user presses Answer; the reducer asks the actor to answer.
    effects.clear();
    effects.extend(reduce(&mut state, Event::UserAnswer, now));
    let command = effects
        .iter()
        .find_map(|e| match e {
            bluecall::core::event::Effect::Telephony(c) => Some(c.clone()),
            _ => None,
        })
        .expect("answer command");
    h.commands.send(command).unwrap();
    h.wait_for_log(&format!("Answer {call}")).await;

    let active = h
        .expect("active", |e| {
            matches!(e, Event::CallChanged(c) if c.state == CallState::Active).then_some(e.clone())
        })
        .await;
    apply(&mut state, active, &mut effects);
    assert_eq!(
        state.call_view(now).unwrap().phase,
        bluecall::core::state::CallPhase::Active
    );

    // The remote party hangs up; the pill shows "Call ended" and disappears.
    h.mock.remove_call(&call).await.unwrap();
    let removed = h
        .expect("removed", |e| {
            matches!(e, Event::CallRemoved { .. }).then_some(e.clone())
        })
        .await;
    apply(&mut state, removed, &mut effects);
    assert_eq!(
        state.call_view(now).unwrap().phase,
        bluecall::core::state::CallPhase::Ended
    );
    apply(&mut state, Event::EndedDisplayElapsed, &mut effects);
    assert!(state.call_view(now).is_none());
    assert!(!state.overlay.shown);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn refreshing_rediscovers_objects_that_changed_without_signals() {
    let h = Harness::start().await;
    // Give the actor a moment to finish its initial (empty) enumeration.
    tokio::time::sleep(Duration::from_millis(100)).await;

    let gateway = h.mock.add_gateway(ADDR).await.unwrap();
    let call = h
        .mock
        .add_call(&gateway, CallData::active("+15550101234"))
        .await
        .unwrap();
    h.expect("gateway", |e| {
        matches!(e, Event::GatewayChanged(g) if g.path == gateway).then_some(())
    })
    .await;
    h.expect("call", is_call_state(&call, CallState::Active))
        .await;

    // The call vanishes without a signal, then a refresh is forced.
    h.mock.forget_call(&call);
    h.commands.send(TelephonyCommand::Refresh).unwrap();
    h.expect("call removed after refresh", |e| {
        matches!(e, Event::CallRemoved { path } if path == &call).then_some(())
    })
    .await;

    h.expect_none("duplicate removals", Duration::from_millis(150), |e| {
        matches!(e, Event::CallRemoved { .. })
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn waiting_calls_use_the_gateway_multi_call_methods() {
    let h = Harness::start().await;
    let gateway = h.mock.add_gateway(ADDR).await.unwrap();
    h.expect("gateway", |e| {
        matches!(e, Event::GatewayChanged(g) if g.path == gateway).then_some(())
    })
    .await;

    let first = h
        .mock
        .add_call(&gateway, CallData::active("+15550101234"))
        .await
        .unwrap();
    h.expect("active call", is_call_state(&first, CallState::Active))
        .await;
    let second = h
        .mock
        .add_call(
            &gateway,
            CallData {
                state: "waiting".into(),
                line_identification: "+15550105678".into(),
                ..CallData::default()
            },
        )
        .await
        .unwrap();
    h.expect("waiting call", is_call_state(&second, CallState::Waiting))
        .await;

    // Answering a waiting call holds the active one; the phone then reports
    // the new states itself.
    h.commands
        .send(TelephonyCommand::HoldAndAnswer {
            gateway: gateway.clone(),
        })
        .unwrap();
    h.wait_for_log("HoldAndAnswer").await;
    h.mock.set_call_state(&first, "held").await.unwrap();
    h.mock.set_call_state(&second, "active").await.unwrap();
    // The two changes may be reported in either order.
    let held = std::cell::Cell::new(false);
    let active = std::cell::Cell::new(false);
    h.expect("first call held and second call active", |e| {
        if let Event::CallAdded(c) | Event::CallChanged(c) = e {
            if c.path == first && c.state == CallState::Held {
                held.set(true);
            }
            if c.path == second && c.state == CallState::Active {
                active.set(true);
            }
        }
        (held.get() && active.get()).then_some(())
    })
    .await;

    h.commands
        .send(TelephonyCommand::ReleaseAndAnswer {
            gateway: gateway.clone(),
        })
        .unwrap();
    h.wait_for_log("ReleaseAndAnswer").await;

    h.commands
        .send(TelephonyCommand::HangupAll {
            gateway: gateway.clone(),
        })
        .unwrap();
    h.wait_for_log("HangupAll").await;

    // A refused request is reported instead of being dropped.
    h.mock.fail_next(MockError::InvalidState);
    h.commands
        .send(TelephonyCommand::HoldAndAnswer {
            gateway: gateway.clone(),
        })
        .unwrap();
    h.expect("failure report", |e| {
        matches!(
            e,
            Event::CallOperationFailed {
                op: CallOperation::HoldAndAnswer,
                ..
            }
        )
        .then_some(())
    })
    .await;
}
