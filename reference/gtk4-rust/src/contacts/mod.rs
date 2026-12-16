//! Contact model and the in-memory store used for search and caller matching.

use std::collections::HashMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::core::number::{normalize_for_match, number_contains_fragment, MIN_SUFFIX_MATCH};

/// What a telephone number is used for, as declared by the phone's vCard.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PhoneKind {
    Mobile,
    Work,
    Home,
    Main,
    Fax,
    Other,
}

impl PhoneKind {
    pub fn label(self) -> &'static str {
        match self {
            PhoneKind::Mobile => "Mobile",
            PhoneKind::Work => "Work",
            PhoneKind::Home => "Home",
            PhoneKind::Main => "Main",
            PhoneKind::Fax => "Fax",
            PhoneKind::Other => "Other",
        }
    }

    /// vCard `TYPE` token (case-insensitive) to a kind.
    pub fn from_vcard_type(token: &str) -> Option<Self> {
        Some(match token.trim().to_ascii_uppercase().as_str() {
            "CELL" | "MOBILE" => PhoneKind::Mobile,
            "WORK" => PhoneKind::Work,
            "HOME" => PhoneKind::Home,
            "MAIN" => PhoneKind::Main,
            "FAX" | "FACSIMILE" => PhoneKind::Fax,
            "VOICE" | "OTHER" | "PREF" | "TEXT" | "MSG" => PhoneKind::Other,
            _ => return None,
        })
    }
}

/// One telephone number of a contact.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContactNumber {
    /// The number exactly as the phone supplied it.
    pub number: String,
    pub kinds: Vec<PhoneKind>,
    /// The phone marked this number as preferred.
    pub preferred: bool,
}

impl ContactNumber {
    pub fn new(number: impl Into<String>) -> Self {
        Self {
            number: number.into(),
            kinds: Vec::new(),
            preferred: false,
        }
    }

    /// Label for the UI: the most specific kind, or "Phone".
    pub fn label(&self) -> &'static str {
        for kind in &self.kinds {
            if *kind != PhoneKind::Other {
                return kind.label();
            }
        }
        if self.kinds.is_empty() {
            "Phone"
        } else {
            PhoneKind::Other.label()
        }
    }
}

/// A phonebook entry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Contact {
    /// Stable identifier (vCard UID, or a hash of name and numbers).
    pub id: String,
    pub display_name: String,
    pub family_name: Option<String>,
    pub given_name: Option<String>,
    pub numbers: Vec<ContactNumber>,
    /// MIME type of the phone-supplied picture, when there is one.
    pub photo_mime: Option<String>,
    /// Raw bytes of the phone-supplied picture. Never persisted by default.
    #[serde(skip)]
    pub photo: Option<Arc<[u8]>>,
}

impl Contact {
    /// One or two upper-case letters for the avatar.
    pub fn initials(&self) -> String {
        let words: Vec<&str> = self
            .display_name
            .split(|c: char| c.is_whitespace() || c == '-' || c == '_')
            .filter(|w| w.chars().any(char::is_alphanumeric))
            .collect();
        let first = |w: &str| {
            w.chars()
                .find(|c| c.is_alphanumeric())
                .map(|c| c.to_uppercase().to_string())
        };
        match words.as_slice() {
            [] => "?".to_string(),
            [only] => {
                let mut chars: Vec<char> = only.chars().filter(|c| c.is_alphanumeric()).collect();
                if chars.is_empty() {
                    "?".to_string()
                } else {
                    chars.truncate(if chars.len() > 1 && !only.is_ascii() {
                        2
                    } else {
                        1
                    });
                    chars.into_iter().collect::<String>().to_uppercase()
                }
            }
            [first_word, .., last_word] => {
                let a = first(first_word).unwrap_or_default();
                let b = first(last_word).unwrap_or_default();
                format!("{a}{b}")
            }
        }
    }

    /// The number to dial when the user taps the contact directly.
    pub fn primary_number(&self) -> Option<&ContactNumber> {
        self.numbers
            .iter()
            .find(|n| n.preferred)
            .or_else(|| {
                self.numbers
                    .iter()
                    .find(|n| n.kinds.contains(&PhoneKind::Mobile))
            })
            .or_else(|| self.numbers.first())
    }

    /// Case-insensitive name comparison key.
    pub fn sort_key(&self) -> String {
        self.display_name.to_lowercase()
    }

    /// First letter of the name for alphabetical sections (`#` for others).
    pub fn section(&self) -> char {
        self.display_name
            .chars()
            .find(|c| c.is_alphanumeric())
            .map(|c| c.to_uppercase().next().unwrap_or('#'))
            .unwrap_or('#')
    }

    /// True when the contact matches a free-text query by name or number.
    pub fn matches_query(&self, query: &str) -> bool {
        let q = query.trim();
        if q.is_empty() {
            return true;
        }
        if self.display_name.to_lowercase().contains(&q.to_lowercase()) {
            return true;
        }
        if let Some(given) = &self.given_name {
            if given.to_lowercase().contains(&q.to_lowercase()) {
                return true;
            }
        }
        if let Some(family) = &self.family_name {
            if family.to_lowercase().contains(&q.to_lowercase()) {
                return true;
            }
        }
        let has_digits = q.chars().any(|c| c.is_ascii_digit());
        has_digits
            && self
                .numbers
                .iter()
                .any(|n| number_contains_fragment(&n.number, q))
    }
}

/// Sorted, indexed contacts for one phone.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ContactStore {
    contacts: Vec<Contact>,
    /// Full normalised number → indices into `contacts`.
    exact_index: HashMap<String, Vec<usize>>,
    /// Digit suffix (length ≥ [`MIN_SUFFIX_MATCH`], shorter than the full
    /// number) → indices into `contacts`.
    suffix_index: HashMap<String, Vec<usize>>,
}

impl ContactStore {
    /// Builds a store sorted by display name.
    pub fn new(mut contacts: Vec<Contact>) -> Self {
        contacts.sort_by(|a, b| a.sort_key().cmp(&b.sort_key()).then(a.id.cmp(&b.id)));
        contacts.dedup_by(|a, b| a.id == b.id && a.display_name == b.display_name);
        let mut exact_index: HashMap<String, Vec<usize>> = HashMap::new();
        let mut suffix_index: HashMap<String, Vec<usize>> = HashMap::new();
        for (idx, contact) in contacts.iter().enumerate() {
            for number in &contact.numbers {
                let Some(digits) = normalize_for_match(&number.number) else {
                    continue;
                };
                // Every full number is indexed (short numbers only match
                // exactly); longer numbers also match by digit suffix.
                exact_index.entry(digits.clone()).or_default().push(idx);
                for len in MIN_SUFFIX_MATCH..digits.len() {
                    let key = digits[digits.len() - len..].to_string();
                    let entry = suffix_index.entry(key).or_default();
                    if !entry.contains(&idx) {
                        entry.push(idx);
                    }
                }
            }
        }
        Self {
            contacts,
            exact_index,
            suffix_index,
        }
    }

    pub fn len(&self) -> usize {
        self.contacts.len()
    }

    pub fn is_empty(&self) -> bool {
        self.contacts.is_empty()
    }

    pub fn as_slice(&self) -> &[Contact] {
        &self.contacts
    }

    pub fn iter(&self) -> std::slice::Iter<'_, Contact> {
        self.contacts.iter()
    }

    /// Contacts matching `query`, in alphabetical order.
    pub fn search(&self, query: &str, limit: usize) -> Vec<&Contact> {
        if limit == 0 {
            return Vec::new();
        }
        self.contacts
            .iter()
            .filter(|c| c.matches_query(query))
            .take(limit)
            .collect()
    }

    /// Finds the contact whose number matches `number`, preferring the most
    /// specific (longest) suffix match.
    pub fn match_number(&self, number: &str) -> Option<&Contact> {
        let digits = normalize_for_match(number)?;
        // An exact number always wins over a suffix of a longer one.
        if let Some(contact) = self
            .exact_index
            .get(&digits)
            .and_then(|indices| indices.first())
            .map(|&i| &self.contacts[i])
        {
            return Some(contact);
        }
        // Otherwise try progressively shorter suffixes (longest first).
        for len in (MIN_SUFFIX_MATCH..=digits.len()).rev() {
            let suffix = &digits[digits.len() - len..];
            if let Some(contact) = self
                .suffix_index
                .get(suffix)
                .and_then(|indices| indices.first())
                .map(|&i| &self.contacts[i])
            {
                return Some(contact);
            }
        }
        None
    }

    /// Alphabetical section starts: `(letter, index of first contact)`.
    pub fn sections(&self) -> Vec<(char, usize)> {
        let mut out: Vec<(char, usize)> = Vec::new();
        for (idx, contact) in self.contacts.iter().enumerate() {
            let letter = contact.section();
            if out.last().map(|(l, _)| *l) != Some(letter) {
                out.push((letter, idx));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contact(name: &str, numbers: &[(&str, PhoneKind, bool)]) -> Contact {
        Contact {
            id: format!("id-{name}"),
            display_name: name.to_string(),
            family_name: name.split(' ').next_back().map(str::to_string),
            given_name: name.split(' ').next().map(str::to_string),
            numbers: numbers
                .iter()
                .map(|(n, kind, pref)| ContactNumber {
                    number: n.to_string(),
                    kinds: vec![*kind],
                    preferred: *pref,
                })
                .collect(),
            photo_mime: None,
            photo: None,
        }
    }

    fn sample() -> ContactStore {
        ContactStore::new(vec![
            contact(
                "Ada Lovelace",
                &[("+1 555 010 1234", PhoneKind::Mobile, true)],
            ),
            contact(
                "Grace Hopper",
                &[
                    ("555-010-2222", PhoneKind::Work, false),
                    ("555-010-3333", PhoneKind::Home, false),
                ],
            ),
            contact(
                "Émile Durkheim",
                &[("+33 1 23 45 67 89", PhoneKind::Home, false)],
            ),
            contact("123 Services", &[("123", PhoneKind::Other, false)]),
        ])
    }

    #[test]
    fn store_is_sorted_and_deduplicated() {
        let mut store = sample();
        let names: Vec<&str> = store.iter().map(|c| c.display_name.as_str()).collect();
        assert_eq!(
            names,
            [
                "123 Services",
                "Ada Lovelace",
                "Grace Hopper",
                "Émile Durkheim"
            ]
        );
        let dup = store.contacts[1].clone();
        store = ContactStore::new(vec![store.contacts[0].clone(), dup.clone(), dup]);
        assert_eq!(store.len(), 2);
    }

    #[test]
    fn search_matches_names_and_numbers() {
        let store = sample();
        assert_eq!(store.search("ada", 10).len(), 1);
        assert_eq!(store.search("LOVELACE", 10).len(), 1);
        assert_eq!(store.search("2222", 10)[0].display_name, "Grace Hopper");
        assert_eq!(store.search("+1 555", 10)[0].display_name, "Ada Lovelace");
        assert!(store.search("zzz", 10).is_empty());
        assert_eq!(store.search("", 2).len(), 2, "empty query lists everything");
        assert!(store.search("a", 0).is_empty());
    }

    #[test]
    fn number_matching_uses_the_longest_suffix() {
        let store = ContactStore::new(vec![
            contact("Short", &[("5550101234", PhoneKind::Mobile, false)]),
            contact("Long", &[("+1 555 010 1234", PhoneKind::Mobile, false)]),
        ]);
        // An exact number wins over a suffix of a longer number.
        assert_eq!(
            store.match_number("+15550101234").unwrap().display_name,
            "Long"
        );
        assert_eq!(
            store.match_number("5550101234").unwrap().display_name,
            "Short"
        );
        // A 7-digit fragment is a suffix of both; ties resolve by sort order.
        assert_eq!(store.match_number("0101234").unwrap().display_name, "Long");
        assert!(store.match_number("9999999").is_none());
        assert!(store.match_number("").is_none());
        assert!(store.match_number("12A").is_none());
    }

    #[test]
    fn short_numbers_only_match_exactly() {
        let store = sample();
        assert_eq!(
            store.match_number("123").unwrap().display_name,
            "123 Services"
        );
        assert!(store.match_number("9123").is_none());
    }

    #[test]
    fn sections_group_contacts_by_first_letter() {
        let store = sample();
        let sections = store.sections();
        assert_eq!(sections, vec![('1', 0), ('A', 1), ('G', 2), ('É', 3)]);
    }

    #[test]
    fn initials_use_first_and_last_word() {
        assert_eq!(contact("Ada Lovelace", &[]).initials(), "AL");
        assert_eq!(contact("Cher", &[]).initials(), "C");
        assert_eq!(contact("Jean-Luc Picard", &[]).initials(), "JP");
        assert_eq!(contact("  ", &[]).initials(), "?");
        assert_eq!(contact("Émile Durkheim", &[]).initials(), "ÉD");
    }

    #[test]
    fn primary_number_prefers_preferred_then_mobile() {
        let c = contact(
            "Grace Hopper",
            &[
                ("111", PhoneKind::Work, false),
                ("222", PhoneKind::Mobile, false),
                ("333", PhoneKind::Home, true),
            ],
        );
        assert_eq!(c.primary_number().unwrap().number, "333");
        let c = contact(
            "Grace Hopper",
            &[
                ("111", PhoneKind::Work, false),
                ("222", PhoneKind::Mobile, false),
            ],
        );
        assert_eq!(c.primary_number().unwrap().number, "222");
        let c = contact("Nobody", &[]);
        assert!(c.primary_number().is_none());
    }

    #[test]
    fn number_labels_are_specific() {
        let n = ContactNumber {
            number: "1".into(),
            kinds: vec![PhoneKind::Other, PhoneKind::Mobile],
            preferred: false,
        };
        assert_eq!(n.label(), "Mobile");
        assert_eq!(ContactNumber::new("1").label(), "Phone");
        assert_eq!(PhoneKind::from_vcard_type("cell"), Some(PhoneKind::Mobile));
        assert_eq!(PhoneKind::from_vcard_type("WORK"), Some(PhoneKind::Work));
        assert_eq!(PhoneKind::from_vcard_type("nonsense"), None);
    }
}
