//! Centralized zvariant value-parsing helpers.
//!
//! All dynamic D-Bus payload decoding goes through this module so any zvariant
//! API drift only has to be fixed in one place.

use serde::Serialize;
use std::collections::HashMap;
use zbus::zvariant::{OwnedValue, Type, Value};

/// Turn a `Value` that contains an `a{sv}` into a plain owned map.
///
/// Real PipeWire types the `props` property as `v` (a variant holding the
/// dict), so nested variants (`Value::Value`) are unwrapped first.
pub fn variant_props(v: &Value) -> HashMap<String, OwnedValue> {
    let mut out = HashMap::new();
    let mut cur = v;
    while let Value::Value(inner) = cur {
        cur = inner;
    }
    if let Value::Dict(d) = cur {
        for (k, val) in d.iter() {
            let Some(key) = str_from(k) else { continue };
            // Dict entries in a{sv} are themselves variants.
            let mut v = val;
            while let Value::Value(inner) = v {
                v = inner;
            }
            if let Ok(owned) = OwnedValue::try_from(v) {
                out.insert(key, owned);
            }
        }
    }
    out
}

/// Copy any plain (fd-free) value into an owned variant. Unlike `Clone` on
/// `Value` (which does not exist), this round-trips through serialization.
pub fn owned_variant<T: Serialize + Type>(v: &T) -> OwnedValue {
    use zbus::zvariant::serialized::Context;
    let ctxt = Context::new_dbus(zbus::zvariant::Endian::Little, 0);
    let data = zbus::zvariant::to_bytes(ctxt, &zbus::zvariant::SerializeValue(v))
        .expect("plain values never fail to serialize");
    data.deserialize::<OwnedValue>().expect("owned value").0
}

/// String content of an owned variant (OwnedValue is not `Clone`).
pub fn owned_as_string(v: &OwnedValue) -> Option<String> {
    match Value::try_from(v) {
        Ok(val) => as_string(&val),
        Err(_) => None,
    }
}

fn str_from(v: &Value) -> Option<String> {
    match v {
        Value::Str(s) => Some(s.as_str().to_string()),
        _ => None,
    }
}

pub fn as_string(v: &Value) -> Option<String> {
    match v {
        Value::Str(s) => Some(s.as_str().to_string()),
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
        .and_then(|seg| seg.strip_prefix("dev_"))
        .map(normalize_mac)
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
