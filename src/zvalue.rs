//! Centralized zvariant value-parsing helpers.
//!
//! All dynamic D-Bus payload decoding goes through this module so any zvariant
//! API drift only has to be fixed in one place.

use std::collections::HashMap;
use zbus::zvariant::Value;

/// Turn a `Value` that contains an `a{sv}` into a plain map.
pub fn variant_props(v: &Value) -> HashMap<String, Value> {
    match v {
        Value::Dict(d) => {
            let mut out = HashMap::new();
            for kv in d.iter() {
                let (k, val) = match kv {
                    Ok(pair) => pair,
                    Err(_) => continue,
                };
                if let Ok(key) = <String as TryFrom<Value>>::try_from(k) {
                    out.insert(key, val);
                }
            }
            out
        }
        _ => HashMap::new(),
    }
}

pub fn as_string(v: &Value) -> Option<String> {
    match v {
        Value::Str(s) => Some(s.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

pub fn as_bool(v: &Value) -> Option<bool> {
    match v {
        Value::Bool(b) => Some(*b),
        _ => None,
    }
}

pub fn as_u32(v: &Value) -> Option<u32> {
    match v {
        Value::U32(u) => Some(*u),
        Value::I32(i) if *i >= 0 => Some(*i as u32),
        Value::U16(u) => Some(*u as u32),
        _ => None,
    }
}

/// Normalize a Bluetooth MAC: `40:9F:38:AA:BB:CC` / `40_9F_38_AA_BB_CC` → `409f38aabbcc`.
pub fn normalize_mac(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_hexdigit())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// Extract the MAC from a BlueZ device object path
/// (`/org/bluez/hci0/dev_40_9F_38_AA_BB_CC`).
pub fn mac_from_bluez_path(path: &str) -> Option<String> {
    path.rsplit('/')
        .next()
        .filter(|seg| seg.starts_with("dev_"))
        .map(|seg| normalize_mac(seg))
}

/// True for the BlueZ Hands-Free/Headset service UUIDs a phone (AG) advertises.
pub fn uuid_is_hfp(uuid: &str) -> bool {
    let u = uuid.to_ascii_lowercase();
    u.starts_with("0000111e-") || u.starts_with("0000111f-") || u.starts_with("00001108-")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_macs() {
        assert_eq!(normalize_mac("40:9F:38:AA:BB:CC"), "409f38aabbcc");
        assert_eq!(normalize_mac("40_9f_38_aa_bb_cc"), "409f38aabbcc");
        assert_eq!(normalize_mac("409F38AABBCC"), "409f38aabbcc");
    }

    #[test]
    fn parses_bluez_device_path() {
        assert_eq!(
            mac_from_bluez_path("/org/bluez/hci0/dev_40_9F_38_AA_BB_CC"),
            Some("409f38aabbcc".to_string())
        );
        assert_eq!(mac_from_bluez_path("/org/bluez/hci0"), None);
    }

    #[test]
    fn detects_hfp_uuids() {
        assert!(uuid_is_hfp("0000111e-0000-1000-8000-00805f9b34fb"));
        assert!(uuid_is_hfp("0000111f-0000-1000-8000-00805f9b34fb"));
        assert!(uuid_is_hfp("00001108-0000-1000-8000-00805f9b34fb"));
        assert!(!uuid_is_hfp("0000110b-0000-1000-8000-00805f9b34fb")); // A2DP sink
        assert!(!uuid_is_hfp("0000110c-0000-1000-8000-00805f9b34fb")); // A2DP source
    }
}
