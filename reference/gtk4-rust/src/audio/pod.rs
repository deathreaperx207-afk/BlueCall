//! Minimal SPA pod handling for node `Props` (volume and mute) and for the
//! `Profile` of a Bluetooth card.
//!
//! Only the properties BlueCall reads or changes are supported. The byte
//! layout follows `spa_pod`, `spa_pod_object` and `spa_pod_prop` from SPA's
//! headers.

use pipewire::spa::pod::Pod;
use pipewire::spa::sys::{
    SPA_PARAM_EnumProfile, SPA_PARAM_PROFILE_index, SPA_PARAM_PROFILE_name, SPA_PARAM_PROFILE_save,
    SPA_PARAM_Profile, SPA_PARAM_Props, SPA_PROP_mute, SPA_PROP_volume, SPA_TYPE_Bool,
    SPA_TYPE_Float, SPA_TYPE_Int, SPA_TYPE_OBJECT_ParamProfile, SPA_TYPE_OBJECT_Props,
    SPA_TYPE_Object, SPA_TYPE_String,
};

const POD_HEADER: usize = 8;
const PROP_HEADER: usize = 8;

fn align8(value: usize) -> usize {
    value.div_ceil(8) * 8
}

/// A pod stored in 8-byte aligned memory, as SPA requires.
pub struct AlignedPod {
    words: Vec<u64>,
    len: usize,
}

impl AlignedPod {
    pub fn bytes(&self) -> &[u8] {
        // SAFETY: `words` is a live `u64` buffer of at least `len` bytes; the
        // byte view is only read.
        unsafe { std::slice::from_raw_parts(self.words.as_ptr().cast::<u8>(), self.len) }
    }

    pub fn as_pod(&self) -> Option<&Pod> {
        Pod::from_bytes(self.bytes())
    }
}

/// Volume and mute as reported by a node.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NodeAudio {
    pub volume: Option<f32>,
    pub mute: Option<bool>,
}

fn push_u32(bytes: &mut Vec<u8>, value: u32) {
    bytes.extend_from_slice(&value.to_ne_bytes());
}

fn push_prop(bytes: &mut Vec<u8>, key: u32, value_type: u32, body: &[u8]) {
    push_u32(bytes, key);
    push_u32(bytes, 0); // flags
    push_u32(bytes, body.len() as u32);
    push_u32(bytes, value_type);
    bytes.extend_from_slice(body);
    while !bytes.len().is_multiple_of(8) {
        bytes.push(0);
    }
}

/// Builds a `Props` object pod carrying `volume` and `mute`.
///
/// This mirrors what WirePlumber's `wp_node_set_mute()` sends: the node's
/// current volume together with the new mute state, so nothing else is reset.
pub fn build_props(volume: f32, mute: bool) -> AlignedPod {
    let mut bytes: Vec<u8> = Vec::with_capacity(64);
    push_u32(&mut bytes, 0); // size, patched below
                             // An object pod is typed `Object` in its header; the specific object type
                             // (`Props`) and the param id live in the body.
    push_u32(&mut bytes, SPA_TYPE_Object);
    push_u32(&mut bytes, SPA_TYPE_OBJECT_Props); // object body: type
    push_u32(&mut bytes, SPA_PARAM_Props); // object body: id
    push_prop(
        &mut bytes,
        SPA_PROP_volume,
        SPA_TYPE_Float,
        &volume.to_ne_bytes(),
    );
    push_prop(
        &mut bytes,
        SPA_PROP_mute,
        SPA_TYPE_Bool,
        &(mute as i32).to_ne_bytes(),
    );
    finish(bytes)
}

/// Patches the pod size into the header and moves the bytes into aligned
/// storage.
fn finish(mut bytes: Vec<u8>) -> AlignedPod {
    let size = (bytes.len() - POD_HEADER) as u32;
    bytes[..4].copy_from_slice(&size.to_ne_bytes());

    let mut words = vec![0u64; bytes.len() / 8];
    // SAFETY: the byte view of `words` is exactly as long as `bytes` (a
    // multiple of 8) and is only written to.
    let storage =
        unsafe { std::slice::from_raw_parts_mut(words.as_mut_ptr().cast::<u8>(), bytes.len()) };
    storage.copy_from_slice(&bytes);
    AlignedPod {
        words,
        len: bytes.len(),
    }
}

fn read_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    let raw = bytes.get(offset..offset + 4)?;
    Some(u32::from_ne_bytes(raw.try_into().ok()?))
}

/// Reads `volume` and `mute` from a `Props` object pod.
///
/// Unknown properties are skipped by their declared size, so the function
/// tolerates any additional properties a node reports.
pub fn parse_props(bytes: &[u8]) -> Option<NodeAudio> {
    // Header: `Object`; body: type `Props`, id `Props`.
    if read_u32(bytes, 4)? != SPA_TYPE_Object
        || read_u32(bytes, 8)? != SPA_TYPE_OBJECT_Props
        || read_u32(bytes, 12)? != SPA_PARAM_Props
    {
        return None;
    }
    let mut audio = NodeAudio::default();
    let mut offset = POD_HEADER + 8; // header + object body
    while offset + PROP_HEADER + POD_HEADER <= bytes.len() {
        let key = read_u32(bytes, offset)?;
        let size = read_u32(bytes, offset + PROP_HEADER)? as usize;
        let value_type = read_u32(bytes, offset + PROP_HEADER + 4)?;
        let body = offset + PROP_HEADER + POD_HEADER;
        if size == 4 {
            let raw: [u8; 4] = bytes.get(body..body + 4)?.try_into().ok()?;
            if key == SPA_PROP_volume && value_type == SPA_TYPE_Float {
                audio.volume = Some(f32::from_ne_bytes(raw));
            } else if key == SPA_PROP_mute && value_type == SPA_TYPE_Bool {
                audio.mute = Some(i32::from_ne_bytes(raw) != 0);
            }
        }
        let value_len = align8(POD_HEADER + size);
        offset += PROP_HEADER + value_len;
    }
    Some(audio)
}

/// A card profile, as listed by a device's `EnumProfile` or reported as its
/// active `Profile`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardProfile {
    pub index: u32,
    pub name: Option<String>,
}

/// Builds the `Profile` object pod that selects the profile with `index`.
///
/// `save` is always false: the change is a momentary one and the session
/// manager must not remember it as the user's choice for the card.
pub fn build_profile(index: u32) -> AlignedPod {
    let mut bytes: Vec<u8> = Vec::with_capacity(56);
    push_u32(&mut bytes, 0); // size, patched by `finish`
    push_u32(&mut bytes, SPA_TYPE_Object);
    push_u32(&mut bytes, SPA_TYPE_OBJECT_ParamProfile); // object body: type
    push_u32(&mut bytes, SPA_PARAM_Profile); // object body: id
    push_prop(
        &mut bytes,
        SPA_PARAM_PROFILE_index,
        SPA_TYPE_Int,
        &(index as i32).to_ne_bytes(),
    );
    push_prop(
        &mut bytes,
        SPA_PARAM_PROFILE_save,
        SPA_TYPE_Bool,
        &0i32.to_ne_bytes(),
    );
    finish(bytes)
}

/// Reads `index` and `name` from an `EnumProfile` or `Profile` object pod.
///
/// Everything else a profile carries (description, priority, classes, …) is
/// skipped by its declared size.
pub fn parse_profile(bytes: &[u8]) -> Option<CardProfile> {
    if read_u32(bytes, 4)? != SPA_TYPE_Object
        || read_u32(bytes, 8)? != SPA_TYPE_OBJECT_ParamProfile
        || ![SPA_PARAM_EnumProfile, SPA_PARAM_Profile].contains(&read_u32(bytes, 12)?)
    {
        return None;
    }
    let mut index = None;
    let mut name = None;
    let mut offset = POD_HEADER + 8; // header + object body
    while offset + PROP_HEADER + POD_HEADER <= bytes.len() {
        let key = read_u32(bytes, offset)?;
        let size = read_u32(bytes, offset + PROP_HEADER)? as usize;
        let value_type = read_u32(bytes, offset + PROP_HEADER + 4)?;
        let body = offset + PROP_HEADER + POD_HEADER;
        if key == SPA_PARAM_PROFILE_index && value_type == SPA_TYPE_Int && size == 4 {
            let raw: [u8; 4] = bytes.get(body..body + 4)?.try_into().ok()?;
            index = u32::try_from(i32::from_ne_bytes(raw)).ok();
        } else if key == SPA_PARAM_PROFILE_name && value_type == SPA_TYPE_String {
            // A string pod holds the text followed by a NUL terminator.
            let raw = bytes.get(body..body + size)?;
            let text = raw.split(|byte| *byte == 0).next().unwrap_or(raw);
            name = std::str::from_utf8(text).ok().map(str::to_string);
        }
        let value_len = align8(POD_HEADER + size);
        offset += PROP_HEADER + value_len;
    }
    Some(CardProfile {
        index: index?,
        name,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn props_round_trip() {
        let pod = build_props(0.75, true);
        assert_eq!(pod.bytes().len() % 8, 0);
        assert_eq!(pod.bytes().as_ptr() as usize % 8, 0, "pods must be aligned");
        let parsed = parse_props(pod.bytes()).unwrap();
        assert_eq!(parsed.volume, Some(0.75));
        assert_eq!(parsed.mute, Some(true));
        assert!(pod.as_pod().is_some());

        let pod = build_props(1.0, false);
        let parsed = parse_props(pod.bytes()).unwrap();
        assert_eq!(parsed.volume, Some(1.0));
        assert_eq!(parsed.mute, Some(false));
    }

    #[test]
    fn layout_matches_the_spa_structures() {
        let pod = build_props(1.0, false);
        let b = pod.bytes();
        // pod header: size covers everything after the header
        assert_eq!(read_u32(b, 0).unwrap() as usize, b.len() - POD_HEADER);
        assert_eq!(read_u32(b, 4).unwrap(), SPA_TYPE_Object);
        // object body
        assert_eq!(read_u32(b, 8).unwrap(), SPA_TYPE_OBJECT_Props);
        assert_eq!(read_u32(b, 12).unwrap(), SPA_PARAM_Props);
        // first property: volume (float, 4 bytes)
        assert_eq!(read_u32(b, 16).unwrap(), SPA_PROP_volume);
        assert_eq!(read_u32(b, 20).unwrap(), 0);
        assert_eq!(read_u32(b, 24).unwrap(), 4);
        assert_eq!(read_u32(b, 28).unwrap(), SPA_TYPE_Float);
        // second property starts after 8 + 16 bytes
        assert_eq!(read_u32(b, 40).unwrap(), SPA_PROP_mute);
        assert_eq!(read_u32(b, 48).unwrap(), 4);
        assert_eq!(read_u32(b, 52).unwrap(), SPA_TYPE_Bool);
    }

    #[test]
    fn unknown_properties_are_skipped() {
        let mut bytes: Vec<u8> = Vec::new();
        push_u32(&mut bytes, 0);
        push_u32(&mut bytes, SPA_TYPE_Object);
        push_u32(&mut bytes, SPA_TYPE_OBJECT_Props);
        push_u32(&mut bytes, SPA_PARAM_Props);
        // A channelVolumes-like property with a 16-byte array body.
        push_prop(&mut bytes, 65544, 9, &[1u8; 16]);
        push_prop(
            &mut bytes,
            SPA_PROP_mute,
            SPA_TYPE_Bool,
            &1i32.to_ne_bytes(),
        );
        let size = (bytes.len() - POD_HEADER) as u32;
        bytes[..4].copy_from_slice(&size.to_ne_bytes());

        let parsed = parse_props(&bytes).unwrap();
        assert_eq!(parsed.mute, Some(true));
        assert_eq!(parsed.volume, None);
    }

    #[test]
    fn profile_round_trip_and_layout() {
        let pod = build_profile(65536);
        let b = pod.bytes();
        assert_eq!(b.as_ptr() as usize % 8, 0, "pods must be aligned");
        assert!(pod.as_pod().is_some());
        assert_eq!(read_u32(b, 0).unwrap() as usize, b.len() - POD_HEADER);
        assert_eq!(read_u32(b, 4).unwrap(), SPA_TYPE_Object);
        assert_eq!(read_u32(b, 8).unwrap(), SPA_TYPE_OBJECT_ParamProfile);
        assert_eq!(read_u32(b, 12).unwrap(), SPA_PARAM_Profile);
        // index (int, 4 bytes), then save (bool, 4 bytes)
        assert_eq!(read_u32(b, 16).unwrap(), SPA_PARAM_PROFILE_index);
        assert_eq!(read_u32(b, 24).unwrap(), 4);
        assert_eq!(read_u32(b, 28).unwrap(), SPA_TYPE_Int);
        assert_eq!(read_u32(b, 32).unwrap(), 65536);
        assert_eq!(read_u32(b, 40).unwrap(), SPA_PARAM_PROFILE_save);
        assert_eq!(read_u32(b, 48).unwrap(), 4);
        assert_eq!(read_u32(b, 52).unwrap(), SPA_TYPE_Bool);
        assert_eq!(read_u32(b, 56).unwrap(), 0, "the change must not be saved");
        assert_eq!(b.len(), 64);

        assert_eq!(
            parse_profile(b),
            Some(CardProfile {
                index: 65536,
                name: None
            })
        );
    }

    /// The pod BlueCall sends must read back, with libspa's own parser, as
    /// the `Profile` object a Bluetooth card expects.
    #[test]
    fn profile_is_understood_by_libspa() {
        use pipewire::spa::pod::deserialize::PodDeserializer;
        use pipewire::spa::pod::Value;

        let pod = build_profile(0);
        let (rest, value) = PodDeserializer::deserialize_from::<Value>(pod.bytes()).unwrap();
        assert!(rest.is_empty());
        let Value::Object(object) = value else {
            panic!("not an object: {value:?}");
        };
        assert_eq!(object.type_, SPA_TYPE_OBJECT_ParamProfile);
        assert_eq!(object.id, SPA_PARAM_Profile);
        assert_eq!(object.properties.len(), 2);
        assert_eq!(object.properties[0].key, SPA_PARAM_PROFILE_index);
        assert_eq!(object.properties[0].value, Value::Int(0));
        assert_eq!(object.properties[1].key, SPA_PARAM_PROFILE_save);
        assert_eq!(object.properties[1].value, Value::Bool(false));
    }

    /// Profiles written by libspa's serializer, shaped like the entries a
    /// Bluetooth card lists, must be read correctly.
    #[test]
    fn profiles_written_by_libspa_are_parsed() {
        use pipewire::spa::pod::serialize::PodSerializer;
        use pipewire::spa::pod::{Object, Property, Value};
        use pipewire::spa::sys::{
            SPA_PARAM_PROFILE_available, SPA_PARAM_PROFILE_classes, SPA_PARAM_PROFILE_description,
            SPA_PARAM_PROFILE_priority,
        };
        use pipewire::spa::utils::Id;

        let serialize = |id: u32, index: i32, name: &str| -> Vec<u8> {
            let value = Value::Object(Object {
                type_: SPA_TYPE_OBJECT_ParamProfile,
                id,
                properties: vec![
                    Property::new(SPA_PARAM_PROFILE_index, Value::Int(index)),
                    Property::new(SPA_PARAM_PROFILE_name, Value::String(name.to_string())),
                    Property::new(
                        SPA_PARAM_PROFILE_description,
                        Value::String("Audio Gateway (A2DP Source & HSP/HFP AG)".to_string()),
                    ),
                    Property::new(SPA_PARAM_PROFILE_priority, Value::Int(256)),
                    Property::new(SPA_PARAM_PROFILE_available, Value::Id(Id(2))),
                    Property::new(
                        SPA_PARAM_PROFILE_classes,
                        Value::Struct(vec![
                            Value::Int(1),
                            Value::Struct(vec![
                                Value::String("Audio/Source".to_string()),
                                Value::Int(1),
                            ]),
                        ]),
                    ),
                ],
            });
            PodSerializer::serialize(std::io::Cursor::new(Vec::new()), &value)
                .unwrap()
                .0
                .into_inner()
        };

        assert_eq!(
            parse_profile(&serialize(SPA_PARAM_EnumProfile, 0, "off")),
            Some(CardProfile {
                index: 0,
                name: Some("off".to_string())
            })
        );
        assert_eq!(
            parse_profile(&serialize(SPA_PARAM_EnumProfile, 65536, "audio-gateway")),
            Some(CardProfile {
                index: 65536,
                name: Some("audio-gateway".to_string())
            })
        );
        // The active profile uses the same object with another id.
        assert_eq!(
            parse_profile(&serialize(SPA_PARAM_Profile, 65536, "audio-gateway"))
                .map(|profile| profile.index),
            Some(65536)
        );
        // A negative index is not a profile.
        assert_eq!(
            parse_profile(&serialize(SPA_PARAM_EnumProfile, -1, "off")),
            None
        );
    }

    #[test]
    fn profile_parser_rejects_other_pods() {
        assert!(parse_profile(&[]).is_none());
        // `Props` is an object, but not a profile.
        assert!(parse_profile(build_props(1.0, false).bytes()).is_none());
        // And a profile is not `Props`.
        assert!(parse_props(build_profile(0).bytes()).is_none());
        // A profile object of another param id.
        let mut bytes = build_profile(0).bytes().to_vec();
        bytes[12..16].copy_from_slice(&SPA_PARAM_Props.to_ne_bytes());
        assert!(parse_profile(&bytes).is_none());
        // Without an index there is nothing to select.
        let full = build_profile(3).bytes().to_vec();
        assert!(parse_profile(&full[..16]).is_none());
        assert!(parse_profile(&full[..10]).is_none());
    }

    #[test]
    fn malformed_input_is_rejected() {
        assert!(parse_props(&[]).is_none());
        assert!(parse_props(&[0u8; 8]).is_none());
        // A pod of another type.
        let mut bytes = build_props(1.0, false).bytes().to_vec();
        bytes[4..8].copy_from_slice(&SPA_TYPE_Float.to_ne_bytes());
        assert!(parse_props(&bytes).is_none());
        // An object that is not `Props`.
        let mut bytes = build_props(1.0, false).bytes().to_vec();
        bytes[8..12].copy_from_slice(&SPA_TYPE_Float.to_ne_bytes());
        assert!(parse_props(&bytes).is_none());
        // Truncated property list.
        let full = build_props(1.0, false).bytes().to_vec();
        // Header and object body are required; a truncated property list
        // simply yields no values.
        assert!(parse_props(&full[..20]).is_some());
        assert!(parse_props(&full[..15]).is_none());
        assert!(parse_props(&full[..10]).is_none());
    }
}
