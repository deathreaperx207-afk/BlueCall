//! Development-only simulator for BlueCall testing.
//!
//! Exports fake `org.pipewire.Telephony` and `org.pipewire` services so the
//! real BlueCall UI/logic can be exercised without hardware. **Refuses to run
//! on your real user bus** — start it under `dbus-run-session` instead:
//!
//! ```sh
//! dbus-run-session -- ./target/debug/bluecall-sim
//! ```
//!
//! Commands (stdin, one per line):
//!   call <name> <number>   incoming call
//!   answer                 accept the current call (simulates phone pickup)
//!   end                    end the current call
//!   restart                simulate the telephony service restarting
//!   quit

use bluecall_lib::sim::{PipeWireSim, SimShared, TelephonySim};
use std::io::BufRead;

fn main() {
    bluecall_lib::logger::init();
    bluecall_lib::set_verbose(true);

    // Guard: never hijack the real user session bus.
    let addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap_or_default();
    let uid = std::env::var("UID").unwrap_or_default();
    let real_bus = format!("unix:path=/run/user/{uid}/bus");
    if addr.contains(&real_bus) && std::env::var("BLUECALL_SIM_ALLOW").is_err() {
        eprintln!("Refusing to run on the real user bus ({real_bus}).");
        eprintln!("Use: dbus-run-session -- bluecall-sim");
        eprintln!("(or set BLUECALL_SIM_ALLOW=1 if you really know what you are doing)");
        std::process::exit(3);
    }

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("runtime");

    rt.block_on(async_main());
}

async fn async_main() {
    let conn = zbus::Connection::session().await.expect("session bus");
    let shared = SimShared::new();

    let telephony = TelephonySim::start(conn.clone(), shared.clone()).await;
    let _audio = PipeWireSim::start(conn.clone(), shared.clone()).await;

    println!("BlueCall simulator ready.");
    println!("  call <name> <number>   incoming call");
    println!("  answer                 accept current call");
    println!("  end                    end current call");
    println!("  restart                restart telephony service");
    println!("  quit");
    println!(
        "Bus address: {}",
        std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap_or_default()
    );

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    std::thread::spawn(move || {
        let stdin = std::io::stdin();
        for line in stdin.lock().lines() {
            match line {
                Ok(l) => {
                    if tx.send(l).is_err() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });

    let mut current_call: Option<String> = None;
    while let Some(line) = rx.recv().await {
        let line = line.trim().to_string();
        let mut parts = line.splitn(3, ' ');
        match (parts.next(), parts.next(), parts.next()) {
            (Some("call"), name, number) => {
                let number = number.unwrap_or("+15551234567");
                let name = match name {
                    Some(n) if !n.is_empty() && n != "-" => Some(n),
                    _ => None,
                };
                let path = telephony.incoming_call(name, number).await;
                telephony.serve_call(&path).await;
                println!("incoming call: {path} ({name:?} {number})");
                current_call = Some(path);
            }
            (Some("answer"), None, None) => {
                if let Some(path) = &current_call {
                    telephony.set_state(path, "active").await;
                    println!("call active: {path}");
                } else {
                    println!("no call");
                }
            }
            (Some("end"), None, None) => {
                if let Some(path) = current_call.clone() {
                    telephony.set_state(&path, "disconnected").await;
                    tokio::time::sleep(std::time::Duration::from_millis(350)).await;
                    println!("call ended");
                    current_call = None;
                } else {
                    println!("no call");
                }
            }
            (Some("restart"), None, None) => {
                let _ = telephony.restart_service().await;
                println!("telephony service restarted");
            }
            (Some("quit"), None, None) | (Some("q"), None, None) => {
                println!("bye");
                std::process::exit(0);
            }
            (Some(""), None, None) => {}
            other => println!("unknown command: {other:?}"),
        }
    }
}
