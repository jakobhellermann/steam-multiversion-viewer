// TODO(ai-review): review for style and correctness
//! Fields that only one version of an object has and that hold the value Unity deserializes
//! for a missing field: the script constructor's initializer, the shader's default for a
//! material property, otherwise zero.

mod material;

use std::borrow::Cow;
use std::collections::BTreeMap;

use anyhow::Result;
use rabex_env::rabex::objects::ClassId;
use rabex_env::rabex::typetree::TypeTreeProvider;
use rabex_env::resolver::EnvResolver;
use rabex_env::unity_typetree_gen::{FieldDefault, FieldDefaults};
use serde_value::Value;

use crate::unity::serializedfile::dump_value::ReadObject;
use crate::unity::serializedfile::markers::as_i64;

/// Whether object diffs drop one-sided default fields.
pub const ENABLED: bool = true;

/// Defaults of engine objects and of fields without nested defaults.
pub static NO_DEFAULTS: FieldDefaults = FieldDefaults(BTreeMap::new());

/// Defaults of `object`: its MonoBehaviour script's constructor or its Material shader's;
/// [`NO_DEFAULTS`] for other engine objects.
pub fn object_defaults<'env, R: EnvResolver, P: TypeTreeProvider>(
    object: &ReadObject<'env, R, P>,
) -> Result<Cow<'env, FieldDefaults>> {
    let file = object.file();
    Ok(match object.class_id() {
        ClassId::MonoBehaviour => match file.object_at::<()>(object.path_id())?.mono_script()? {
            Some(script) => Cow::Borrowed(file.env.field_defaults_for_script(&script)?),
            None => Cow::Borrowed(&NO_DEFAULTS),
        },
        ClassId::Material => Cow::Owned(material::defaults(file, &object.value)?),
        _ => Cow::Borrowed(&NO_DEFAULTS),
    })
}

/// Whether a map at any depth has an entry only one side has.
pub fn has_one_sided_fields(base: &Value, target: &Value) -> bool {
    match (base, target) {
        (Value::Map(base), Value::Map(target)) => {
            base.len() != target.len()
                || base.iter().any(|(key, base_value)| match target.get(key) {
                    Some(target_value) => has_one_sided_fields(base_value, target_value),
                    None => true,
                })
        }
        (Value::Seq(base), Value::Seq(target)) => base
            .iter()
            .zip(target)
            .any(|(base_item, target_item)| has_one_sided_fields(base_item, target_item)),
        _ => false,
    }
}

/// Drop default-valued map entries only one side has, at every depth; array elements pair by index.
pub fn strip(
    base: &mut Value,
    base_defaults: &FieldDefaults,
    target: &mut Value,
    target_defaults: &FieldDefaults,
) {
    match (base, target) {
        (Value::Map(base), Value::Map(target)) => {
            base.retain(|key, value| {
                target.contains_key(key) || !is_default(value, field(base_defaults, key))
            });
            target.retain(|key, value| {
                base.contains_key(key) || !is_default(value, field(target_defaults, key))
            });

            for (key, base_value) in base.iter_mut() {
                if let Some(target_value) = target.get_mut(key) {
                    strip(
                        base_value,
                        nested(base_defaults, key),
                        target_value,
                        nested(target_defaults, key),
                    );
                }
            }
        }
        (Value::Seq(base), Value::Seq(target)) => {
            for (base_item, target_item) in base.iter_mut().zip(target) {
                strip(base_item, base_defaults, target_item, target_defaults);
            }
        }
        (Value::Newtype(base), Value::Newtype(target))
        | (Value::Option(Some(base)), Value::Option(Some(target))) => {
            strip(base, base_defaults, target, target_defaults)
        }
        _ => {}
    }
}

fn field<'d>(defaults: &'d FieldDefaults, key: &Value) -> Option<&'d FieldDefault> {
    match key {
        Value::String(name) => defaults.0.get(name),
        _ => None,
    }
}

/// Defaults of a nested class field, or of the elements of an array field.
fn nested<'d>(defaults: &'d FieldDefaults, key: &Value) -> &'d FieldDefaults {
    match field(defaults, key) {
        Some(FieldDefault::Fields(fields)) => fields,
        _ => &NO_DEFAULTS,
    }
}

pub(crate) fn is_default(value: &Value, default: Option<&FieldDefault>) -> bool {
    match default {
        None => is_zero(value),
        Some(FieldDefault::Unknown) => false,
        Some(FieldDefault::Int(n)) => match *value {
            Value::Bool(b) => i64::from(b) == *n,
            Value::Char(c) => i64::from(u32::from(c)) == *n,
            _ => as_i64(value) == Some(*n),
        },
        Some(FieldDefault::Float(f)) => match *value {
            Value::F32(v) => f64::from(v) == *f,
            Value::F64(v) => v == *f,
            _ => false,
        },
        Some(FieldDefault::String(s)) => matches!(value, Value::String(v) if v == s),
        Some(FieldDefault::Fields(fields)) => match value {
            Value::Seq(items) => items.is_empty(),
            Value::Map(map) => map
                .iter()
                .all(|(key, value)| is_default(value, field(fields, key))),
            _ => false,
        },
        Some(FieldDefault::Array(elements)) => match value {
            Value::Seq(items) => {
                items.len() == elements.len()
                    && items
                        .iter()
                        .zip(elements)
                        .all(|(item, element)| is_default(item, Some(element)))
            }
            _ => false,
        },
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

        strip(&mut base, &NO_DEFAULTS, &mut target, &NO_DEFAULTS);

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

        strip(&mut base, &NO_DEFAULTS, &mut target, &NO_DEFAULTS);

        assert_eq!(base, target);
    }

    #[test]
    fn compares_one_sided_fields_with_the_side_constructor_defaults() {
        let defaults = |fields: &[(&str, FieldDefault)]| {
            FieldDefaults(
                fields
                    .iter()
                    .map(|(name, default)| (name.to_string(), default.clone()))
                    .collect(),
            )
        };
        let holder = FieldDefault::Fields(defaults(&[("value", FieldDefault::Int(7))]));
        let target_defaults = defaults(&[
            ("autoAddTreasureTracker", FieldDefault::Int(1)),
            ("changedFromDefault", FieldDefault::Int(1)),
            ("ratio", FieldDefault::Float(0.5)),
            ("text", FieldDefault::String("hi".to_string())),
            ("computed", FieldDefault::Unknown),
            ("holder", holder.clone()),
            ("holders", holder),
        ]);
        let mut base = map(&[("shared", Value::I32(1))]);
        let mut target = map(&[
            ("shared", Value::I32(1)),
            ("autoAddTreasureTracker", Value::U8(1)),
            ("changedFromDefault", Value::U8(0)),
            ("ratio", Value::F32(0.5)),
            ("text", Value::String("hi".to_string())),
            ("computed", Value::F32(0.0)),
            ("holder", map(&[("value", Value::I32(7))])),
            (
                "holders",
                Value::Seq(vec![map(&[("value", Value::I32(7))])]),
            ),
            ("zero", Value::I32(0)),
        ]);

        strip(&mut base, &NO_DEFAULTS, &mut target, &target_defaults);

        assert_eq!(
            target,
            map(&[
                ("shared", Value::I32(1)),
                ("changedFromDefault", Value::U8(0)),
                ("computed", Value::F32(0.0)),
                (
                    "holders",
                    Value::Seq(vec![map(&[("value", Value::I32(7))])]),
                ),
            ])
        );
    }
}
