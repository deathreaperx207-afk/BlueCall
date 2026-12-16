//! Phonebook Access Profile: vCard parsing, the OBEX client and the actor
//! that loads contacts and call history on demand.

pub mod cache;
pub mod client;
pub mod vcard;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::mpsc;
use tracing::{debug, warn};
use zbus::Connection;

use crate::bus::{emit, BusHandle, EventSender};
use crate::config::{cache_dir, create_private_dir};
use crate::contacts::Contact;
use crate::core::event::{Event, PbapCommand};
use crate::recents::CallRecord;
use cache::DiskCache;
use client::{
    Filters, PbapError, PbapSession, LOCATION_INTERNAL, PHONEBOOK_COMBINED, PHONEBOOK_CONTACTS,
    PHONEBOOK_INCOMING, PHONEBOOK_MISSED, PHONEBOOK_OUTGOING,
};
use vcard::{parse_vcards, to_call_record, to_contact};

/// How long a phonebook operation may take, including the time the user needs
/// to confirm the request on the phone.
const OPERATION_TIMEOUT: Duration = Duration::from_secs(60);

/// Overrides for the phonebook actor's environment.
///
/// Production code uses the defaults: the actor opens its own session-bus
/// connection with a long method timeout (the user may need to confirm on the
/// phone) and keeps transfer files in the user's runtime directory. Tests and
/// tools hand it a private connection and directories instead.
#[derive(Default)]
pub struct PbapOptions {
    pub connection: Option<Connection>,
    pub temp_dir: Option<PathBuf>,
    pub cache_dir: Option<PathBuf>,
}

/// Starts the phonebook actor. Operations run one at a time.
pub fn spawn(
    bus: BusHandle,
    events: EventSender,
    persist: Arc<AtomicBool>,
) -> mpsc::UnboundedSender<PbapCommand> {
    spawn_with(bus, events, persist, PbapOptions::default())
}

/// Starts the actor with explicit connection and directories.
pub fn spawn_with(
    bus: BusHandle,
    events: EventSender,
    persist: Arc<AtomicBool>,
    options: PbapOptions,
) -> mpsc::UnboundedSender<PbapCommand> {
    let (tx, rx) = mpsc::unbounded_channel();
    tokio::spawn(run(bus, events, persist, options, rx));
    tx
}

/// Directory for transient transfer files: the user's runtime directory when
/// available (tmpfs), otherwise a private cache directory.
pub fn temp_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(cache_dir)?;
    Some(base.join("bluecall"))
}

struct Actor {
    bus: BusHandle,
    events: EventSender,
    persist: Arc<AtomicBool>,
    cache: Option<DiskCache>,
    /// Transfer directory; `None` derives it from the environment.
    temp_dir: Option<PathBuf>,
    /// A connection supplied by the caller (tests, tools).
    fixed_conn: Option<Connection>,
    /// The actor's own long-timeout session connection.
    conn: Option<Connection>,
}

impl Actor {
    async fn connection(&mut self) -> Result<Connection, PbapError> {
        if let Some(conn) = &self.fixed_conn {
            return Ok(conn.clone());
        }
        if self.bus.current().is_none() {
            return Err(PbapError::Unavailable("the session bus".to_string()));
        }
        if let Some(conn) = &self.conn {
            if !conn.is_closed() {
                return Ok(conn.clone());
            }
        }
        let conn = crate::bus::connect_session(OPERATION_TIMEOUT)
            .await
            .map_err(|err| PbapError::Unavailable(format!("the session bus: {err}")))?;
        self.conn = Some(conn.clone());
        Ok(conn)
    }

    fn temp_dir(&self) -> Result<&Path, PbapError> {
        let dir = self
            .temp_dir
            .as_deref()
            .ok_or_else(|| PbapError::Other("no writable runtime directory".to_string()))?;
        create_private_dir(dir)
            .map_err(|err| PbapError::Other(format!("cannot prepare {}: {err}", dir.display())))?;
        Ok(dir)
    }

    async fn load_contacts(&mut self, address: String, refresh: bool) {
        let persist = self.persist.load(Ordering::Relaxed);
        if !refresh && persist {
            if let Some(contacts) = self.cache.as_ref().and_then(|c| c.load_contacts(&address)) {
                debug!(
                    count = contacts.len(),
                    "loaded contacts from the local cache"
                );
                emit(
                    &self.events,
                    Event::ContactsLoaded {
                        address,
                        contacts,
                        from_cache: true,
                    },
                );
                return;
            }
        }
        let result = match (self.connection().await, self.temp_dir()) {
            (Ok(conn), Ok(dir)) => {
                tokio::time::timeout(OPERATION_TIMEOUT, fetch_contacts(&conn, &address, dir))
                    .await
                    .unwrap_or_else(|_| {
                        Err(PbapError::Other("The phonebook request timed out.".into()))
                    })
            }
            (Err(err), _) | (_, Err(err)) => Err(err),
        };
        match result {
            Ok(contacts) => {
                if persist {
                    if let Some(cache) = &self.cache {
                        if let Err(err) = cache.save_contacts(&address, &contacts) {
                            warn!(%err, "cannot write the contact cache");
                        }
                    }
                }
                emit(
                    &self.events,
                    Event::ContactsLoaded {
                        address,
                        contacts,
                        from_cache: false,
                    },
                );
            }
            Err(err) => emit(
                &self.events,
                Event::ContactsFailed {
                    address,
                    error: err.to_string(),
                },
            ),
        }
    }

    async fn load_recents(&mut self, address: String, refresh: bool) {
        let persist = self.persist.load(Ordering::Relaxed);
        if !refresh && persist {
            if let Some(records) = self.cache.as_ref().and_then(|c| c.load_recents(&address)) {
                emit(
                    &self.events,
                    Event::RecentsLoaded {
                        address,
                        records,
                        notes: vec!["Shown from the local cache.".to_string()],
                    },
                );
                return;
            }
        }
        let result = match (self.connection().await, self.temp_dir()) {
            (Ok(conn), Ok(dir)) => {
                tokio::time::timeout(OPERATION_TIMEOUT, fetch_recents(&conn, &address, dir))
                    .await
                    .unwrap_or_else(|_| {
                        Err(PbapError::Other(
                            "The call history request timed out.".into(),
                        ))
                    })
            }
            (Err(err), _) | (_, Err(err)) => Err(err),
        };
        match result {
            Ok((records, notes)) => {
                if persist {
                    if let Some(cache) = &self.cache {
                        if let Err(err) = cache.save_recents(&address, &records) {
                            warn!(%err, "cannot write the call history cache");
                        }
                    }
                }
                emit(
                    &self.events,
                    Event::RecentsLoaded {
                        address,
                        records,
                        notes,
                    },
                );
            }
            Err(err) => emit(
                &self.events,
                Event::RecentsFailed {
                    address,
                    error: err.to_string(),
                },
            ),
        }
    }
}

async fn run(
    bus: BusHandle,
    events: EventSender,
    persist: Arc<AtomicBool>,
    options: PbapOptions,
    mut commands: mpsc::UnboundedReceiver<PbapCommand>,
) {
    let mut actor = Actor {
        bus,
        events,
        persist,
        cache: options.cache_dir.or_else(cache_dir).map(DiskCache::new),
        temp_dir: options.temp_dir.or_else(temp_dir),
        fixed_conn: options.connection,
        conn: None,
    };
    while let Some(command) = commands.recv().await {
        match command {
            PbapCommand::LoadContacts { address, refresh } => {
                actor.load_contacts(address, refresh).await;
            }
            PbapCommand::LoadRecents { address, refresh } => {
                actor.load_recents(address, refresh).await;
            }
            PbapCommand::ClearCache => {
                if let Some(cache) = &actor.cache {
                    if let Err(err) = cache.clear() {
                        warn!(%err, "cannot clear the phonebook cache");
                    }
                }
            }
        }
    }
}

/// Pulls and parses the phone's saved contacts (`pb`).
pub async fn fetch_contacts(
    conn: &Connection,
    address: &str,
    temp_dir: &Path,
) -> Result<Vec<Contact>, PbapError> {
    let mut session = PbapSession::open(conn, address, temp_dir).await?;
    let result = async {
        session
            .select(LOCATION_INTERNAL, PHONEBOOK_CONTACTS)
            .await?;
        let data =
            pull_with_fallback(&mut session, &Filters::contacts(), PHONEBOOK_CONTACTS).await?;
        let text = String::from_utf8_lossy(&data);
        Ok(parse_vcards(&text).iter().filter_map(to_contact).collect())
    }
    .await;
    session.close().await;
    result
}

/// Pulls and parses the phone's call history.
///
/// The combined folder (`cch`) is tried first; phones that do not expose it
/// are read folder by folder, and every missing category is reported.
pub async fn fetch_recents(
    conn: &Connection,
    address: &str,
    temp_dir: &Path,
) -> Result<(Vec<CallRecord>, Vec<String>), PbapError> {
    let mut session = PbapSession::open(conn, address, temp_dir).await?;
    let mut notes: Vec<String> = Vec::new();
    let result = async {
        match pull_folder(&mut session, PHONEBOOK_COMBINED).await {
            Ok(records) if !records.is_empty() => return Ok((records, notes)),
            Ok(_) => notes.push(
                "The phone's combined call history is empty; reading the individual folders."
                    .to_string(),
            ),
            Err(err) if err.is_unsupported() => notes.push(
                "This phone does not expose a combined call history; reading the individual \
                 folders."
                    .to_string(),
            ),
            Err(err) => return Err(err),
        }
        let mut all = Vec::new();
        for (folder, label) in [
            (PHONEBOOK_INCOMING, "incoming"),
            (PHONEBOOK_OUTGOING, "outgoing"),
            (PHONEBOOK_MISSED, "missed"),
        ] {
            match pull_folder(&mut session, folder).await {
                Ok(records) => all.extend(records),
                Err(err) if err.is_unsupported() => {
                    notes.push(format!("This phone does not expose {label} calls."))
                }
                Err(err) => notes.push(format!("Could not read {label} calls: {err}")),
            }
        }
        Ok((all, notes))
    }
    .await;
    session.close().await;
    result
}

async fn pull_folder(
    session: &mut PbapSession,
    folder: &str,
) -> Result<Vec<CallRecord>, PbapError> {
    session.select(LOCATION_INTERNAL, folder).await?;
    let data = pull_with_fallback(session, &Filters::call_history(), folder).await?;
    let text = String::from_utf8_lossy(&data);
    Ok(parse_vcards(&text)
        .iter()
        .enumerate()
        .filter_map(|(index, card)| to_call_record(card, folder, index))
        .collect())
}

/// Pulls with the given filters, retrying once with the most conservative
/// request for phones that reject vCard 3.0 or field filters.
async fn pull_with_fallback(
    session: &mut PbapSession,
    filters: &Filters,
    folder: &str,
) -> Result<Vec<u8>, PbapError> {
    match session.pull_all(filters).await {
        Ok(data) => Ok(data),
        Err(err) if err.is_unsupported() || matches!(err, PbapError::Other(_)) => {
            debug!(%err, folder, "retrying the phonebook pull without filters");
            session.select(LOCATION_INTERNAL, folder).await?;
            session.pull_all(&Filters::minimal()).await
        }
        Err(err) => Err(err),
    }
}
