//! Telephone number normalisation, matching and validation.

/// Characters accepted by PipeWire's `Dial(number)` (mirrors the backend's
/// own sanity check): digits, `+`, `*`, `#`, `,` (pause) and `A`–`D`.
pub const DIAL_MAX_LEN: usize = 80;

/// Characters accepted by PipeWire's `SendTones(tones)`.
pub fn is_dtmf_char(c: char) -> bool {
    c.is_ascii_digit() || matches!(c, '*' | '#') || matches!(c, 'A'..='D')
}

/// True when `number` can be handed to `Dial()` unchanged.
pub fn is_valid_dial_number(number: &str) -> bool {
    let len = number.chars().count();
    if len == 0 || len > DIAL_MAX_LEN {
        return false;
    }
    number
        .chars()
        .all(|c| c.is_ascii_digit() || matches!(c, '+' | '*' | '#' | ',') || matches!(c, 'A'..='D'))
}

/// True when `tones` can be handed to `SendTones()` unchanged.
pub fn is_valid_tones(tones: &str) -> bool {
    !tones.is_empty() && tones.chars().all(is_dtmf_char)
}

/// True when `c` may be typed into the dialer field.
pub fn is_dialable_char(c: char) -> bool {
    c.is_ascii_digit() || matches!(c, '+' | '*' | '#' | ',') || matches!(c, 'A'..='D')
}

/// Reduces a number to its dialable digits for comparison purposes.
///
/// `+`, spaces, dashes, parentheses and dots are dropped. `00` international
/// prefixes are treated like `+`. Numbers containing DTMF letters never match
/// anything (they are service codes, not subscriber numbers).
pub fn normalize_for_match(raw: &str) -> Option<String> {
    let mut digits = String::with_capacity(raw.len());
    for c in raw.chars() {
        if c.is_ascii_digit() {
            digits.push(c);
        } else if !matches!(c, '+' | ' ' | '-' | '(' | ')' | '.' | '\u{00a0}' | '/') {
            return None;
        }
    }
    if digits.is_empty() {
        return None;
    }
    if let Some(rest) = digits.strip_prefix("00") {
        if rest.len() >= 7 {
            return Some(rest.to_string());
        }
    }
    Some(digits)
}

/// Shortest digit suffix that is considered a reliable match between two
/// numbers that differ only by country/trunk prefix.
pub const MIN_SUFFIX_MATCH: usize = 7;

/// Decides whether two numbers plausibly identify the same subscriber.
///
/// Exact matches always succeed. Otherwise the shorter number (at least
/// [`MIN_SUFFIX_MATCH`] digits) must be a suffix of the longer one, which
/// covers `+1 555 010 1234` vs `5550101234` and `0044…` vs `+44…`.
pub fn numbers_match(a: &str, b: &str) -> bool {
    let (Some(a), Some(b)) = (normalize_for_match(a), normalize_for_match(b)) else {
        return false;
    };
    if a == b {
        return true;
    }
    let (short, long) = if a.len() <= b.len() {
        (&a, &b)
    } else {
        (&b, &a)
    };
    if short.len() < MIN_SUFFIX_MATCH {
        return false;
    }
    long.ends_with(short.as_str())
}

/// Compares a typed dialer fragment against a stored number.
///
/// The stored number matches when it contains the fragment's digits, or when
/// the fragment is the stored number plus a country/trunk prefix the contact
/// does not carry (`+1 555 010 1234` typed, `5550101234` stored).
pub fn number_contains_fragment(number: &str, fragment: &str) -> bool {
    let Some(number) = normalize_for_match(number) else {
        return false;
    };
    let trimmed = fragment.trim_start();
    let international = trimmed.starts_with('+') || trimmed.starts_with("00");
    // "00" is the dialling prefix of "+", not part of the country code.
    let trimmed = trimmed.strip_prefix("00").unwrap_or(trimmed);
    let fragment: String = trimmed.chars().filter(|c| c.is_ascii_digit()).collect();
    if fragment.is_empty() {
        return false;
    }
    if number.contains(&fragment) {
        return true;
    }
    if number.len() >= MIN_SUFFIX_MATCH && fragment.ends_with(&number) {
        return true;
    }
    // An explicitly international fragment ("+1 555", "0044 20 …") may start
    // with a country code (up to three digits) that the stored number does
    // not carry; the rest must then be a prefix of the stored number.
    // Plain digit fragments are never stretched this way, so "4555" does not
    // match "5550101234".
    if international {
        let max_prefix = fragment.len().min(number.len());
        for len in (3..=max_prefix).rev() {
            if fragment.len() - len <= 3 && fragment.ends_with(&number[..len]) {
                return true;
            }
        }
    }
    false
}

/// Strips the `tel:` URI scheme used by vCard 4.0.
pub fn strip_tel_scheme(value: &str) -> &str {
    let trimmed = value.trim();
    if trimmed.len() > 4 && trimmed[..4].eq_ignore_ascii_case("tel:") {
        &trimmed[4..]
    } else {
        trimmed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dial_validation_matches_pipewire_rules() {
        assert!(is_valid_dial_number("+15550101234"));
        assert!(is_valid_dial_number("123,456#*ABCD"));
        assert!(!is_valid_dial_number(""));
        assert!(!is_valid_dial_number("123 456"));
        assert!(!is_valid_dial_number("123;456"));
        assert!(!is_valid_dial_number("abc"));
        assert!(!is_valid_dial_number(&"1".repeat(DIAL_MAX_LEN + 1)));
        assert!(is_valid_dial_number(&"1".repeat(DIAL_MAX_LEN)));
    }

    #[test]
    fn tone_validation_rejects_dial_only_characters() {
        assert!(is_valid_tones("1234567890*#ABCD"));
        assert!(!is_valid_tones(""));
        assert!(!is_valid_tones("+1"));
        assert!(!is_valid_tones("1,2"));
        assert!(!is_valid_tones("1 2"));
        assert!(is_dtmf_char('#'));
        assert!(!is_dtmf_char('a'));
    }

    #[test]
    fn normalisation_keeps_digits_and_drops_formatting() {
        assert_eq!(
            normalize_for_match("+1 (555) 010-1234").as_deref(),
            Some("15550101234")
        );
        assert_eq!(
            normalize_for_match("0044 20 7946 0000").as_deref(),
            Some("442079460000")
        );
        assert_eq!(normalize_for_match("").as_deref(), None);
        assert_eq!(normalize_for_match("+").as_deref(), None);
        assert_eq!(normalize_for_match("12AB").as_deref(), None);
    }

    #[test]
    fn matching_handles_country_codes_and_short_numbers() {
        assert!(numbers_match("+1 555 010 1234", "5550101234"));
        assert!(numbers_match("00442079460000", "+44 20 7946 0000"));
        assert!(numbers_match("5550101234", "5550101234"));
        // Different numbers with a common suffix must not match.
        assert!(!numbers_match("+1 555 010 1234", "+1 555 010 9999"));
        // Too short to match on suffix.
        assert!(!numbers_match("12345", "55512345"));
        assert!(numbers_match("12345", "12345"));
        assert!(!numbers_match("12345", ""));
        assert!(!numbers_match("12A", "123"));
    }

    #[test]
    fn fragment_search_is_digit_based() {
        assert!(number_contains_fragment("+1 555 010 1234", "010"));
        assert!(number_contains_fragment("+1 555 010 1234", "555 010"));
        assert!(!number_contains_fragment("+1 555 010 1234", "999"));
        assert!(!number_contains_fragment("+1 555 010 1234", ""));
        assert!(!number_contains_fragment("12A", "12"));
        // The typed fragment may carry a country code the contact lacks.
        assert!(number_contains_fragment("5550101234", "+1 555 010 1234"));
        assert!(number_contains_fragment("5550101234", "+1 555"));
        assert!(number_contains_fragment("5550101234", "0044 555"));
        assert!(!number_contains_fragment("123", "9123"));
        assert!(!number_contains_fragment("5550101234", "12345"));
        assert!(!number_contains_fragment("5550101234", "4555"));
    }

    #[test]
    fn tel_uris_are_stripped() {
        assert_eq!(strip_tel_scheme("tel:+15550101234"), "+15550101234");
        assert_eq!(strip_tel_scheme("TEL:123"), "123");
        assert_eq!(strip_tel_scheme("+1555"), "+1555");
    }
}
