//! Single-instance handling and the command-line remote control, on a real
//! message bus.
//!
//! The test starts its own `dbus-daemon`, so it never touches the bus of the
//! session it runs in (where a real BlueCall might be running).

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use bluecall::control::{self, Instance, Request, SendError};
use bluecall::core::event::{DialerTab, Event};

const WAIT: Duration = Duration::from_secs(5);

/// A private bus that is shut down when the test ends.
struct PrivateBus {
    daemon: Child,
    address: String,
}

impl PrivateBus {
    fn start() -> Self {
        let mut daemon = Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--print-address=1"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("this test needs dbus-daemon");
        let mut address = String::new();
        BufReader::new(daemon.stdout.take().expect("stdout is piped"))
            .read_line(&mut address)
            .expect("dbus-daemon prints its address");
        let address = address.trim().to_string();
        assert!(!address.is_empty(), "dbus-daemon printed no address");
        Self { daemon, address }
    }

    fn builder(&self) -> zbus::connection::Builder<'static> {
        zbus::connection::Builder::address(self.address.as_str()).expect("valid bus address")
    }
}

impl Drop for PrivateBus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}

async fn next(events: &async_channel::Receiver<Event>) -> Event {
    tokio::time::timeout(WAIT, events.recv())
        .await
        .expect("timed out waiting for the request to arrive")
        .expect("event channel closed")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_instance_owns_the_name_and_receives_the_requests() {
    let bus = PrivateBus::start();
    let client = bus.builder().build().await.expect("client connects");

    // Nothing runs yet: requests are refused, nothing gets started.
    assert_eq!(
        control::send_on(&client, Request::ToggleDialer).await,
        Err(SendError::NotRunning)
    );

    let (tx, events) = async_channel::unbounded();
    let first = match control::acquire_on(bus.builder(), tx).await {
        Instance::Primary(conn) => conn,
        Instance::AlreadyRunning => panic!("the first instance was told another one runs"),
        Instance::NoBus(reason) => panic!("the first instance found no bus: {reason}"),
    };

    // A second process must learn that BlueCall already runs. It must not
    // wait in the bus's queue for the name and carry on as an instance.
    let (tx2, events2) = async_channel::unbounded();
    match control::acquire_on(bus.builder(), tx2).await {
        Instance::AlreadyRunning => {}
        Instance::Primary(_) => panic!("a second instance was started"),
        Instance::NoBus(reason) => panic!("the second instance found no bus: {reason}"),
    }

    // Requests reach the first instance, and only it.
    control::send_on(&client, Request::ToggleDialer)
        .await
        .expect("toggle is delivered");
    assert!(matches!(next(&events).await, Event::DialerToggleRequested));
    control::send_on(
        &client,
        Request::ShowDialer {
            tab: Some(DialerTab::Recents),
        },
    )
    .await
    .expect("show is delivered");
    assert!(matches!(
        next(&events).await,
        Event::DialerShown {
            tab: Some(DialerTab::Recents)
        }
    ));
    control::send_on(&client, Request::ShowDialer { tab: None })
        .await
        .expect("show without a tab is delivered");
    assert!(matches!(
        next(&events).await,
        Event::DialerShown { tab: None }
    ));
    control::send_on(&client, Request::ShowSettings)
        .await
        .expect("settings request is delivered");
    assert!(matches!(
        next(&events).await,
        Event::DialerShown {
            tab: Some(DialerTab::Settings)
        }
    ));
    control::send_on(&client, Request::Quit)
        .await
        .expect("quit is delivered");
    assert!(matches!(next(&events).await, Event::QuitRequested));
    assert!(
        events2.try_recv().is_err(),
        "the refused process got a request"
    );

    // Once the instance is gone the name is free again.
    drop(first);
    let deadline = tokio::time::Instant::now() + WAIT;
    while control::send_on(&client, Request::ToggleDialer).await != Err(SendError::NotRunning) {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the name was not released"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let (tx3, _events3) = async_channel::unbounded();
    assert!(matches!(
        control::acquire_on(bus.builder(), tx3).await,
        Instance::Primary(_)
    ));
}
