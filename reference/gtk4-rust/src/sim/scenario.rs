//! Scripted development scenarios.
//!
//! They drive the simulated phone (and, through the application's dispatch
//! function, the interface) along a fixed timeline so the UI can be exercised
//! without a physical phone. Only available in builds with the `sim` feature.

use std::future::Future;
use std::rc::Rc;
use std::time::Duration;

use crate::core::event::{DialerTab, Event};
use crate::recents::RecentsFilter;
use crate::sim::obex::MockObex;
use crate::sim::telephony::{CallData, MockTelephony};

/// The simulated phone's Bluetooth address.
pub const ADDRESS: &str = "AA:BB:CC:DD:EE:FF";

/// (family name, given name, numbers as `TYPE:number`)
const PEOPLE: &[(&str, &str, &[&str])] = &[
    (
        "Lovelace",
        "Ada",
        &["CELL:+1 555 010 1234", "WORK:555-010-9999"],
    ),
    ("Turing", "Alan", &["HOME:5550103333"]),
    ("Liskov", "Barbara", &["CELL:5550107777"]),
    ("Knuth", "Donald", &["CELL:5550106666"]),
    ("Dijkstra", "Edsger", &["WORK:5550108888"]),
    ("Hopper", "Grace", &["CELL:5550102222"]),
    ("Lamarr", "Hedy", &["CELL:5550101111"]),
    ("Johnson", "Katherine", &["CELL:5550104444"]),
    ("Torvalds", "Linus", &["CELL:5550100001"]),
    (
        "Hamilton",
        "Margaret",
        &["WORK:5550105555", "HOME:5550105556"],
    ),
    ("Perlman", "Radia", &["CELL:5550100002"]),
    ("Goldberg", "Adele", &["CELL:5550100003"]),
];

/// (name or "", number, kind, timestamp, duration seconds)
const HISTORY: &[(&str, &str, &str, &str, u32)] = &[
    (
        "Ada Lovelace",
        "+15550101234",
        "INCOMING",
        "20261215T101530",
        125,
    ),
    ("", "+15550190000", "MISSED", "20261215T090000", 0),
    (
        "Grace Hopper",
        "5550102222",
        "OUTGOING",
        "20261214T180000",
        61,
    ),
    ("Alan Turing", "5550103333", "MISSED", "20261214T121500", 0),
    (
        "Katherine Johnson",
        "5550104444",
        "INCOMING",
        "20261213T084500",
        734,
    ),
    (
        "Margaret Hamilton",
        "5550105555",
        "OUTGOING",
        "20261212T163000",
        12,
    ),
    ("", "5550170000", "INCOMING", "20261211T110000", 48),
];

fn contact_cards() -> Vec<String> {
    PEOPLE
        .iter()
        .map(|(family, given, numbers)| {
            let mut card = format!(
                "BEGIN:VCARD\r\nVERSION:2.1\r\nN:{family};{given};;;\r\nFN:{given} {family}\r\n"
            );
            for entry in numbers.iter() {
                let (kind, number) = entry.split_once(':').unwrap_or(("CELL", entry));
                card.push_str(&format!("TEL;{kind}:{number}\r\n"));
            }
            card.push_str("END:VCARD\r\n");
            card
        })
        .collect()
}

fn history_cards(kind: Option<&str>) -> Vec<String> {
    HISTORY
        .iter()
        .filter(|entry| kind.is_none_or(|kind| entry.2 == kind))
        .map(|(name, number, kind, stamp, duration)| {
            let mut card = "BEGIN:VCARD\r\nVERSION:2.1\r\n".to_string();
            if !name.is_empty() {
                card.push_str(&format!("N:{name}\r\n"));
            }
            card.push_str(&format!(
                "TEL:{number}\r\nX-IRMC-CALL-DATETIME;TYPE={kind}:{stamp}\r\n"
            ));
            if *duration > 0 {
                card.push_str(&format!("DURATION:{duration}\r\n"));
            }
            card.push_str("END:VCARD\r\n");
            card
        })
        .collect()
}

/// Fills the simulated phone's phonebooks.
pub fn populate_phonebooks(obex: &MockObex) {
    obex.set_phonebook("pb", contact_cards());
    obex.set_phonebook("cch", history_cards(None));
    obex.set_phonebook("ich", history_cards(Some("INCOMING")));
    obex.set_phonebook("och", history_cards(Some("OUTGOING")));
    obex.set_phonebook("mch", history_cards(Some("MISSED")));
}

/// Hooks the application gives a scenario.
/// Finds a loaded contact's id by display name.
pub type ContactLookup = Rc<dyn Fn(&str) -> Option<String>>;

pub struct Hooks {
    /// Sends an event as if the user had acted.
    pub dispatch: Rc<dyn Fn(Event)>,
    /// Saves screenshots under the given name (a no-op without a directory).
    pub shot: Rc<dyn Fn(&str)>,
    pub contact_id: ContactLookup,
    /// Called once when the scenario is over.
    pub done: Box<dyn FnOnce()>,
}

struct Script {
    hooks_dispatch: Rc<dyn Fn(Event)>,
    hooks_shot: Rc<dyn Fn(&str)>,
    runtime: tokio::runtime::Handle,
    mock: MockTelephony,
}

impl Script {
    fn at(&self, ms: u64, action: impl FnOnce() + 'static) {
        gtk::glib::timeout_add_local_once(Duration::from_millis(ms), action);
    }

    /// The user does something.
    fn ui(&self, ms: u64, event: Event) {
        let dispatch = self.hooks_dispatch.clone();
        self.at(ms, move || dispatch(event));
    }

    fn shot(&self, ms: u64, name: &'static str) {
        let shot = self.hooks_shot.clone();
        self.at(ms, move || shot(name));
    }

    /// The phone does something.
    fn phone<F, Fut>(&self, ms: u64, action: F)
    where
        F: FnOnce(MockTelephony) -> Fut + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let mock = self.mock.clone();
        let runtime = self.runtime.clone();
        self.at(ms, move || {
            runtime.spawn(action(mock));
        });
    }

    fn incoming(&self, ms: u64, number: &'static str) {
        self.phone(ms, move |mock| async move {
            if let Some(gateway) = mock.gateways().first() {
                let _ = mock.add_call(gateway, CallData::incoming(number)).await;
            }
        });
    }

    /// Moves the phone's first call to a new state.
    fn call_state(&self, ms: u64, state: &'static str) {
        self.phone(ms, move |mock| async move {
            if let Some(path) = first_call(&mock) {
                let _ = mock.set_call_state(&path, state).await;
            }
        });
    }

    /// The phone opens (or closes) its audio link, as it does around a call.
    fn transport(&self, ms: u64, state: &'static str) {
        self.phone(ms, move |mock| async move {
            if let Some(gateway) = mock.gateways().first() {
                let _ = mock.set_transport_state(gateway, state).await;
            }
        });
    }

    fn type_digits(&self, start_ms: u64, digits: &str) -> u64 {
        let mut ms = start_ms;
        for key in digits.chars() {
            self.ui(ms, Event::DialerKeyPressed { key });
            ms += 140;
        }
        ms
    }
}

fn first_call(mock: &MockTelephony) -> Option<String> {
    mock.gateways()
        .first()
        .and_then(|gateway| mock.calls_of(gateway).first().cloned())
}

/// Names of the available scenarios.
pub const SCENARIOS: &[&str] = &[
    "incoming",
    "outgoing",
    "dialer",
    "waiting",
    "idle",
    "end-hangup",
    "end-remote",
    "end-link",
    "end-service",
];

/// Runs a named scenario. Unknown names fall back to `incoming`.
pub fn run(runtime: tokio::runtime::Handle, mock: MockTelephony, scenario: &str, hooks: Hooks) {
    let Hooks {
        dispatch,
        shot,
        contact_id,
        done,
    } = hooks;
    let script = Script {
        hooks_dispatch: dispatch.clone(),
        hooks_shot: shot,
        runtime,
        mock,
    };

    // The phone connects its hands-free profile shortly after start.
    script.phone(300, |mock| async move {
        let _ = mock.add_gateway(ADDRESS).await;
    });

    let end = match scenario {
        "idle" => {
            // Nothing happens: BlueCall just sits in the tray.
            2_500
        }
        "outgoing" => {
            script.ui(
                1_500,
                Event::DialerShown {
                    tab: Some(DialerTab::Keypad),
                },
            );
            let typed = script.type_digits(2_400, "5550102222");
            script.shot(typed + 700, "20-keypad-number");
            script.ui(typed + 1_000, Event::DialerCallPressed);
            script.call_state(typed + 2_000, "alerting");
            script.shot(typed + 2_900, "21-calling");
            script.call_state(typed + 3_600, "active");
            script.transport(typed + 3_800, "active");
            script.ui(typed + 5_400, Event::DialerKeyPressed { key: '1' });
            script.ui(typed + 5_700, Event::DialerKeyPressed { key: '#' });
            script.shot(typed + 6_900, "22-in-call-tones");
            script.ui(typed + 7_600, Event::UserHangup);
            script.shot(typed + 8_300, "23-ended");
            script.ui(typed + 10_200, Event::DialerHidden);
            typed + 11_000
        }
        "dialer" => {
            script.ui(
                1_500,
                Event::DialerShown {
                    tab: Some(DialerTab::Keypad),
                },
            );
            script.shot(2_900, "10-keypad");
            let typed = script.type_digits(3_200, "55501");
            script.shot(typed + 1_200, "11-keypad-suggestions");
            script.ui(typed + 1_500, Event::DialerTabChanged(DialerTab::Recents));
            script.shot(typed + 3_300, "12-recents");
            script.ui(
                typed + 3_600,
                Event::RecentsFilterChanged(RecentsFilter::Missed),
            );
            script.shot(typed + 4_800, "13-recents-missed");
            script.ui(
                typed + 5_100,
                Event::RecentsFilterChanged(RecentsFilter::All),
            );
            script.ui(typed + 5_300, Event::DialerTabChanged(DialerTab::Contacts));
            script.shot(typed + 7_000, "14-contacts");
            script.ui(
                typed + 7_300,
                Event::ContactsQueryChanged {
                    query: "ha".to_string(),
                },
            );
            script.shot(typed + 8_500, "15-contacts-search");
            script.ui(
                typed + 8_800,
                Event::ContactsQueryChanged {
                    query: String::new(),
                },
            );
            {
                let dispatch = dispatch.clone();
                script.at(typed + 9_100, move || {
                    if let Some(id) = contact_id("Margaret Hamilton") {
                        dispatch(Event::ContactOpened { id: Some(id) });
                    }
                });
            }
            script.shot(typed + 10_400, "16-contact-details");
            script.ui(typed + 10_700, Event::ContactOpened { id: None });
            script.ui(typed + 10_900, Event::DialerTabChanged(DialerTab::Settings));
            script.shot(typed + 12_400, "17-settings");
            script.ui(typed + 12_800, Event::DialerHidden);
            typed + 13_600
        }
        "waiting" => {
            script.incoming(1_500, "+1 555 010 1234");
            script.ui(3_200, Event::UserAnswer);
            script.transport(3_500, "active");
            script.ui(4_500, Event::OverlayExpandRequested);
            script.phone(6_000, |mock| async move {
                if let Some(gateway) = mock.gateways().first() {
                    let mut call = CallData::incoming("5550102222");
                    call.state = "waiting".into();
                    let _ = mock.add_call(gateway, call).await;
                }
            });
            script.shot(7_600, "30-waiting-call");
            script.ui(8_200, Event::UserDecline);
            script.shot(9_400, "31-waiting-declined");
            script.ui(10_000, Event::UserHangup);
            12_500
        }
        "end-hangup" | "end-remote" | "end-link" | "end-service" => {
            // A call ends while the card is open, in each of the ways a call
            // can end. Nothing of the controller may be left on screen (or in
            // the way of the pointer) afterwards.
            script.incoming(1_500, "+1 555 010 1234");
            script.ui(3_200, Event::UserAnswer);
            script.transport(3_500, "active");
            script.ui(4_500, Event::OverlayExpandRequested);
            script.shot(6_500, "40-expanded");
            match scenario {
                "end-hangup" => script.ui(8_000, Event::UserHangup),
                // The other side hangs up.
                "end-remote" => script.phone(8_000, |mock| async move {
                    if let Some(path) = first_call(&mock) {
                        let _ = mock.remove_call(&path).await;
                    }
                }),
                // The Bluetooth link drops: the phone's gateway disappears.
                "end-link" => script.phone(8_000, |mock| async move {
                    if let Some(gateway) = mock.gateways().first() {
                        let _ = mock.remove_gateway(gateway).await;
                    }
                }),
                // The telephony service itself goes away.
                _ => script.phone(8_000, |mock| async move {
                    mock.shutdown().await;
                }),
            }
            script.shot(8_700, "41-ended");
            script.shot(11_500, "42-gone");
            13_000
        }
        _ => {
            script.incoming(1_500, "+1 555 010 1234");
            script.shot(3_200, "01-incoming");
            script.ui(3_600, Event::UserAnswer);
            script.transport(3_900, "active");
            script.shot(6_400, "02-connected");
            script.ui(6_700, Event::OverlayExpandRequested);
            script.shot(8_400, "03-expanded");
            script.ui(8_700, Event::UserMuteToggled);
            script.shot(9_900, "04-muted");
            script.ui(10_200, Event::UserMuteToggled);
            script.ui(11_000, Event::UserTransferToggled);
            script.shot(13_000, "05-on-phone");
            script.ui(13_300, Event::UserTransferToggled);
            script.shot(15_300, "06-back-on-laptop");
            script.ui(15_600, Event::OverlayCollapseRequested);
            script.shot(17_000, "07-collapsed");
            script.ui(17_300, Event::UserHangup);
            script.shot(18_000, "08-ended");
            20_800
        }
    };
    script.at(end, done);
}
