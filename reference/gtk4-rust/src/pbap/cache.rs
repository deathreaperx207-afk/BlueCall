//! Optional on-disk cache for contacts and call history.
//!
//! Disabled by default: BlueCall keeps phonebook data in memory only. When
//! the user turns persistence on, the data is stored as JSON in the user's
//! cache directory with user-only permissions, so caller names still resolve
//! after a restart. Contact photos are never written to disk.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::create_private_dir;
use crate::contacts::Contact;
use crate::recents::CallRecord;

const FORMAT_VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct ContactsFile {
    version: u32,
    contacts: Vec<Contact>,
}

#[derive(Serialize, Deserialize)]
struct RecentsFile {
    version: u32,
    records: Vec<CallRecord>,
}

/// A directory of cached phonebook data.
#[derive(Clone, Debug)]
pub struct DiskCache {
    dir: PathBuf,
}

impl DiskCache {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn contacts_path(&self, address: &str) -> PathBuf {
        self.dir
            .join(format!("contacts-{}.json", file_key(address)))
    }

    fn recents_path(&self, address: &str) -> PathBuf {
        self.dir.join(format!("recents-{}.json", file_key(address)))
    }

    pub fn has_contacts(&self, address: &str) -> bool {
        self.contacts_path(address).is_file()
    }

    pub fn has_recents(&self, address: &str) -> bool {
        self.recents_path(address).is_file()
    }

    pub fn load_contacts(&self, address: &str) -> Option<Vec<Contact>> {
        let raw = fs::read_to_string(self.contacts_path(address)).ok()?;
        let file: ContactsFile = serde_json::from_str(&raw).ok()?;
        (file.version == FORMAT_VERSION).then_some(file.contacts)
    }

    pub fn save_contacts(&self, address: &str, contacts: &[Contact]) -> io::Result<()> {
        let file = ContactsFile {
            version: FORMAT_VERSION,
            contacts: contacts.to_vec(),
        };
        write_private(&self.contacts_path(address), &file)
    }

    pub fn load_recents(&self, address: &str) -> Option<Vec<CallRecord>> {
        let raw = fs::read_to_string(self.recents_path(address)).ok()?;
        let file: RecentsFile = serde_json::from_str(&raw).ok()?;
        (file.version == FORMAT_VERSION).then_some(file.records)
    }

    pub fn save_recents(&self, address: &str, records: &[CallRecord]) -> io::Result<()> {
        let file = RecentsFile {
            version: FORMAT_VERSION,
            records: records.to_vec(),
        };
        write_private(&self.recents_path(address), &file)
    }

    /// Deletes every cached file.
    pub fn clear(&self) -> io::Result<()> {
        if !self.dir.exists() {
            return Ok(());
        }
        for entry in fs::read_dir(&self.dir)? {
            let entry = entry?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("contacts-") || name.starts_with("recents-") {
                let _ = fs::remove_file(entry.path());
            }
        }
        Ok(())
    }
}

/// Bluetooth addresses become safe, stable file names.
fn file_key(address: &str) -> String {
    address
        .trim()
        .to_ascii_uppercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect()
}

fn write_private<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    if let Some(parent) = path.parent() {
        create_private_dir(parent)?;
    }
    let json =
        serde_json::to_vec(value).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    let tmp = path.with_extension("json.tmp");
    {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)?;
        file.write_all(&json)?;
        file.sync_all()?;
    }
    fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contacts::ContactNumber;

    fn contact() -> Contact {
        Contact {
            id: "1".into(),
            display_name: "Ada Lovelace".into(),
            family_name: Some("Lovelace".into()),
            given_name: Some("Ada".into()),
            numbers: vec![ContactNumber::new("+15550101234")],
            photo_mime: Some("image/jpeg".into()),
            photo: Some(std::sync::Arc::from(&b"jpeg-bytes"[..])),
        }
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("bluecall-cache-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn contacts_round_trip_without_photos() {
        let dir = temp_dir("contacts");
        let cache = DiskCache::new(&dir);
        assert!(!cache.has_contacts("AA:BB:CC:DD:EE:FF"));
        cache
            .save_contacts("AA:BB:CC:DD:EE:FF", &[contact()])
            .unwrap();
        assert!(cache.has_contacts("AA:BB:CC:DD:EE:FF"));
        let loaded = cache.load_contacts("AA:BB:CC:DD:EE:FF").unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].display_name, "Ada Lovelace");
        assert!(loaded[0].photo.is_none(), "photos are never persisted");

        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(cache.contacts_path("AA:BB:CC:DD:EE:FF"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn recents_round_trip_and_clear_removes_everything() {
        let dir = temp_dir("recents");
        let cache = DiskCache::new(&dir);
        let record = CallRecord {
            id: "r1".into(),
            name: Some("Ada".into()),
            number: Some("+15550101234".into()),
            kind: crate::recents::CallKind::Incoming,
            timestamp: None,
            duration_secs: Some(12),
            folder: "cch".into(),
        };
        cache
            .save_recents("aa:bb:cc:dd:ee:ff", std::slice::from_ref(&record))
            .unwrap();
        assert!(cache.has_recents("AA:BB:CC:DD:EE:FF"));
        assert_eq!(
            cache.load_recents("AA:BB:CC:DD:EE:FF").unwrap(),
            vec![record]
        );
        cache
            .save_contacts("AA:BB:CC:DD:EE:FF", &[contact()])
            .unwrap();

        cache.clear().unwrap();
        assert!(!cache.has_recents("AA:BB:CC:DD:EE:FF"));
        assert!(!cache.has_contacts("AA:BB:CC:DD:EE:FF"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn unreadable_or_foreign_files_are_ignored() {
        let dir = temp_dir("bad");
        let cache = DiskCache::new(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(cache.contacts_path("AA:BB:CC:DD:EE:FF"), "{ not json").unwrap();
        assert!(cache.load_contacts("AA:BB:CC:DD:EE:FF").is_none());
        fs::write(
            cache.recents_path("AA:BB:CC:DD:EE:FF"),
            r#"{"version":99,"records":[]}"#,
        )
        .unwrap();
        assert!(cache.load_recents("AA:BB:CC:DD:EE:FF").is_none());
        // Clearing a directory that does not exist is fine.
        DiskCache::new(dir.join("missing")).clear().unwrap();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn file_keys_are_safe() {
        assert_eq!(file_key("AA:BB:CC:DD:EE:FF"), "AA_BB_CC_DD_EE_FF");
        assert_eq!(file_key(" aa:bb:cc:dd:ee:ff "), "AA_BB_CC_DD_EE_FF");
        assert_eq!(file_key("../../etc/passwd"), "______ETC_PASSWD");
    }
}
