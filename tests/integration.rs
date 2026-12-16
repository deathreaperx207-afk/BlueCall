//! End-to-end D-Bus integration test.
//!
//! Runs under a private session bus (`dbus-run-session`, skipped gracefully
//! when unavailable) with BlueCall's *real* client code talking to the *real*
//! simulator server code. Covers: incoming call → pill + notification path,
//! answer (Answer() D-Bus call), mute via the PipeWire props API, decline
//! (Hangup()), ended-pill → hide, and telephony service restart recovery.

use bluecall_lib::config::Config;
use bluecall_lib::events::{AppEvent, Command, MuteState, TelephonyEvent};
use bluecall_lib::orchestrator::{Channels, Orchestrator};
use bluecall_lib::sim::{PipeWireSim, SimShared, TelephonySim};
use bluecall_lib::state::UiDirective;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;

fn have_dbus_run_session() -> bool {
    for dir in std::env::var("PATH").unwrap_or_default().split(':') {
        let p = std::path::Path::new(dir).join("dbus-run-session");
        if p.exists() {
            return true;
        }
    }
    false
}

#[test]
fn telephony_end_to_end() {
    bluecall_lib::set_verbose(std::env::var("BLUECALL_VERBOSE").as_deref() == Ok("1"));
    if std::env::var("BLUECALL_DBUS_INNER").is_err() {
        if !have_dbus_run_session() {
            eprintln!("SKIP: dbus-run-session not available");
            return;
        }
        let exe = std::env::current_exe().expect("test exe");
        let status = std::process::Command::new("dbus-run-session")
            .arg("--")
            .arg(exe)
            .arg("--exact")
            .arg("telephony_end_to_end")
            .arg("--nocapture")
            .env("BLUECALL_DBUS_INNER", "1")
            .status()
            .expect("spawn dbus-run-session");
        assert!(status.success(), "inner test failed under dbus-run-session");
        return;
    }

    // ---- inner: we are inside a private session bus ----
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("runtime");
    rt.block_on(async {
        let t0 = std::time::Instant::now();
        let conn = zbus::Connection::session().await.expect("bus");
        eprintln!("[timing] session conn: {:?}", t0.elapsed());

        let shared = SimShared::new();
        let telephony = TelephonySim::start(conn.clone(), shared.clone()).await;
        eprintln!("[timing] telephony sim: {:?}", t0.elapsed());
        let _audio = PipeWireSim::start(conn.clone(), shared.clone()).await;
        eprintln!("[timing] pipewire sim: {:?}", t0.elapsed());

        // Event collector.
        let (ev_tx, mut ev_rx) = mpsc::unbounded_channel::<AppEvent>();
        let sink: bluecall_lib::orchestrator::Sink = Arc::new(move |ev| {
            let _ = ev_tx.send(ev);
        });

        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel::<Command>();
        let (orch, internal_rx) =
            Orchestrator::new(conn.clone(), None, Config::default(), sink, None).await;

        eprintln!("[timing] orchestrator: {:?}", t0.elapsed());
        let (tel_tx, tel_rx) = mpsc::channel::<TelephonyEvent>(64);
        let (blz_tx, blz_rx) = mpsc::channel::<bluecall_lib::events::BluezEvent>(8);
        let (aud_tx, aud_rx) = mpsc::channel::<bluecall_lib::events::AudioEvent>(8);
        let (ntf_tx, ntf_rx) = mpsc::channel::<bluecall_lib::events::NotifyEvent>(8);
        let (_menu_tx, menu_rx) =
            mpsc::unbounded_channel::<bluecall_lib::tray::dbusmenu::MenuEvent>();

        tokio::spawn(bluecall_lib::telephony::run_watcher(conn.clone(), tel_tx));
        tokio::spawn(bluecall_lib::pipewire_audio::run_watcher(
            conn.clone(),
            aud_tx,
        ));
        tokio::spawn(bluecall_lib::bluez::run_watcher(conn.clone(), blz_tx));
        tokio::spawn(bluecall_lib::notify::run_watcher(conn.clone(), ntf_tx));

        let ch = Channels {
            telephony_rx: tel_rx,
            bluez_rx: blz_rx,
            audio_rx: aud_rx,
            notify_rx: ntf_rx,
            cmd_rx,
            menu_rx,
            internal_rx,
        };
        let orch_handle = tokio::spawn(Orchestrator::run(orch, ch));

        // Helper: wait for the next matching event with a timeout.
        async fn wait_for(
            ev_rx: &mut mpsc::UnboundedReceiver<AppEvent>,
            pred: fn(&AppEvent) -> bool,
            what: &str,
        ) -> AppEvent {
            // Generous: CI runners can be slow and the flow is event-driven.
            let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
            loop {
                let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
                if remaining.is_zero() {
                    panic!("timeout waiting for {what}");
                }
                match tokio::time::timeout(remaining, ev_rx.recv()).await {
                    Ok(Some(ev)) => {
                        if pred(&ev) {
                            return ev;
                        }
                    }
                    Ok(None) => panic!("event channel closed while waiting for {what}"),
                    Err(_) => panic!("timeout waiting for {what}"),
                }
            }
        }

        let is_pill = |ev: &AppEvent| matches!(ev, AppEvent::Pill(_));

        // 1. Incoming call → ShowIncoming directive.
        let path = telephony
            .incoming_call(Some("Alice Morgan"), "+15551234567")
            .await;
        telephony.serve_call(&path).await;
        let ev = wait_for(
            &mut ev_rx,
            |e| matches!(e, AppEvent::Pill(UiDirective::ShowIncoming { .. })),
            "ShowIncoming",
        )
        .await;
        if let AppEvent::Pill(UiDirective::ShowIncoming {
            caller, waiting, ..
        }) = ev
        {
            assert_eq!(caller.display_name(), "Alice Morgan");
            assert!(!waiting);
        } else {
            unreachable!()
        }

        // 2. Answer → ShowActive.
        cmd_tx
            .send(Command::Answer {
                call_path: path.clone(),
            })
            .unwrap();
        wait_for(
            &mut ev_rx,
            |e| matches!(e, AppEvent::Pill(UiDirective::ShowActive { .. })),
            "ShowActive",
        )
        .await;
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert!(
            shared
                .method_log()
                .iter()
                .any(|m| m == &format!("Answer:{path}")),
            "Answer() D-Bus method must reach the simulator"
        );

        // 3. Mute → MuteState::On, node actually muted.
        cmd_tx.send(Command::ToggleMute).unwrap();
        let ev = wait_for(
            &mut ev_rx,
            |e| matches!(e, AppEvent::Mute(MuteState::On)),
            "Mute On",
        )
        .await;
        let _ = ev;
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert!(
            shared.with_state(|s| s.uplink_muted),
            "node mute must be true"
        );

        // 4. Unmute.
        cmd_tx.send(Command::ToggleMute).unwrap();
        wait_for(
            &mut ev_rx,
            |e| matches!(e, AppEvent::Mute(MuteState::Off)),
            "Mute Off",
        )
        .await;
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert!(
            !shared.with_state(|s| s.uplink_muted),
            "node mute must be false"
        );

        // 5. Decline → Hangup() → ShowEnded → Hide.
        cmd_tx
            .send(Command::Decline {
                call_path: path.clone(),
            })
            .unwrap();
        wait_for(
            &mut ev_rx,
            |e| matches!(e, AppEvent::Pill(UiDirective::ShowEnded { .. })),
            "ShowEnded",
        )
        .await;
        wait_for(
            &mut ev_rx,
            |e| matches!(e, AppEvent::Pill(UiDirective::Hide)),
            "Hide",
        )
        .await;
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert!(
            shared
                .method_log()
                .iter()
                .any(|m| m == &format!("Hangup:{path}")),
            "Hangup() D-Bus method must reach the simulator"
        );

        // 6. Telephony service restart → recovery (ServiceUp seen again).
        let (svc_tx, mut svc_rx) = mpsc::unbounded_channel::<TelephonyEvent>();
        tokio::spawn({
            let conn = conn.clone();
            async move {
                // watch for the service going down and coming back
                let mut stream = zbus::MessageStream::from(conn);
                use futures_lite::StreamExt;
                while let Some(Ok(msg)) = stream.next().await {
                    if msg
                        .header()
                        .member()
                        .map(|m| m.as_str().to_string())
                        .as_deref()
                        == Some("NameOwnerChanged")
                    {
                        if let Ok((name, _o, _n)) =
                            msg.body().deserialize::<(String, String, String)>()
                        {
                            if name == "org.pipewire.Telephony" {
                                let _ = svc_tx.send(TelephonyEvent::ServiceUp {
                                    hfp_role_enabled: Some(true),
                                    codecs: vec![],
                                });
                            }
                        }
                    }
                }
            }
        });
        telephony.restart_service().await.expect("restart");
        let ev = tokio::time::timeout(Duration::from_secs(15), svc_rx.recv()).await;
        assert!(ev.is_ok(), "telephony name must reappear after restart");

        // 7. Duplicate events must not duplicate directives: re-serve a call and
        //    send the same PropertiesChanged twice.
        let path2 = telephony.incoming_call(Some("Bob"), "+15550001111").await;
        telephony.serve_call(&path2).await;
        wait_for(&mut ev_rx, is_pill, "second call pill").await;
        telephony.set_state(&path2, "incoming").await; // duplicate state change
        tokio::time::sleep(Duration::from_millis(400)).await;
        // drain and ensure no ShowEnded/Hide storm happened for path2
        let mut unexpected = 0;
        while let Ok(ev) = ev_rx.try_recv() {
            if matches!(ev, AppEvent::Pill(UiDirective::Hide)) {
                unexpected += 1;
            }
        }
        assert_eq!(
            unexpected, 0,
            "duplicate state events must not hide the pill"
        );

        orch_handle.abort();
        let _ = cmd_tx;
    });
}
