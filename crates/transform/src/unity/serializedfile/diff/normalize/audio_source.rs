use serde_value::Value;

use crate::unity::serializedfile::markers::pptr_from_map;

/// `m_Resource` is the AudioResource to play; 6000.0.61 clears the `m_audioClip` copy 6000.0.50 kept.
pub(super) fn normalize(value: &mut Value) {
    let Value::Map(map) = value else {
        return;
    };
    let clip_key = Value::String("m_audioClip".to_string());
    let (Some(Value::Map(resource)), Some(Value::Map(clip))) = (
        map.get(&Value::String("m_Resource".to_string())),
        map.get(&clip_key),
    ) else {
        return;
    };
    let (Some(resource_ptr), Some(clip_ptr)) = (pptr_from_map(resource), pptr_from_map(clip))
    else {
        return;
    };

    if resource_ptr.optional().is_some() && (clip_ptr.optional().is_none() || clip == resource) {
        map.remove(&clip_key);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    fn pptr(file: i32, path: i64) -> Value {
        Value::Map(BTreeMap::from([
            (Value::String("m_FileID".into()), Value::I32(file)),
            (Value::String("m_PathID".into()), Value::I64(path)),
        ]))
    }

    fn audio_source(resource: Value, clip: Value) -> Value {
        Value::Map(BTreeMap::from([
            (Value::String("m_Resource".into()), resource),
            (Value::String("m_audioClip".into()), clip),
        ]))
    }

    fn normalized(value: Value) -> Value {
        let mut value = value;
        normalize(&mut value);
        value
    }

    #[test]
    fn drops_an_audio_clip_that_m_resource_covers() {
        let resource_only = Value::Map(BTreeMap::from([(
            Value::String("m_Resource".into()),
            pptr(1, 7),
        )]));

        assert_eq!(
            normalized(audio_source(pptr(1, 7), pptr(1, 7))),
            resource_only
        );
        assert_eq!(
            normalized(audio_source(pptr(1, 7), pptr(0, 0))),
            resource_only
        );
    }

    #[test]
    fn keeps_an_audio_clip_that_differs_or_stands_alone() {
        let other_clip = audio_source(pptr(1, 7), pptr(1, 8));
        let clip_without_resource = audio_source(pptr(0, 0), pptr(1, 8));

        assert_eq!(normalized(other_clip.clone()), other_clip);
        assert_eq!(
            normalized(clip_without_resource.clone()),
            clip_without_resource
        );
    }
}
