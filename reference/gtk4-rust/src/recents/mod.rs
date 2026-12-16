//! Call history records retrieved from the phone through PBAP.

use serde::{Deserialize, Serialize};

use crate::contacts::ContactStore;
use crate::core::number::number_contains_fragment;

/// Direction of a call-history entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CallKind {
    Incoming,
    Outgoing,
    Missed,
    /// The phone did not say (some devices omit the `X-IRMC-CALL-DATETIME` type).
    Unknown,
}

impl CallKind {
    pub fn label(self) -> &'static str {
        match self {
            CallKind::Incoming => "Incoming",
            CallKind::Outgoing => "Outgoing",
            CallKind::Missed => "Missed",
            CallKind::Unknown => "Call",
        }
    }

    pub fn from_pbap_type(value: &str) -> Option<Self> {
        Some(match value.trim().to_ascii_uppercase().as_str() {
            "INCOMING" => CallKind::Incoming,
            "OUTGOING" => CallKind::Outgoing,
            "MISSED" => CallKind::Missed,
            _ => return None,
        })
    }
}

/// A timestamp as written in `X-IRMC-CALL-DATETIME`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallTimestamp {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    /// `true` when the phone appended `Z` (UTC); otherwise it is local time.
    pub utc: bool,
}

impl CallTimestamp {
    /// Sort key: seconds since the Unix epoch. Timestamps without a zone are
    /// treated as UTC so that all records from one phone compare consistently.
    pub fn sort_key(&self) -> i64 {
        days_from_civil(self.year, self.month, self.day) * 86_400
            + i64::from(self.hour) * 3_600
            + i64::from(self.minute) * 60
            + i64::from(self.second)
    }

    /// `YYYY-MM-DD HH:MM` (+ ` UTC` when the phone supplied a zone).
    pub fn format(&self) -> String {
        let base = format!(
            "{:04}-{:02}-{:02} {:02}:{:02}",
            self.year, self.month, self.day, self.hour, self.minute
        );
        if self.utc {
            format!("{base} UTC")
        } else {
            base
        }
    }
}

/// Days since 1970-01-01 (Howard Hinnant's civil-from-days inverse).
fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let y = i64::from(year) - i64::from(month <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = i64::from(month);
    let d = i64::from(day);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// One call-history entry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallRecord {
    pub id: String,
    /// Name supplied by the phone for this entry, if any.
    pub name: Option<String>,
    pub number: Option<String>,
    pub kind: CallKind,
    pub timestamp: Option<CallTimestamp>,
    /// Call duration in seconds, when the phone supplied `DURATION`.
    pub duration_secs: Option<u32>,
    /// Phonebook the entry came from: `cch`, `ich`, `och` or `mch`.
    pub folder: String,
}

impl CallRecord {
    /// Sort key (newest first).
    pub fn sort_key(&self) -> i64 {
        self.timestamp.map(|t| t.sort_key()).unwrap_or(i64::MIN)
    }

    /// Name to show: the phone's own label, else the matching contact, else
    /// the number, else a neutral placeholder.
    pub fn display_title(&self, contacts: Option<&ContactStore>) -> String {
        if let Some(name) = self
            .name
            .as_deref()
            .map(str::trim)
            .filter(|n| !n.is_empty())
        {
            return name.to_string();
        }
        if let (Some(number), Some(store)) = (self.number.as_deref(), contacts) {
            if let Some(contact) = store.match_number(number) {
                return contact.display_name.clone();
            }
        }
        self.number
            .clone()
            .unwrap_or_else(|| "Unknown caller".to_string())
    }

    pub fn matches_query(&self, query: &str, contacts: Option<&ContactStore>) -> bool {
        let q = query.trim();
        if q.is_empty() {
            return true;
        }
        let lower = q.to_lowercase();
        if let Some(name) = &self.name {
            if name.to_lowercase().contains(&lower) {
                return true;
            }
        }
        if let Some(number) = &self.number {
            if q.chars().any(|c| c.is_ascii_digit()) && number_contains_fragment(number, q) {
                return true;
            }
        }
        if let (Some(number), Some(store)) = (self.number.as_deref(), contacts) {
            if let Some(contact) = store.match_number(number) {
                return contact.display_name.to_lowercase().contains(&lower);
            }
        }
        false
    }
}

/// Filter offered by the Recents tab.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RecentsFilter {
    #[default]
    All,
    Incoming,
    Outgoing,
    Missed,
}

impl RecentsFilter {
    pub const ALL: [RecentsFilter; 4] = [
        RecentsFilter::All,
        RecentsFilter::Incoming,
        RecentsFilter::Outgoing,
        RecentsFilter::Missed,
    ];

    pub fn label(self) -> &'static str {
        match self {
            RecentsFilter::All => "All",
            RecentsFilter::Incoming => "Incoming",
            RecentsFilter::Outgoing => "Outgoing",
            RecentsFilter::Missed => "Missed",
        }
    }

    pub fn accepts(self, kind: CallKind) -> bool {
        match self {
            RecentsFilter::All => true,
            RecentsFilter::Incoming => kind == CallKind::Incoming,
            RecentsFilter::Outgoing => kind == CallKind::Outgoing,
            RecentsFilter::Missed => kind == CallKind::Missed,
        }
    }
}

/// Call history for one phone, newest first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecentsStore {
    records: Vec<CallRecord>,
}

impl RecentsStore {
    pub fn new(mut records: Vec<CallRecord>) -> Self {
        records.sort_by_key(|record| std::cmp::Reverse(record.sort_key()));
        records.dedup_by(|a, b| a.id == b.id);
        Self { records }
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    pub fn as_slice(&self) -> &[CallRecord] {
        &self.records
    }

    pub fn iter(&self) -> std::slice::Iter<'_, CallRecord> {
        self.records.iter()
    }

    /// Entries for the given filter, newest first.
    pub fn filtered(&self, filter: RecentsFilter) -> Vec<&CallRecord> {
        self.records
            .iter()
            .filter(|r| filter.accepts(r.kind))
            .collect()
    }

    /// Entries for the given filter that match a search query.
    pub fn search<'a>(
        &'a self,
        filter: RecentsFilter,
        query: &str,
        contacts: Option<&'a ContactStore>,
    ) -> Vec<&'a CallRecord> {
        self.records
            .iter()
            .filter(|r| filter.accepts(r.kind) && r.matches_query(query, contacts))
            .collect()
    }

    /// How many entries of each kind the phone exposed.
    pub fn counts(&self) -> (usize, usize, usize) {
        let mut counts = (0, 0, 0);
        for r in &self.records {
            match r.kind {
                CallKind::Incoming => counts.0 += 1,
                CallKind::Outgoing => counts.1 += 1,
                CallKind::Missed => counts.2 += 1,
                CallKind::Unknown => {}
            }
        }
        counts
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contacts::{Contact, ContactNumber};

    fn ts(year: i32, month: u32, day: u32, hour: u32) -> CallTimestamp {
        CallTimestamp {
            year,
            month,
            day,
            hour,
            minute: 30,
            second: 0,
            utc: false,
        }
    }

    fn record(id: &str, number: &str, kind: CallKind, t: Option<CallTimestamp>) -> CallRecord {
        CallRecord {
            id: id.into(),
            name: None,
            number: Some(number.into()),
            kind,
            timestamp: t,
            duration_secs: None,
            folder: "cch".into(),
        }
    }

    #[test]
    fn civil_dates_convert_to_epoch_days() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 3, 1), 11017);
        assert_eq!(days_from_civil(1969, 12, 31), -1);
        assert_eq!(ts(2024, 8, 12, 10).sort_key(), 1_723_458_600);
    }

    #[test]
    fn timestamps_format_with_and_without_zone() {
        assert_eq!(ts(2024, 8, 12, 10).format(), "2024-08-12 10:30");
        let utc = CallTimestamp {
            utc: true,
            ..ts(2024, 8, 12, 10)
        };
        assert_eq!(utc.format(), "2024-08-12 10:30 UTC");
    }

    #[test]
    fn store_is_sorted_newest_first_and_deduplicated() {
        let store = RecentsStore::new(vec![
            record("a", "1", CallKind::Incoming, Some(ts(2024, 1, 1, 9))),
            record("b", "2", CallKind::Missed, Some(ts(2024, 3, 1, 9))),
            record("a", "1", CallKind::Incoming, Some(ts(2024, 1, 1, 9))),
            record("c", "3", CallKind::Outgoing, None),
        ]);
        let ids: Vec<&str> = store.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["b", "a", "c"]);
        assert_eq!(store.len(), 3);
    }

    #[test]
    fn filters_and_counts() {
        let store = RecentsStore::new(vec![
            record("a", "1", CallKind::Incoming, None),
            record("b", "2", CallKind::Missed, None),
            record("c", "3", CallKind::Outgoing, None),
            record("d", "4", CallKind::Unknown, None),
        ]);
        assert_eq!(store.filtered(RecentsFilter::All).len(), 4);
        assert_eq!(store.filtered(RecentsFilter::Incoming).len(), 1);
        assert_eq!(store.filtered(RecentsFilter::Outgoing)[0].id, "c");
        assert_eq!(store.filtered(RecentsFilter::Missed)[0].id, "b");
        assert_eq!(store.counts(), (1, 1, 1));
        assert!(RecentsFilter::All.accepts(CallKind::Unknown));
    }

    #[test]
    fn titles_resolve_through_contacts() {
        let contacts = ContactStore::new(vec![Contact {
            id: "1".into(),
            display_name: "Ada Lovelace".into(),
            family_name: None,
            given_name: None,
            numbers: vec![ContactNumber::new("+1 555 010 1234")],
            photo_mime: None,
            photo: None,
        }]);
        let mut r = record("a", "5550101234", CallKind::Incoming, None);
        assert_eq!(r.display_title(Some(&contacts)), "Ada Lovelace");
        assert_eq!(r.display_title(None), "5550101234");
        r.name = Some("Grace".into());
        assert_eq!(r.display_title(Some(&contacts)), "Grace");
        let unknown = CallRecord {
            number: None,
            ..record("b", "x", CallKind::Missed, None)
        };
        assert_eq!(unknown.display_title(None), "Unknown caller");
    }

    #[test]
    fn search_matches_name_number_and_contact() {
        let contacts = ContactStore::new(vec![Contact {
            id: "1".into(),
            display_name: "Ada Lovelace".into(),
            family_name: None,
            given_name: None,
            numbers: vec![ContactNumber::new("+1 555 010 1234")],
            photo_mime: None,
            photo: None,
        }]);
        let store = RecentsStore::new(vec![record("a", "5550101234", CallKind::Incoming, None)]);
        assert_eq!(
            store
                .search(RecentsFilter::All, "ada", Some(&contacts))
                .len(),
            1
        );
        assert_eq!(store.search(RecentsFilter::All, "555010", None).len(), 1);
        assert_eq!(store.search(RecentsFilter::All, "+1 555", None).len(), 1);
        assert!(store.search(RecentsFilter::All, "zzz", None).is_empty());
        assert!(store
            .search(RecentsFilter::Missed, "ada", Some(&contacts))
            .is_empty());
        assert_eq!(store.search(RecentsFilter::All, "", None).len(), 1);
    }

    #[test]
    fn pbap_call_types_parse() {
        assert_eq!(
            CallKind::from_pbap_type("incoming"),
            Some(CallKind::Incoming)
        );
        assert_eq!(CallKind::from_pbap_type("MISSED"), Some(CallKind::Missed));
        assert_eq!(
            CallKind::from_pbap_type("outgoing"),
            Some(CallKind::Outgoing)
        );
        assert_eq!(CallKind::from_pbap_type("other"), None);
    }
}
