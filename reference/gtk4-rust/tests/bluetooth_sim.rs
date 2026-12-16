//! Integration tests for the BlueZ monitor against a simulated `org.bluez`.

use std::time::Duration;

use bluecall::bluetooth;
use bluecall::bus::{BusHandle, BusKind};
use bluecall::core::event::{BluetoothCommand, Event};
use bluecall::core::model::HFP_AG_UUID;
use bluecall::sim::bluez::{DeviceData, MockBluez};

const WAIT: Duration = Duration::from_secs(5);

struct Harness {
    mock: MockBluez,
    events: async_channel::Receiver<Event>,
    commands: tokio::sync::mpsc::UnboundedSender<BluetoothCommand>,
}

impl Harness {
    async fn start() -> Self {
        let (mock, conn) = MockBluez::start().await.expect("mock starts");
        let (tx, rx) = async_channel::unbounded();
        let commands = bluetooth::spawn(BusHandle::fixed(BusKind::System, conn), tx);
        let harness = Self {
            mock,
            events: rx,
            commands,
        };
        harness
            .expect("BlueZ availability", |e| {
                matches!(e, Event::BluezAvailability { available: true }).then_some(())
            })
            .await;
        harness
    }

    async fn expect<T>(&self, what: &str, pred: impl Fn(&Event) -> Option<T>) -> T {
        let deadline = tokio::time::Instant::now() + WAIT;
        loop {
            let event = tokio::time::timeout_at(deadline, self.events.recv())
                .await
                .unwrap_or_else(|_| panic!("timed out waiting for {what}"))
                .expect("event channel closed");
            if let Some(value) = pred(&event) {
                return value;
            }
        }
    }

    async fn expect_none(&self, what: &str, window: Duration, pred: impl Fn(&Event) -> bool) {
        let deadline = tokio::time::Instant::now() + window;
        while let Ok(Ok(event)) = tokio::time::timeout_at(deadline, self.events.recv()).await {
            assert!(!pred(&event), "unexpected {what}: {event:?}");
        }
    }
}

fn is_phone(address: &str, connected: Option<bool>) -> impl Fn(&Event) -> Option<()> + '_ {
    move |event| match event {
        Event::PhoneChanged(p)
            if p.address == address && connected.is_none_or(|c| p.connected == c) =>
        {
            Some(())
        }
        _ => None,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn discovers_adapters_and_paired_phones_at_startup() {
    let (mock, conn) = MockBluez::start().await.unwrap();
    let adapter = mock.add_adapter("hci0", "00:11:22:33:44:55").await.unwrap();
    mock.add_device(&adapter, DeviceData::phone("AA:BB:CC:DD:EE:FF"))
        .await
        .unwrap();
    mock.add_device(&adapter, DeviceData::headset("11:22:33:44:55:66"))
        .await
        .unwrap();
    let mut unpaired = DeviceData::phone("22:22:22:22:22:22");
    unpaired.paired = false;
    mock.add_device(&adapter, unpaired).await.unwrap();

    let (tx, rx) = async_channel::unbounded();
    let _commands = bluetooth::spawn(BusHandle::fixed(BusKind::System, conn), tx);

    let mut seen_adapter = false;
    let mut seen_phone = false;
    let deadline = tokio::time::Instant::now() + WAIT;
    while !(seen_adapter && seen_phone) {
        let event = tokio::time::timeout_at(deadline, rx.recv())
            .await
            .expect("timed out")
            .unwrap();
        match event {
            Event::AdapterChanged(a) => {
                assert_eq!(a.path, adapter);
                assert_eq!(a.address, "00:11:22:33:44:55");
                assert!(a.powered);
                seen_adapter = true;
            }
            Event::PhoneChanged(p) => {
                assert_eq!(p.address, "AA:BB:CC:DD:EE:FF");
                assert!(p.has_hfp());
                assert!(p.has_pbap());
                assert!(p.paired && !p.connected);
                seen_phone = true;
            }
            Event::BluezAvailability { available: true } => {}
            other => panic!("unexpected event: {other:?}"),
        }
    }
    // Headsets and unpaired devices are not reported as phones.
    let deadline = tokio::time::Instant::now() + Duration::from_millis(200);
    while let Ok(Ok(event)) = tokio::time::timeout_at(deadline, rx.recv()).await {
        assert!(
            !matches!(event, Event::PhoneChanged(_)),
            "unexpected phone: {event:?}"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn connection_state_changes_are_tracked() {
    let h = Harness::start().await;
    let adapter = h
        .mock
        .add_adapter("hci0", "00:11:22:33:44:55")
        .await
        .unwrap();
    h.expect("adapter", |e| {
        matches!(e, Event::AdapterChanged(_)).then_some(())
    })
    .await;

    let path = h
        .mock
        .add_device(&adapter, DeviceData::phone("AA:BB:CC:DD:EE:FF"))
        .await
        .unwrap();
    h.expect("paired phone", is_phone("AA:BB:CC:DD:EE:FF", Some(false)))
        .await;

    let mut connected = DeviceData::phone("AA:BB:CC:DD:EE:FF");
    connected.connected = true;
    h.mock.set_device(&path, connected.clone()).await.unwrap();
    h.expect("connected phone", is_phone("AA:BB:CC:DD:EE:FF", Some(true)))
        .await;

    // An unchanged re-announcement is not an event.
    h.mock.set_device(&path, connected).await.unwrap();
    h.expect_none("duplicate phone event", Duration::from_millis(150), |e| {
        matches!(e, Event::PhoneChanged(_))
    })
    .await;

    let mut disconnected = DeviceData::phone("AA:BB:CC:DD:EE:FF");
    disconnected.connected = false;
    h.mock.set_device(&path, disconnected).await.unwrap();
    h.expect(
        "disconnected phone",
        is_phone("AA:BB:CC:DD:EE:FF", Some(false)),
    )
    .await;

    // Unpairing removes the device from the phone list.
    let mut unpaired = DeviceData::phone("AA:BB:CC:DD:EE:FF");
    unpaired.paired = false;
    h.mock.set_device(&path, unpaired).await.unwrap();
    h.expect("phone removed", |e| {
        matches!(e, Event::PhoneRemoved { address } if address == "AA:BB:CC:DD:EE:FF").then_some(())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn removal_and_refresh_are_handled() {
    let h = Harness::start().await;
    let adapter = h
        .mock
        .add_adapter("hci0", "00:11:22:33:44:55")
        .await
        .unwrap();
    let path = h
        .mock
        .add_device(&adapter, DeviceData::phone("AA:BB:CC:DD:EE:FF"))
        .await
        .unwrap();
    h.expect("phone", is_phone("AA:BB:CC:DD:EE:FF", None)).await;

    h.mock.remove_device(&path).await.unwrap();
    h.expect("phone removed", |e| {
        matches!(e, Event::PhoneRemoved { .. }).then_some(())
    })
    .await;

    // A device that appears without a signal is found by a refresh.
    h.mock.forget_device(&path);
    h.mock
        .add_device(&adapter, DeviceData::phone("AA:BB:CC:DD:EE:FF"))
        .await
        .unwrap();
    // The mock re-adds it under the same path; the monitor only learns of it
    // through the refresh because the object was already gone from its state.
    h.commands.send(BluetoothCommand::Refresh).unwrap();
    h.expect("phone after refresh", is_phone("AA:BB:CC:DD:EE:FF", None))
        .await;

    h.mock.remove_adapter(&adapter).await.unwrap();
    h.expect("adapter removed", |e| {
        matches!(e, Event::AdapterRemoved { path } if path == &adapter).then_some(())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bluez_going_away_is_reported_and_recovered_from() {
    let (mock, conn) = MockBluez::start().await.unwrap();
    let (bus, bus_tx) = BusHandle::manual(BusKind::System);
    bus_tx.send(Some(conn)).unwrap();
    let (tx, rx) = async_channel::unbounded();
    let _commands = bluetooth::spawn(bus, tx);

    async fn wait(rx: &async_channel::Receiver<Event>, what: &str, pred: impl Fn(&Event) -> bool) {
        let deadline = tokio::time::Instant::now() + WAIT;
        loop {
            let event = tokio::time::timeout_at(deadline, rx.recv())
                .await
                .unwrap_or_else(|_| panic!("timed out waiting for {what}"))
                .unwrap();
            if pred(&event) {
                return;
            }
        }
    }

    wait(&rx, "available", |e| {
        matches!(e, Event::BluezAvailability { available: true })
    })
    .await;
    mock.shutdown().await;
    wait(&rx, "unavailable", |e| {
        matches!(e, Event::BluezAvailability { available: false })
    })
    .await;

    let (mock, conn) = MockBluez::start().await.unwrap();
    let adapter = mock.add_adapter("hci0", "00:11:22:33:44:55").await.unwrap();
    mock.add_device(&adapter, DeviceData::phone("AA:BB:CC:DD:EE:FF"))
        .await
        .unwrap();
    bus_tx.send(None).unwrap();
    bus_tx.send(Some(conn)).unwrap();
    wait(&rx, "available again", |e| {
        matches!(e, Event::BluezAvailability { available: true })
    })
    .await;
    wait(&rx, "phone rediscovered", |e| {
        matches!(e, Event::PhoneChanged(p) if p.address == "AA:BB:CC:DD:EE:FF" && p.has_uuid(HFP_AG_UUID))
    })
    .await;
}
