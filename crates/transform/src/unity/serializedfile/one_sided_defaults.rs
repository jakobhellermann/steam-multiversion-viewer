// TODO(ai-review): review for style and correctness
//! Fields that only one version of an object has and that hold the zero value Unity
//! deserializes for a missing field, e.g. a field added to a MonoBehaviour script.

use serde_value::Value;

/// Whether object diffs drop one-sided zero fields.
pub const ENABLED: bool = true;

/// Drop zero-valued map entries only one side has, at every depth; array elements pair by index.
pub fn strip(base: &mut Value, target: &mut Value) {
    match (base, target) {
        (Value::Map(base), Value::Map(target)) => {
            base.retain(|key, value| target.contains_key(key) || !is_zero(value));
            target.retain(|key, value| base.contains_key(key) || !is_zero(value));

            for (key, base_value) in base.iter_mut() {
                if let Some(target_value) = target.get_mut(key) {
                    strip(base_value, target_value);
                }
            }
        }
        (Value::Seq(base), Value::Seq(target)) => {
            for (base_item, target_item) in base.iter_mut().zip(target) {
                strip(base_item, target_item);
            }
        }
        (Value::Newtype(base), Value::Newtype(target))
        | (Value::Option(Some(base)), Value::Option(Some(target))) => strip(base, target),
        _ => {}
    }
}

/// Null pptrs count as zero through their `{m_FileID: 0, m_PathID: 0}` map.
fn is_zero(value: &Value) -> bool {
    match value {
        Value::Bool(b) => !b,
        Value::U8(n) => *n == 0,
        Value::U16(n) => *n == 0,
        Value::U32(n) => *n == 0,
        Value::U64(n) => *n == 0,
        Value::I8(n) => *n == 0,
        Value::I16(n) => *n == 0,
        Value::I32(n) => *n == 0,
        Value::I64(n) => *n == 0,
        Value::F32(f) => *f == 0.0,
        Value::F64(f) => *f == 0.0,
        Value::Char(c) => *c == '\0',
        Value::String(s) => s.is_empty(),
        Value::Bytes(b) => b.is_empty(),
        Value::Seq(items) => items.is_empty(),
        Value::Map(map) => map.values().all(is_zero),
        Value::Unit | Value::Option(None) => true,
        Value::Option(Some(inner)) | Value::Newtype(inner) => is_zero(inner),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    fn map(entries: &[(&str, Value)]) -> Value {
        Value::Map(
            entries
                .iter()
                .map(|(k, v)| (Value::String(k.to_string()), v.clone()))
                .collect::<BTreeMap<_, _>>(),
        )
    }

    #[test]
    fn drops_one_sided_zero_fields_on_both_sides() {
        let override_ = map(&[("IsEnabled", Value::U8(0)), ("Value", Value::I32(0))]);
        let mut base = map(&[
            ("NailDamageMultiplier", Value::F32(1.0)),
            ("NonLethalOverride", override_),
            ("Removed", Value::Seq(vec![Value::U8(3)])),
        ]);
        let mut target = map(&[
            ("NailDamageMultiplier", Value::F32(2.0)),
            ("Old", Value::String(String::new())),
            ("Kept", Value::Bool(true)),
        ]);

        strip(&mut base, &mut target);

        assert_eq!(
            base,
            map(&[
                ("NailDamageMultiplier", Value::F32(1.0)),
                ("Removed", Value::Seq(vec![Value::U8(3)])),
            ])
        );
        assert_eq!(
            target,
            map(&[
                ("NailDamageMultiplier", Value::F32(2.0)),
                ("Kept", Value::Bool(true)),
            ])
        );
    }

    #[test]
    fn recurses_into_shared_fields_and_array_elements() {
        let pptr = map(&[("m_FileID", Value::I32(0)), ("m_PathID", Value::I64(0))]);
        let mut base = map(&[(
            "items",
            Value::Seq(vec![map(&[("a", Value::I32(1)), ("target", pptr)])]),
        )]);
        let mut target = map(&[("items", Value::Seq(vec![map(&[("a", Value::I32(1))])]))]);

        strip(&mut base, &mut target);

        assert_eq!(base, target);
    }
}
