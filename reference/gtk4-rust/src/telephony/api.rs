//! Wire-level description of PipeWire's Bluetooth telephony service.
//!
//! Names and signatures mirror PipeWire ≥ 1.4 (`telephony.c`):
//!
//! | Object   | Interface                                     |
//! |----------|-----------------------------------------------|
//! | manager  | `org.freedesktop.DBus.ObjectManager`          |
//! | gateway  | `org.pipewire.Telephony.AudioGateway1`        |
//! | gateway  | `org.pipewire.Telephony.AudioGatewayTransport1` |
//! | call     | `org.pipewire.Telephony.Call1`                |
//!
//! Call objects are announced on the *gateway's* ObjectManager; gateways on
//! the manager's. Property changes use the standard
//! `org.freedesktop.DBus.Properties.PropertiesChanged` signal.

use crate::core::model::{normalize_address, CallInfo, CallState, GatewayInfo, TransportState};
use crate::core::time::Timestamp;

pub const SERVICE: &str = "org.pipewire.Telephony";
pub const MANAGER_PATH: &str = "/org/pipewire/Telephony";
pub const IFACE_OBJECT_MANAGER: &str = "org.freedesktop.DBus.ObjectManager";
pub const IFACE_PROPERTIES: &str = "org.freedesktop.DBus.Properties";
pub const IFACE_AUDIO_GATEWAY: &str = "org.pipewire.Telephony.AudioGateway1";
pub const IFACE_AUDIO_GATEWAY_TRANSPORT: &str = "org.pipewire.Telephony.AudioGatewayTransport1";
pub const IFACE_CALL: &str = "org.pipewire.Telephony.Call1";

pub const ERROR_PREFIX: &str = "org.pipewire.Telephony.Error.";

pub use crate::bus::{
    apply_changes, bool_prop, prop_maps_equal, str_prop, u8_prop, IfaceMap, ManagedObjects, PropMap,
};

/// Builds a gateway model from an object's interfaces, if it is a gateway.
pub fn gateway_from(path: &str, ifaces: &IfaceMap) -> Option<GatewayInfo> {
    let ag = ifaces.get(IFACE_AUDIO_GATEWAY)?;
    let address = str_prop(ag, "Address")?;
    let transport = ifaces.get(IFACE_AUDIO_GATEWAY_TRANSPORT);
    Some(GatewayInfo {
        path: path.to_string(),
        address: normalize_address(&address),
        transport_state: transport
            .and_then(|t| str_prop(t, "State"))
            .map(|s| TransportState::from_dbus(&s))
            .unwrap_or_default(),
        codec: transport.and_then(|t| u8_prop(t, "Codec")),
        reject_sco: transport
            .and_then(|t| bool_prop(t, "RejectSCO"))
            .unwrap_or(false),
        has_transport_interface: transport.is_some(),
        speaker_volume: u8_prop(ag, "SpeakerVolume").unwrap_or(0),
        microphone_volume: u8_prop(ag, "MicrophoneVolume").unwrap_or(0),
    })
}

/// Builds a call model from an object's interfaces, if it is a call.
pub fn call_from(path: &str, gateway: &str, ifaces: &IfaceMap, now: Timestamp) -> Option<CallInfo> {
    let call = ifaces.get(IFACE_CALL)?;
    let state = CallState::from_dbus(&str_prop(call, "State")?)?;
    Some(CallInfo {
        path: path.to_string(),
        gateway: gateway.to_string(),
        state,
        line_identification: str_prop(call, "LineIdentification"),
        name: str_prop(call, "Name"),
        incoming_line: str_prop(call, "IncomingLine"),
        multiparty: bool_prop(call, "Multiparty").unwrap_or(false),
        first_seen: now,
        active_since: None,
    })
}

/// Turns the D-Bus error name of a failed call-control method into a sentence
/// a user can act on.
pub fn friendly_error(op: &str, error_name: Option<&str>) -> String {
    let short = error_name.unwrap_or("").rsplit('.').next().unwrap_or("");
    match short {
        "InvalidState" => format!("The phone is not in a state that allows {op}."),
        "NotSupported" => format!("The phone does not support {op}."),
        "InvalidFormat" | "InvalidArgs" | "InvalidArguments" => {
            format!("The phone rejected the request to {op}.")
        }
        "CME" => "The phone or network rejected the request (CME error).".to_string(),
        "ServiceUnknown" | "NameHasNoOwner" | "Disconnected" => {
            "PipeWire's telephony service is no longer available.".to_string()
        }
        "Timeout" | "NoReply" => format!("The phone did not respond to the request to {op}."),
        _ => format!("The phone did not accept the request to {op}."),
    }
}

/// The D-Bus error name carried by a zbus error, if any.
pub fn error_name(err: &zbus::Error) -> Option<String> {
    use zbus::DBusError;
    match err {
        zbus::Error::MethodError(name, _, _) => Some(name.as_str().to_string()),
        zbus::Error::FDO(inner) => Some(inner.name().to_string()),
        _ => None,
    }
}

/// The D-Bus error name carried by an `org.freedesktop.DBus` error.
pub fn fdo_error_name(err: &zbus::fdo::Error) -> String {
    use zbus::DBusError;
    err.name().to_string()
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::bus::values_equal;
    use zbus::zvariant::{OwnedValue, Value};

    fn owned(value: Value<'_>) -> OwnedValue {
        value.try_into().unwrap()
    }

    #[test]
    fn gateway_is_parsed_with_transport_properties() {
        let mut ag: PropMap = HashMap::new();
        ag.insert("Address".into(), owned(Value::from("aa:bb:cc:dd:ee:ff")));
        ag.insert("SpeakerVolume".into(), owned(Value::from(12u8)));
        ag.insert("MicrophoneVolume".into(), owned(Value::from(7u8)));
        let mut transport: PropMap = HashMap::new();
        transport.insert("State".into(), owned(Value::from("active")));
        transport.insert("Codec".into(), owned(Value::from(2u8)));
        transport.insert("RejectSCO".into(), owned(Value::from(true)));

        let mut ifaces = IfaceMap::new();
        ifaces.insert(IFACE_AUDIO_GATEWAY.into(), ag);
        ifaces.insert(IFACE_AUDIO_GATEWAY_TRANSPORT.into(), transport);

        let gw = gateway_from("/org/pipewire/Telephony/ag0", &ifaces).unwrap();
        assert_eq!(gw.address, "AA:BB:CC:DD:EE:FF");
        assert_eq!(gw.transport_state, TransportState::Active);
        assert_eq!(gw.codec, Some(2));
        assert!(gw.reject_sco);
        assert!(gw.has_transport_interface);
        assert_eq!(gw.speaker_volume, 12);
        assert_eq!(gw.microphone_volume, 7);
    }

    #[test]
    fn gateway_without_transport_interface_is_flagged() {
        let mut ag: PropMap = HashMap::new();
        ag.insert("Address".into(), owned(Value::from("AA:BB:CC:DD:EE:FF")));
        let mut ifaces = IfaceMap::new();
        ifaces.insert(IFACE_AUDIO_GATEWAY.into(), ag);
        let gw = gateway_from("/ag0", &ifaces).unwrap();
        assert!(!gw.has_transport_interface);
        assert_eq!(gw.transport_state, TransportState::Unknown);
        assert!(!gw.reject_sco);
    }

    #[test]
    fn non_gateway_and_unknown_call_states_are_rejected() {
        assert!(gateway_from("/ag0", &IfaceMap::new()).is_none());

        let mut call: PropMap = HashMap::new();
        call.insert("State".into(), owned(Value::from("confused")));
        let mut ifaces = IfaceMap::new();
        ifaces.insert(IFACE_CALL.into(), call);
        assert!(call_from("/c0", "/ag0", &ifaces, Timestamp::ZERO).is_none());
    }

    #[test]
    fn call_properties_are_mapped() {
        let mut call: PropMap = HashMap::new();
        call.insert("State".into(), owned(Value::from("incoming")));
        call.insert(
            "LineIdentification".into(),
            owned(Value::from("+15550101234")),
        );
        call.insert("Name".into(), owned(Value::from("Ada")));
        call.insert("IncomingLine".into(), owned(Value::from("+15550000")));
        call.insert("Multiparty".into(), owned(Value::from(false)));
        let mut ifaces = IfaceMap::new();
        ifaces.insert(IFACE_CALL.into(), call);
        let info = call_from("/c0", "/ag0", &ifaces, Timestamp::from_millis(5)).unwrap();
        assert_eq!(info.state, CallState::Incoming);
        assert_eq!(info.line_identification.as_deref(), Some("+15550101234"));
        assert_eq!(info.name.as_deref(), Some("Ada"));
        assert_eq!(info.incoming_line.as_deref(), Some("+15550000"));
        assert!(!info.multiparty);
        assert_eq!(info.first_seen, Timestamp::from_millis(5));
    }

    #[test]
    fn property_changes_report_new_and_invalidated_keys() {
        let mut target: PropMap = HashMap::new();
        target.insert("State".into(), owned(Value::from("idle")));
        target.insert("Codec".into(), owned(Value::from(1u8)));

        let mut changed: PropMap = HashMap::new();
        changed.insert("State".into(), owned(Value::from("active")));
        assert!(apply_changes(&mut target, changed, &[]));
        assert_eq!(str_prop(&target, "State").as_deref(), Some("active"));

        // Re-sending the same value is not a change.
        let mut same: PropMap = HashMap::new();
        same.insert("State".into(), owned(Value::from("active")));
        assert!(!apply_changes(&mut target, same, &[]));
        assert!(prop_maps_equal(&target, &target.clone()));

        assert!(apply_changes(
            &mut target,
            PropMap::new(),
            &["Codec".into()]
        ));
        assert!(!target.contains_key("Codec"));
        assert!(!apply_changes(
            &mut target,
            PropMap::new(),
            &["Missing".into()]
        ));
    }

    #[test]
    fn logically_equal_values_compare_equal() {
        use zbus::zvariant::{Array, Signature, Str};
        // A string array typed `av` with wrapped elements equals the same
        // array typed `as`, and borrowed equals owned.
        let wrapped = Value::Array(Array::from(vec![
            Value::Value(Box::new(Value::from("a"))),
            Value::Value(Box::new(Value::from("b"))),
        ]));
        let plain = Value::Array(Array::from(vec!["a".to_string(), "b".to_string()]));
        assert!(values_equal(&wrapped, &plain));
        assert!(values_equal(
            &Value::Str(Str::from("x")),
            &Value::from("x".to_string())
        ));
        assert!(!values_equal(&Value::from("x"), &Value::from("y")));
        assert!(!values_equal(
            &plain,
            &Value::Array(Array::from(vec!["a".to_string()]))
        ));
        let _ = Signature::Str;

        let mut a: PropMap = HashMap::new();
        a.insert("UUIDs".into(), owned(wrapped));
        let mut b: PropMap = HashMap::new();
        b.insert("UUIDs".into(), owned(plain));
        assert!(prop_maps_equal(&a, &b));
        b.insert("Extra".into(), owned(Value::from(1u8)));
        assert!(!prop_maps_equal(&a, &b));
    }

    #[test]
    fn errors_become_actionable_sentences() {
        assert!(friendly_error(
            "answering the call",
            Some("org.pipewire.Telephony.Error.InvalidState")
        )
        .contains("not in a state"));
        assert!(friendly_error(
            "hanging up",
            Some("org.freedesktop.DBus.Error.ServiceUnknown")
        )
        .contains("no longer available"));
        assert!(friendly_error("dialling", None).contains("did not accept"));
        assert!(friendly_error(
            "sending tones",
            Some("org.pipewire.Telephony.Error.NotSupported")
        )
        .contains("does not support"));

        let err = zbus::Error::MethodError(
            "org.pipewire.Telephony.Error.CME".try_into().unwrap(),
            Some("30".into()),
            zbus::Message::method_call("/x", "Ping")
                .unwrap()
                .build(&())
                .unwrap(),
        );
        assert_eq!(
            error_name(&err).as_deref(),
            Some("org.pipewire.Telephony.Error.CME")
        );
        assert!(friendly_error("dialling", error_name(&err).as_deref()).contains("CME"));
    }
}
