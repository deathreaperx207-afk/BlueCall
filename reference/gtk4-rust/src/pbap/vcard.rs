//! A tolerant vCard reader for the data phones return over PBAP.
//!
//! Handles vCard 2.1 (quoted-printable, base64, `ENCODING=b`), 3.0 (folded
//! lines, escaped text) and 4.0 (`tel:` URIs, data-URI photos) without any
//! external dependency. It never contacts the network: photo URIs are ignored.

use std::sync::Arc;

use crate::contacts::{Contact, ContactNumber, PhoneKind};
use crate::core::number::strip_tel_scheme;
use crate::recents::{CallKind, CallRecord, CallTimestamp};

/// Largest contact photo kept in memory (bytes).
pub const MAX_PHOTO_BYTES: usize = 2 * 1024 * 1024;

/// A `NAME=value` parameter; `values` holds every comma-separated value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parameter {
    pub name: String,
    pub values: Vec<String>,
}

/// One logical vCard property line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Property {
    /// Optional group prefix (`item1.TEL`).
    pub group: Option<String>,
    /// Upper-case property name (`TEL`, `X-IRMC-CALL-DATETIME`, …).
    pub name: String,
    pub params: Vec<Parameter>,
    /// The raw, still encoded value.
    pub raw_value: String,
}

impl Property {
    pub fn param(&self, name: &str) -> Option<&Parameter> {
        self.params
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(name))
    }

    /// Every value of every parameter with this name (a property may repeat
    /// `TYPE`, as in `TEL;WORK;VOICE:`).
    pub fn param_values(&self, name: &str) -> Vec<&str> {
        self.params
            .iter()
            .filter(|p| p.name.eq_ignore_ascii_case(name))
            .flat_map(|p| p.values.iter().map(String::as_str))
            .collect()
    }

    /// True when any `TYPE` parameter carries `token`.
    pub fn has_type(&self, token: &str) -> bool {
        self.param_values("TYPE")
            .iter()
            .any(|v| v.eq_ignore_ascii_case(token))
    }

    pub fn is_quoted_printable(&self) -> bool {
        self.param("ENCODING").is_some_and(|p| {
            p.values
                .iter()
                .any(|v| v.eq_ignore_ascii_case("QUOTED-PRINTABLE"))
        })
    }

    pub fn is_base64(&self) -> bool {
        self.param("ENCODING").is_some_and(|p| {
            p.values
                .iter()
                .any(|v| v.eq_ignore_ascii_case("b") || v.eq_ignore_ascii_case("base64"))
        })
    }

    pub fn charset(&self) -> Option<&str> {
        self.param("CHARSET")
            .and_then(|p| p.values.first())
            .map(String::as_str)
    }
}

/// A parsed vCard.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VCard {
    pub properties: Vec<Property>,
}

impl VCard {
    pub fn all(&self, name: &str) -> Vec<&Property> {
        self.properties
            .iter()
            .filter(|p| p.name.eq_ignore_ascii_case(name))
            .collect()
    }

    pub fn first(&self, name: &str) -> Option<&Property> {
        self.properties
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(name))
    }

    /// Decodes a property's value into text (charset, transfer encoding and
    /// vCard escaping applied).
    pub fn text(&self, property: &Property) -> String {
        if property.is_quoted_printable() {
            let bytes = decode_quoted_printable(property.raw_value.as_bytes());
            return bytes_to_string(&bytes, property.charset());
        }
        if property.is_base64() {
            if let Some(bytes) = decode_base64(&property.raw_value) {
                return bytes_to_string(&bytes, property.charset());
            }
        }
        unescape_text(&property.raw_value)
    }

    /// Decoded text of the first property with this name.
    pub fn text_of(&self, name: &str) -> Option<String> {
        self.first(name).map(|p| self.text(p))
    }

    /// Raw bytes of a binary (base64) property.
    pub fn binary(&self, property: &Property) -> Option<Vec<u8>> {
        if let Some(rest) = property.raw_value.trim().strip_prefix("data:") {
            // vCard 4.0 data URI: data:image/jpeg;base64,....
            let (meta, data) = rest.split_once(',')?;
            return meta
                .rsplit(';')
                .next()
                .filter(|enc| enc.eq_ignore_ascii_case("base64"))
                .and_then(|_| decode_base64(data));
        }
        if property.is_base64() {
            return decode_base64(&property.raw_value);
        }
        None
    }
}

fn bytes_to_string(bytes: &[u8], charset: Option<&str>) -> String {
    let latin1 = charset.is_some_and(|c| {
        let c = c.to_ascii_lowercase();
        c.contains("8859-1") || c.contains("latin1") || c == "iso-8859-1"
    });
    if latin1 {
        bytes.iter().map(|&b| b as char).collect()
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

/// Splits a vCard stream into cards. Anything outside `BEGIN:VCARD` /
/// `END:VCARD` is ignored.
pub fn parse_vcards(input: &str) -> Vec<VCard> {
    let mut cards = Vec::new();
    let mut current: Option<VCard> = None;

    for line in unfold(input) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let upper = trimmed.to_ascii_uppercase();
        if upper.starts_with("BEGIN:VCARD") {
            current = Some(VCard::default());
            continue;
        }
        if upper.starts_with("END:VCARD") {
            if let Some(card) = current.take() {
                cards.push(card);
            }
            continue;
        }
        if let Some(card) = current.as_mut() {
            if let Some(property) = parse_line(trimmed) {
                card.properties.push(property);
            }
        }
    }
    cards
}

/// Joins folded physical lines into logical ones.
fn unfold(input: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut buffer = String::new();
    let mut qp = false;
    for raw in input.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if !buffer.is_empty() {
            if line.starts_with(' ') || line.starts_with('\t') {
                buffer.push_str(&line[1..]);
                continue;
            }
            if qp && buffer.ends_with('=') {
                // vCard 2.1 quoted-printable soft line break.
                buffer.pop();
                buffer.push_str(line);
                continue;
            }
        }
        if !buffer.is_empty() {
            out.push(std::mem::take(&mut buffer));
        }
        qp = is_qp_header(line);
        buffer.push_str(line);
    }
    if !buffer.is_empty() {
        out.push(buffer);
    }
    out
}

fn is_qp_header(line: &str) -> bool {
    let head = line.split(':').next().unwrap_or("");
    head.to_ascii_uppercase().contains("QUOTED-PRINTABLE")
}

/// Parses `name;param=value;param="a,b":value`.
fn parse_line(line: &str) -> Option<Property> {
    let mut in_quotes = false;
    let mut colon = None;
    for (idx, ch) in line.char_indices() {
        match ch {
            '"' => in_quotes = !in_quotes,
            ':' if !in_quotes => {
                colon = Some(idx);
                break;
            }
            _ => {}
        }
    }
    let colon = colon?;
    let head = &line[..colon];
    let raw_value = &line[colon + 1..];

    let mut parts = split_unquoted(head, ';').into_iter();
    let mut name_part = parts.next()?.trim().to_string();
    let group = match name_part.rsplit_once('.') {
        Some((group, name)) if !name.is_empty() => {
            let group = group.to_string();
            name_part = name.to_string();
            Some(group)
        }
        _ => None,
    };

    let mut params = Vec::new();
    for part in parts {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let (name, value) = match part.split_once('=') {
            Some((n, v)) => (n.trim(), v.trim()),
            // Bare parameter (vCard 2.1: `TEL;WORK;VOICE:`).
            None => ("TYPE", part),
        };
        let values = split_unquoted(value, ',')
            .into_iter()
            .map(|v| v.trim().trim_matches('"').to_string())
            .filter(|v| !v.is_empty())
            .collect();
        params.push(Parameter {
            name: name.to_ascii_uppercase(),
            values,
        });
    }

    Some(Property {
        group,
        name: name_part.to_ascii_uppercase(),
        params,
        raw_value: raw_value.to_string(),
    })
}

fn split_unquoted(input: &str, separator: char) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    for ch in input.chars() {
        match ch {
            '"' => {
                in_quotes = !in_quotes;
                current.push(ch);
            }
            c if c == separator && !in_quotes => out.push(std::mem::take(&mut current)),
            c => current.push(c),
        }
    }
    out.push(current);
    out
}

/// Applies vCard text escaping (`\n`, `\,`, `\;`, `\\`).
pub fn unescape_text(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('n') | Some('N') => out.push('\n'),
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

/// Splits a structured value on unescaped semicolons.
fn split_structured(value: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut escaped = false;
    for ch in value.chars() {
        if escaped {
            current.push('\\');
            current.push(ch);
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == ';' {
            out.push(std::mem::take(&mut current));
        } else {
            current.push(ch);
        }
    }
    if escaped {
        current.push('\\');
    }
    out.push(current);
    out
}

/// Decodes quoted-printable bytes; a trailing `=` is a soft break.
pub fn decode_quoted_printable(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        if input[i] == b'=' {
            if i + 1 == input.len() {
                break;
            }
            if i + 2 < input.len() {
                if let (Some(hi), Some(lo)) = (hex_val(input[i + 1]), hex_val(input[i + 2])) {
                    out.push(hi << 4 | lo);
                    i += 3;
                    continue;
                }
            }
            // Not a valid escape: keep the byte as-is.
            out.push(input[i]);
            i += 1;
        } else {
            out.push(input[i]);
            i += 1;
        }
    }
    out
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Decodes standard base64, ignoring whitespace and tolerating missing
/// padding. Returns `None` for anything that is not valid base64.
pub fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buffer: u32 = 0;
    let mut bits = 0u32;
    let mut seen_pad = false;
    for ch in input.bytes() {
        let value = match ch {
            b'A'..=b'Z' => ch - b'A',
            b'a'..=b'z' => ch - b'a' + 26,
            b'0'..=b'9' => ch - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => {
                seen_pad = true;
                continue;
            }
            b' ' | b'\t' | b'\r' | b'\n' => continue,
            _ => return None,
        };
        if seen_pad {
            return None;
        }
        buffer = (buffer << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }
    // Leftover bits must be zero padding only.
    if bits >= 6 || (bits > 0 && buffer != 0) {
        return None;
    }
    Some(out)
}

/// Stable 64-bit FNV-1a hash, rendered as hex.
fn fnv1a64(parts: &[&str]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for part in parts {
        for byte in part.as_bytes() {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        hash ^= 0xff;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

fn kinds_of(property: &Property) -> (Vec<PhoneKind>, bool) {
    let mut kinds = Vec::new();
    let mut preferred = property.param("PREF").is_some();
    for token in property.param_values("TYPE") {
        for part in token.split(',') {
            if part.eq_ignore_ascii_case("PREF") {
                preferred = true;
                continue;
            }
            if let Some(kind) = PhoneKind::from_vcard_type(part) {
                if !kinds.contains(&kind) {
                    kinds.push(kind);
                }
            }
        }
    }
    (kinds, preferred)
}

/// Converts a phonebook vCard into a contact. Returns `None` for cards that
/// carry neither a name nor a number.
pub fn to_contact(card: &VCard) -> Option<Contact> {
    let structured = card.first("N").map(|p| split_structured(&card.text(p)));
    let family = structured
        .as_ref()
        .and_then(|parts| parts.first())
        .map(|s| unescape_text(s).trim().to_string())
        .filter(|s| !s.is_empty());
    let given = structured
        .as_ref()
        .and_then(|parts| parts.get(1))
        .map(|s| unescape_text(s).trim().to_string())
        .filter(|s| !s.is_empty());

    let mut display_name = card
        .text_of("FN")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if display_name.is_none() {
        // Some phones only fill N; others put the whole display name in its
        // first component.
        let from_n = match (&given, &family) {
            (Some(g), Some(f)) => Some(format!("{g} {f}")),
            (Some(g), None) => Some(g.clone()),
            (None, Some(f)) => Some(f.clone()),
            (None, None) => None,
        };
        display_name = from_n.filter(|s| !s.is_empty());
    }

    let mut numbers: Vec<ContactNumber> = Vec::new();
    for property in card.all("TEL") {
        let value = strip_tel_scheme(&card.text(property)).trim().to_string();
        if value.is_empty() {
            continue;
        }
        let (kinds, preferred) = kinds_of(property);
        match numbers.iter_mut().find(|n| n.number == value) {
            Some(existing) => {
                for kind in kinds {
                    if !existing.kinds.contains(&kind) {
                        existing.kinds.push(kind);
                    }
                }
                existing.preferred |= preferred;
            }
            None => numbers.push(ContactNumber {
                number: value,
                kinds,
                preferred,
            }),
        }
    }

    if display_name.is_none() && numbers.is_empty() {
        return None;
    }
    let display_name = display_name.unwrap_or_else(|| numbers[0].number.clone());

    let (photo, photo_mime) = match card.first("PHOTO").and_then(|p| {
        card.binary(p)
            .filter(|bytes| !bytes.is_empty() && bytes.len() <= MAX_PHOTO_BYTES)
            .map(|bytes| (Arc::<[u8]>::from(bytes), p))
    }) {
        Some((bytes, property)) => {
            let mime = if property.raw_value.trim_start().starts_with("data:") {
                property
                    .raw_value
                    .trim_start()
                    .trim_start_matches("data:")
                    .split(';')
                    .next()
                    .unwrap_or("image/jpeg")
                    .to_string()
            } else {
                property
                    .param_values("TYPE")
                    .first()
                    .map(|t| format!("image/{}", t.to_ascii_lowercase()))
                    .unwrap_or_else(|| "image/jpeg".to_string())
            };
            (Some(bytes), Some(mime))
        }
        None => (None, None),
    };

    let id = card
        .text_of("UID")
        .map(|uid| uid.trim().to_string())
        .filter(|uid| !uid.is_empty())
        .unwrap_or_else(|| {
            let numbers_text: Vec<&str> = numbers.iter().map(|n| n.number.as_str()).collect();
            let mut parts = vec![display_name.as_str()];
            parts.extend(numbers_text);
            fnv1a64(&parts)
        });

    Some(Contact {
        id,
        display_name,
        family_name: family,
        given_name: given,
        numbers,
        photo_mime,
        photo,
    })
}

/// Parses `YYYYMMDDTHHMMSS[Z]` (PBAP) and ISO-8601 variants.
pub fn parse_timestamp(value: &str) -> Option<CallTimestamp> {
    let value = value.trim();
    let (value, utc) = match value.strip_suffix('Z').or_else(|| value.strip_suffix('z')) {
        Some(rest) => (rest, true),
        None => (value, false),
    };
    let digits: String = value.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() < 8 {
        return None;
    }
    let year: i32 = digits.get(0..4)?.parse().ok()?;
    let month: u32 = digits.get(4..6)?.parse().ok()?;
    let day: u32 = digits.get(6..8)?.parse().ok()?;
    let hour: u32 = digits.get(8..10).and_then(|s| s.parse().ok()).unwrap_or(0);
    let minute: u32 = digits.get(10..12).and_then(|s| s.parse().ok()).unwrap_or(0);
    let second: u32 = digits.get(12..14).and_then(|s| s.parse().ok()).unwrap_or(0);
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }
    Some(CallTimestamp {
        year,
        month,
        day,
        hour,
        minute,
        second,
        utc,
    })
}

fn parse_duration(value: &str) -> Option<u32> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    if let Ok(seconds) = value.parse::<u32>() {
        return Some(seconds);
    }
    // Tolerate HH:MM:SS.
    let parts: Vec<&str> = value.split(':').collect();
    if parts.len() == 3 {
        let h: u32 = parts[0].trim().parse().ok()?;
        let m: u32 = parts[1].trim().parse().ok()?;
        let s: u32 = parts[2].trim().parse().ok()?;
        return Some(h * 3600 + m * 60 + s);
    }
    None
}

/// Converts a call-history vCard (`ich`, `och`, `mch`, `cch`) into a record.
pub fn to_call_record(card: &VCard, folder: &str, index: usize) -> Option<CallRecord> {
    let number = card
        .all("TEL")
        .first()
        .map(|p| strip_tel_scheme(&card.text(p)).trim().to_string())
        .filter(|n| !n.is_empty());

    let datetime = card.first("X-IRMC-CALL-DATETIME");
    let timestamp = datetime.and_then(|p| parse_timestamp(&card.text(p)));
    let kind = datetime
        .and_then(|p| {
            p.param_values("TYPE")
                .iter()
                .find_map(|t| CallKind::from_pbap_type(t))
        })
        .unwrap_or(match folder {
            "ich" => CallKind::Incoming,
            "och" => CallKind::Outgoing,
            "mch" => CallKind::Missed,
            _ => CallKind::Unknown,
        });

    let name = card
        .text_of("X-IRMC-N")
        .or_else(|| card.text_of("FN"))
        .or_else(|| {
            card.first("N").map(|p| {
                // Android writes the display name into N's first component.
                let parts = split_structured(&card.text(p));
                let joined = parts
                    .iter()
                    .map(|p| unescape_text(p).trim().to_string())
                    .filter(|p| !p.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ");
                joined
            })
        })
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty());

    let duration_secs = card.text_of("DURATION").and_then(|d| parse_duration(&d));

    if number.is_none() && name.is_none() && timestamp.is_none() {
        return None;
    }

    let id = fnv1a64(&[
        folder,
        &index.to_string(),
        number.as_deref().unwrap_or(""),
        name.as_deref().unwrap_or(""),
        &timestamp
            .map(|t| t.sort_key().to_string())
            .unwrap_or_default(),
    ]);

    Some(CallRecord {
        id,
        name,
        number,
        kind,
        timestamp,
        duration_secs,
        folder: folder.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANDROID_V21: &str = "BEGIN:VCARD\r\n\
VERSION:2.1\r\n\
N:Lovelace;Ada;;;\r\n\
FN:Ada Lovelace\r\n\
TEL;CELL:+1 555 010 1234\r\n\
TEL;WORK;VOICE:555-010-9999\r\n\
EMAIL;TYPE=WORK:ada@example.org\r\n\
END:VCARD\r\n";

    #[test]
    fn parses_a_simple_android_card() {
        let cards = parse_vcards(ANDROID_V21);
        assert_eq!(cards.len(), 1);
        let contact = to_contact(&cards[0]).unwrap();
        assert_eq!(contact.display_name, "Ada Lovelace");
        assert_eq!(contact.family_name.as_deref(), Some("Lovelace"));
        assert_eq!(contact.given_name.as_deref(), Some("Ada"));
        assert_eq!(contact.numbers.len(), 2);
        assert_eq!(contact.numbers[0].number, "+1 555 010 1234");
        assert_eq!(contact.numbers[0].kinds, vec![PhoneKind::Mobile]);
        assert_eq!(
            contact.numbers[1].kinds,
            vec![PhoneKind::Work, PhoneKind::Other]
        );
        assert!(contact.photo.is_none());
    }

    #[test]
    fn parses_multiple_cards_and_ignores_noise() {
        let input = format!("junk\r\n{ANDROID_V21}\r\nBEGIN:VCARD\r\nVERSION:3.0\r\nFN:Bob\r\nTEL:123\r\nEND:VCARD\r\n");
        let cards = parse_vcards(&input);
        assert_eq!(cards.len(), 2);
        assert_eq!(to_contact(&cards[1]).unwrap().display_name, "Bob");
    }

    #[test]
    fn decodes_quoted_printable_with_soft_breaks() {
        // "Jürgen Müller" split across physical lines (vCard 2.1 style).
        let input = "BEGIN:VCARD\r\nVERSION:2.1\r\nN;CHARSET=UTF-8;ENCODING=QUOTED-PRINTABLE:M=C3=BC=\r\nller;J=C3=BCrgen;;;\r\nTEL:123\r\nEND:VCARD\r\n";
        let cards = parse_vcards(input);
        let contact = to_contact(&cards[0]).unwrap();
        assert_eq!(contact.family_name.as_deref(), Some("Müller"));
        assert_eq!(contact.given_name.as_deref(), Some("Jürgen"));
        assert_eq!(contact.display_name, "Jürgen Müller");
    }

    #[test]
    fn decodes_latin1_quoted_printable() {
        let input = "BEGIN:VCARD\r\nVERSION:2.1\r\nFN;CHARSET=ISO-8859-1;ENCODING=QUOTED-PRINTABLE:Ren=E9\r\nTEL:1\r\nEND:VCARD\r\n";
        let cards = parse_vcards(input);
        assert_eq!(to_contact(&cards[0]).unwrap().display_name, "René");
    }

    #[test]
    fn unfolds_vcard_3_lines_and_unescapes_text() {
        // The folded FN spans three physical lines: "Ada", "" and " Lovelace";
        // each continuation line starts with the fold marker (one space).
        let input = concat!(
            "BEGIN:VCARD\r\nVERSION:3.0\r\n",
            "FN:Ada\r\n \r\n  Lovelace\r\n",
            "N:Lovelace;Ada;Augusta;Countess;\r\n",
            "TEL;TYPE=WORK,VOICE;PREF=1:+15550101234\r\n",
            "NOTE:Line one\\nLine two\\, with comma\r\n",
            "END:VCARD\r\n",
        );
        let cards = parse_vcards(input);
        assert_eq!(cards[0].text_of("FN").as_deref(), Some("Ada Lovelace"));
        assert_eq!(
            cards[0].text_of("NOTE").as_deref(),
            Some("Line one\nLine two, with comma")
        );
        let contact = to_contact(&cards[0]).unwrap();
        assert_eq!(
            contact.numbers[0].kinds,
            vec![PhoneKind::Work, PhoneKind::Other]
        );
        assert!(contact.numbers[0].preferred);
    }

    #[test]
    fn parses_vcard_4_tel_uris_and_grouped_properties() {
        let input = "BEGIN:VCARD\r\nVERSION:4.0\r\nFN:Grace Hopper\r\nitem1.TEL;VALUE=uri;TYPE=\"voice,cell\";PREF=1:tel:+1-555-010-2222\r\nitem2.TEL;VALUE=uri;TYPE=work:tel:5550103333\r\nEND:VCARD\r\n";
        let cards = parse_vcards(input);
        let contact = to_contact(&cards[0]).unwrap();
        assert_eq!(contact.numbers[0].number, "+1-555-010-2222");
        assert_eq!(
            contact.numbers[0].kinds,
            vec![PhoneKind::Other, PhoneKind::Mobile]
        );
        assert!(contact.numbers[0].preferred);
        assert_eq!(contact.numbers[1].number, "5550103333");
        assert_eq!(contact.numbers[1].kinds, vec![PhoneKind::Work]);
    }

    #[test]
    fn names_fall_back_to_n_or_number() {
        let only_n = "BEGIN:VCARD\r\nVERSION:2.1\r\nN:;Ada;;;\r\nTEL:1\r\nEND:VCARD\r\n";
        assert_eq!(
            to_contact(&parse_vcards(only_n)[0]).unwrap().display_name,
            "Ada"
        );
        let only_number = "BEGIN:VCARD\r\nVERSION:2.1\r\nTEL:555\r\nEND:VCARD\r\n";
        assert_eq!(
            to_contact(&parse_vcards(only_number)[0])
                .unwrap()
                .display_name,
            "555"
        );
        let empty = "BEGIN:VCARD\r\nVERSION:2.1\r\nEND:VCARD\r\n";
        assert!(to_contact(&parse_vcards(empty)[0]).is_none());
    }

    #[test]
    fn duplicate_numbers_are_merged() {
        let input =
            "BEGIN:VCARD\r\nVERSION:2.1\r\nFN:X\r\nTEL;CELL:555\r\nTEL;WORK:555\r\nEND:VCARD\r\n";
        let contact = to_contact(&parse_vcards(input)[0]).unwrap();
        assert_eq!(contact.numbers.len(), 1);
        assert_eq!(
            contact.numbers[0].kinds,
            vec![PhoneKind::Mobile, PhoneKind::Work]
        );
    }

    #[test]
    fn base64_photos_are_decoded_and_uris_ignored() {
        // "GIF89a" in base64.
        let input = "BEGIN:VCARD\r\nVERSION:2.1\r\nFN:Pic\r\nTEL:1\r\nPHOTO;ENCODING=b;TYPE=GIF:R0lGODlh\r\nEND:VCARD\r\n";
        let contact = to_contact(&parse_vcards(input)[0]).unwrap();
        assert_eq!(contact.photo.as_deref(), Some(&b"GIF89a"[..]));
        assert_eq!(contact.photo_mime.as_deref(), Some("image/gif"));

        let data_uri = "BEGIN:VCARD\r\nVERSION:4.0\r\nFN:Pic\r\nTEL:1\r\nPHOTO:data:image/png;base64,R0lGODlh\r\nEND:VCARD\r\n";
        let contact = to_contact(&parse_vcards(data_uri)[0]).unwrap();
        assert_eq!(contact.photo.as_deref(), Some(&b"GIF89a"[..]));
        assert_eq!(contact.photo_mime.as_deref(), Some("image/png"));

        let remote = "BEGIN:VCARD\r\nVERSION:4.0\r\nFN:Pic\r\nTEL:1\r\nPHOTO:https://example.invalid/p.jpg\r\nEND:VCARD\r\n";
        let contact = to_contact(&parse_vcards(remote)[0]).unwrap();
        assert!(contact.photo.is_none(), "remote photos are never fetched");
    }

    #[test]
    fn base64_decoder_is_strict_about_garbage() {
        assert_eq!(decode_base64("aGVsbG8=").unwrap(), b"hello");
        assert_eq!(decode_base64("aGVs bG8").unwrap(), b"hello");
        assert_eq!(decode_base64("aGVsbG8").unwrap(), b"hello");
        assert_eq!(decode_base64("").unwrap(), Vec::<u8>::new());
        assert!(decode_base64("aGVs*G8=").is_none());
        assert!(decode_base64("aGVsbG8=x").is_none());
        assert!(decode_base64("a").is_none());
    }

    #[test]
    fn quoted_printable_decoder() {
        assert_eq!(decode_quoted_printable(b"a=20b"), b"a b");
        assert_eq!(decode_quoted_printable(b"=C3=BC"), "ü".as_bytes());
        assert_eq!(decode_quoted_printable(b"abc="), b"abc");
        assert_eq!(decode_quoted_printable(b"100%"), b"100%");
        assert_eq!(decode_quoted_printable(b"=zz"), b"=zz");
    }

    #[test]
    fn parses_android_call_history_entries() {
        let input = "BEGIN:VCARD\r\nVERSION:2.1\r\nN:Ada Lovelace\r\nTEL:5550101234\r\nX-IRMC-CALL-DATETIME;TYPE=INCOMING:20240812T101530\r\nDURATION:125\r\nEND:VCARD\r\n\
BEGIN:VCARD\r\nVERSION:2.1\r\nTEL:+15550109999\r\nX-IRMC-CALL-DATETIME;TYPE=MISSED:20240811T090000Z\r\nEND:VCARD\r\n\
BEGIN:VCARD\r\nVERSION:2.1\r\nN:Grace Hopper\r\nTEL:5550102222\r\nX-IRMC-CALL-DATETIME;TYPE=OUTGOING:20240810T080000\r\nDURATION:00:02:05\r\nEND:VCARD\r\n";
        let cards = parse_vcards(input);
        let incoming = to_call_record(&cards[0], "cch", 0).unwrap();
        assert_eq!(incoming.kind, CallKind::Incoming);
        assert_eq!(incoming.name.as_deref(), Some("Ada Lovelace"));
        assert_eq!(incoming.number.as_deref(), Some("5550101234"));
        assert_eq!(incoming.duration_secs, Some(125));
        let ts = incoming.timestamp.unwrap();
        assert_eq!(
            (ts.year, ts.month, ts.day, ts.hour, ts.minute),
            (2024, 8, 12, 10, 15)
        );
        assert!(!ts.utc);

        let missed = to_call_record(&cards[1], "cch", 1).unwrap();
        assert_eq!(missed.kind, CallKind::Missed);
        assert!(missed.timestamp.unwrap().utc);
        assert_eq!(missed.duration_secs, None);
        assert_eq!(missed.name, None);

        let outgoing = to_call_record(&cards[2], "cch", 2).unwrap();
        assert_eq!(outgoing.kind, CallKind::Outgoing);
        assert_eq!(outgoing.duration_secs, Some(125));

        // IDs are unique per entry.
        assert_ne!(incoming.id, missed.id);
        assert_ne!(missed.id, outgoing.id);
    }

    #[test]
    fn call_kind_falls_back_to_the_folder() {
        let input = "BEGIN:VCARD\r\nVERSION:2.1\r\nTEL:555\r\nX-IRMC-CALL-DATETIME:20240812T101530\r\nEND:VCARD\r\n";
        let card = &parse_vcards(input)[0];
        assert_eq!(
            to_call_record(card, "ich", 0).unwrap().kind,
            CallKind::Incoming
        );
        assert_eq!(
            to_call_record(card, "och", 0).unwrap().kind,
            CallKind::Outgoing
        );
        assert_eq!(
            to_call_record(card, "mch", 0).unwrap().kind,
            CallKind::Missed
        );
        assert_eq!(
            to_call_record(card, "cch", 0).unwrap().kind,
            CallKind::Unknown
        );
    }

    #[test]
    fn timestamps_reject_nonsense() {
        assert!(parse_timestamp("20240812T101530").is_some());
        assert!(parse_timestamp("2024-08-12T10:15:30Z").is_some());
        assert!(parse_timestamp("20240812").is_some());
        assert!(parse_timestamp("20241301T000000").is_none());
        assert!(parse_timestamp("not a date").is_none());
        assert!(parse_timestamp("").is_none());
    }

    #[test]
    fn malformed_lines_do_not_abort_parsing() {
        let input = "BEGIN:VCARD\r\nVERSION:2.1\r\nthis line has no colon\r\nFN:Ok\r\nTEL:1\r\nEND:VCARD\r\n";
        let cards = parse_vcards(input);
        assert_eq!(cards.len(), 1);
        assert_eq!(to_contact(&cards[0]).unwrap().display_name, "Ok");
    }
}
