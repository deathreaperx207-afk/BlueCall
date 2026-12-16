//! Integration tests for the PBAP actor against a simulated `org.bluez.obex`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use bluecall::bus::{BusHandle, BusKind};
use bluecall::contacts::PhoneKind;
use bluecall::core::event::{Event, PbapCommand};
use bluecall::pbap::{self, PbapOptions};
use bluecall::recents::CallKind;
use bluecall::sim::obex::{MockObex, MockObexError};

const ADDR: &str = "AA:BB:CC:DD:EE:FF";
const WAIT: Duration = Duration::from_secs(10);

const CONTACTS: &[&str] = &[
    "BEGIN:VCARD\r\nVERSION:2.1\r\nN:Lovelace;Ada;;;\r\nFN:Ada Lovelace\r\nTEL;CELL:+1 555 010 1234\r\nTEL;WORK:555-010-9999\r\nEND:VCARD\r\n",
    "BEGIN:VCARD\r\nVERSION:2.1\r\nN;CHARSET=UTF-8;ENCODING=QUOTED-PRINTABLE:M=C3=BC=\r\nller;J=C3=BCrgen;;;\r\nTEL:5550102222\r\nEND:VCARD\r\n",
    "BEGIN:VCARD\r\nVERSION:2.1\r\nFN:No Number\r\nEND:VCARD\r\n",
];

const CALLS: &[&str] = &[
    "BEGIN:VCARD\r\nVERSION:2.1\r\nN:Ada Lovelace\r\nTEL:5550101234\r\nX-IRMC-CALL-DATETIME;TYPE=INCOMING:20240812T101530\r\nDURATION:125\r\nEND:VCARD\r\n",
    "BEGIN:VCARD\r\nVERSION:2.1\r\nTEL:+15550109999\r\nX-IRMC-CALL-DATETIME;TYPE=MISSED:20240811T090000Z\r\nEND:VCARD\r\n",
];

struct Harness {
    mock: MockObex,
    events: async_channel::Receiver<Event>,
    commands: tokio::sync::mpsc::UnboundedSender<PbapCommand>,
    _dir: TempDir,
}

struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "bluecall-pbap-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> std::path::PathBuf {
        self.0.clone()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Harness {
    async fn start(tag: &str, persist: bool) -> Self {
        let (mock, conn) = MockObex::start().await.expect("mock starts");
        let (tx, rx) = async_channel::unbounded();
        let dir = TempDir::new(tag);
        let options = PbapOptions {
            connection: Some(conn.clone()),
            temp_dir: Some(dir.path().join("tmp")),
            cache_dir: Some(dir.path().join("cache")),
        };
        let commands = pbap::spawn_with(
            BusHandle::fixed(BusKind::Session, conn),
            tx,
            Arc::new(AtomicBool::new(persist)),
            options,
        );
        Self {
            mock,
            events: rx,
            commands,
            _dir: dir,
        }
    }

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

    fn with_phonebooks(&self) {
        self.mock
            .set_phonebook("pb", CONTACTS.iter().map(|c| c.to_string()).collect());
        self.mock
            .set_phonebook("cch", CALLS.iter().map(|c| c.to_string()).collect());
        self.mock
            .set_phonebook("ich", CALLS[..1].iter().map(|c| c.to_string()).collect());
        self.mock
            .set_phonebook("mch", CALLS[1..].iter().map(|c| c.to_string()).collect());
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn contacts_are_pulled_parsed_and_cleaned_up() {
    let h = Harness::start("contacts", false).await;
    h.with_phonebooks();
    h.commands
        .send(PbapCommand::LoadContacts {
            address: ADDR.into(),
            refresh: true,
        })
        .unwrap();

    let (contacts, from_cache) = h
        .expect("contacts", |e| match e {
            Event::ContactsLoaded {
                address,
                contacts,
                from_cache,
            } if address == ADDR => Some((contacts.clone(), *from_cache)),
            _ => None,
        })
        .await;
    assert!(!from_cache);
    assert_eq!(contacts.len(), 3, "a card without numbers is kept");
    let ada = contacts
        .iter()
        .find(|c| c.display_name == "Ada Lovelace")
        .unwrap();
    assert_eq!(ada.numbers.len(), 2);
    assert_eq!(ada.numbers[0].kinds, vec![PhoneKind::Mobile]);
    assert_eq!(ada.numbers[1].number, "555-010-9999");
    let juergen = contacts
        .iter()
        .find(|c| c.family_name.as_deref() == Some("Müller"))
        .unwrap();
    assert_eq!(juergen.display_name, "Jürgen Müller");

    // The requested filters and the session lifecycle are as documented.
    let log = h.mock.log();
    assert!(log
        .iter()
        .any(|l| l == "CreateSession AA:BB:CC:DD:EE:FF pbap"));
    assert!(log.iter().any(|l| l == "Select int pb"));
    let pull = log
        .iter()
        .find(|l| l.starts_with("PullAll pb"))
        .expect("pull");
    assert!(pull.contains("Format"), "{pull}");
    assert!(pull.contains("Fields"), "{pull}");
    assert!(log.iter().any(|l| l.starts_with("RemoveSession")));

    // No phonebook data is left in the transfer directory.
    let leftovers: Vec<_> = std::fs::read_dir(h._dir.path().join("tmp"))
        .map(|d| d.flatten().collect())
        .unwrap_or_default();
    assert!(leftovers.is_empty(), "transfer files must be deleted");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn combined_call_history_is_used_when_available() {
    let h = Harness::start("cch", false).await;
    h.with_phonebooks();
    h.commands
        .send(PbapCommand::LoadRecents {
            address: ADDR.into(),
            refresh: true,
        })
        .unwrap();
    let (records, notes) = h
        .expect("recents", |e| match e {
            Event::RecentsLoaded { records, notes, .. } => Some((records.clone(), notes.clone())),
            _ => None,
        })
        .await;
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(records.len(), 2);
    // 12 August is newer than 11 August, whatever order the phone lists them in.
    assert_eq!(records[0].kind, CallKind::Incoming);
    assert_eq!(records[0].duration_secs, Some(125));
    assert_eq!(records[0].name.as_deref(), Some("Ada Lovelace"));
    assert_eq!(records[1].kind, CallKind::Missed);
    assert_eq!(records[1].number.as_deref(), Some("+15550109999"));
    assert_eq!(records[1].duration_secs, None);
    let log = h.mock.log();
    assert!(log.iter().any(|l| l == "Select int cch"));
    assert!(!log.iter().any(|l| l == "Select int ich"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn missing_call_history_folders_are_reported() {
    let h = Harness::start("folders", false).await;
    h.with_phonebooks();
    // This phone has no combined history and no outgoing calls.
    h.mock.set_unsupported(&["cch", "och"]);
    h.commands
        .send(PbapCommand::LoadRecents {
            address: ADDR.into(),
            refresh: true,
        })
        .unwrap();
    let (records, notes) = h
        .expect("recents", |e| match e {
            Event::RecentsLoaded { records, notes, .. } => Some((records.clone(), notes.clone())),
            _ => None,
        })
        .await;
    assert_eq!(records.len(), 2, "incoming and missed calls are still read");
    assert!(
        notes.iter().any(|n| n.contains("combined call history")),
        "{notes:?}"
    );
    assert!(
        notes.iter().any(|n| n.contains("outgoing calls")),
        "{notes:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn denied_access_is_explained() {
    let h = Harness::start("denied", false).await;
    h.with_phonebooks();
    h.mock.set_denied(true);
    h.commands
        .send(PbapCommand::LoadContacts {
            address: ADDR.into(),
            refresh: true,
        })
        .unwrap();
    let error = h
        .expect("failure", |e| match e {
            Event::ContactsFailed { address, error } if address == ADDR => Some(error.clone()),
            _ => None,
        })
        .await;
    assert!(error.contains("Contact sharing"), "{error}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_rejected_filter_falls_back_to_a_plain_request() {
    let h = Harness::start("fallback", false).await;
    h.with_phonebooks();
    h.mock.fail_next_pull(MockObexError::NotSupported);
    h.commands
        .send(PbapCommand::LoadContacts {
            address: ADDR.into(),
            refresh: true,
        })
        .unwrap();
    let contacts = h
        .expect("contacts", |e| match e {
            Event::ContactsLoaded { contacts, .. } => Some(contacts.clone()),
            _ => None,
        })
        .await;
    assert_eq!(contacts.len(), 3);
    let pulls: Vec<String> = h
        .mock
        .log()
        .into_iter()
        .filter(|l| l.starts_with("PullAll"))
        .collect();
    assert_eq!(pulls.len(), 2, "{pulls:?}");
    assert!(pulls[0].contains("Fields"));
    assert!(!pulls[1].contains("Fields"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn persistence_serves_the_cache_until_a_refresh_is_asked_for() {
    let h = Harness::start("persist", true).await;
    h.with_phonebooks();
    h.commands
        .send(PbapCommand::LoadContacts {
            address: ADDR.into(),
            refresh: true,
        })
        .unwrap();
    h.expect("first load", |e| {
        matches!(
            e,
            Event::ContactsLoaded {
                from_cache: false,
                ..
            }
        )
        .then_some(())
    })
    .await;
    let sessions_after_first = h
        .mock
        .log()
        .iter()
        .filter(|l| l.starts_with("CreateSession"))
        .count();
    assert_eq!(sessions_after_first, 1);

    // A non-refreshing load is answered from the local cache.
    h.commands
        .send(PbapCommand::LoadContacts {
            address: ADDR.into(),
            refresh: false,
        })
        .unwrap();
    let (contacts, from_cache) = h
        .expect("cached load", |e| match e {
            Event::ContactsLoaded {
                contacts,
                from_cache,
                ..
            } => Some((contacts.clone(), *from_cache)),
            _ => None,
        })
        .await;
    assert!(from_cache);
    assert_eq!(contacts.len(), 3);
    assert_eq!(
        h.mock
            .log()
            .iter()
            .filter(|l| l.starts_with("CreateSession"))
            .count(),
        1,
        "the phone must not be contacted again"
    );

    // Clearing the cache removes the files.
    h.commands.send(PbapCommand::ClearCache).unwrap();
    let deadline = tokio::time::Instant::now() + WAIT;
    while h
        ._dir
        .path()
        .join("cache")
        .join("contacts-AA_BB_CC_DD_EE_FF.json")
        .exists()
    {
        assert!(
            tokio::time::Instant::now() < deadline,
            "cache file was not removed"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_is_cached_on_disk_by_default() {
    let h = Harness::start("nopersist", false).await;
    h.with_phonebooks();
    h.commands
        .send(PbapCommand::LoadContacts {
            address: ADDR.into(),
            refresh: true,
        })
        .unwrap();
    h.expect("contacts", |e| {
        matches!(e, Event::ContactsLoaded { .. }).then_some(())
    })
    .await;
    let cached = std::fs::read_dir(h._dir.path().join("cache"))
        .map(|d| d.flatten().count())
        .unwrap_or(0);
    assert_eq!(cached, 0, "memory-only by default");
    let _ = Ordering::Relaxed;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_session_can_size_list_search_and_pull_single_entries() {
    use bluecall::pbap::client::{Filters, PbapSession, LOCATION_INTERNAL};

    let (mock, conn) = MockObex::start().await.expect("mock starts");
    mock.set_phonebook("pb", CONTACTS.iter().map(|c| c.to_string()).collect());
    let dir = TempDir::new("session");

    let mut session = PbapSession::open(&conn, ADDR, &dir.path())
        .await
        .expect("session opens");
    let caps = session.capabilities();
    assert!(caps.get_size && caps.list && caps.search && caps.pull);
    session
        .select(LOCATION_INTERNAL, "pb")
        .await
        .expect("select");

    assert_eq!(session.get_size().await.expect("size"), 3);

    let listing = session.list(&Filters::minimal()).await.expect("list");
    assert_eq!(listing.len(), 3);
    // Listings carry the name as the phone stores it (the vCard N field).
    assert_eq!(listing[0].0, "0.vcf");
    assert!(listing[0].1.contains("Lovelace"), "{:?}", listing[0]);

    let hits = session
        .search("number", "5550102222", &Filters::minimal())
        .await
        .expect("search");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].0, "1.vcf");

    let card = session
        .pull(&hits[0].0, &Filters::contacts())
        .await
        .expect("pull");
    assert_eq!(card, CONTACTS[1].as_bytes());
    assert_eq!(
        std::fs::read_dir(dir.path()).unwrap().count(),
        0,
        "the transfer file is removed after it has been read"
    );

    // An entry that does not exist is an error, not an empty card.
    assert!(session.pull("99.vcf", &Filters::contacts()).await.is_err());

    session.close().await;
    let log = mock.log();
    for call in [
        "GetSize pb",
        "List pb",
        "Search pb number 5550102222",
        "Pull pb 1.vcf",
    ] {
        assert!(
            log.iter().any(|entry| entry.starts_with(call)),
            "{call} missing from {log:?}"
        );
    }
    assert!(log.iter().any(|entry| entry.starts_with("RemoveSession")));
}
