// TODO(ai-review): review for style and correctness
//! `enum` markers for MonoBehaviour enum fields.

use anyhow::{Context, Result, bail};
use rabex_env::handle::SerializedFileHandle;
use rabex_env::rabex::objects::pptr::PathId;
use rabex_env::rabex::typetree::TypeTreeProvider;
use rabex_env::resolver::EnvResolver;
use rabex_env::unity_typetree_gen::{EnumDef, EnumField, FieldEnums};
use serde_value::Value;

use super::super::markers::enum_marker;

#[tracing::instrument(skip_all)]
pub(crate) fn annotate<R: EnvResolver, P: TypeTreeProvider>(
    file: &SerializedFileHandle<'_, R, P>,
    data_dir: &str,
    path_id: PathId,
    value: &mut Value,
) -> Result<()> {
    let object = file.object_at::<()>(path_id)?;
    let lookup = object.mono_script().and_then(|script| {
        script
            .map(|script| {
                let enums = file.env.field_enums_for_script(&script)?;
                Ok((script, enums))
            })
            .transpose()
    });

    let (script, enums) = match lookup {
        Ok(Some(found)) => found,
        Ok(None) => return Ok(()),
        Err(err) => {
            tracing::warn!(%path_id, "MonoBehaviour enum fields stay numeric: {err:#}");
            return Ok(());
        }
    };
    annotate_fields(enums, data_dir, value)
        .with_context(|| format!("enum fields of {}", script.full_name()))
}

fn annotate_fields(enums: &FieldEnums, data_dir: &str, value: &mut Value) -> Result<()> {
    let Value::Map(map) = value else {
        bail!("expected fields, got {value:?}");
    };

    for (name, field) in &enums.0 {
        // An embedded type tree can lack fields the assembly declares.
        let Some(field_value) = map.get_mut(&Value::String(name.clone())) else {
            continue;
        };
        annotate_field(field, data_dir, field_value).with_context(|| format!("field {name}"))?;
    }
    Ok(())
}

fn annotate_field(field: &EnumField, data_dir: &str, value: &mut Value) -> Result<()> {
    if let Value::Seq(items) = value {
        for item in items {
            annotate_field(field, data_dir, item)?;
        }
        return Ok(());
    }

    match field {
        EnumField::Enum(def) => {
            let Some(number) = as_i64(value) else {
                bail!("expected an integer for enum {}, got {value:?}", def.name);
            };
            *value = Value::String(marker(def, number, data_dir));
        }
        EnumField::Fields(nested) => annotate_fields(nested, data_dir, value)?,
    }
    Ok(())
}

fn marker(def: &EnumDef, value: i64, data_dir: &str) -> String {
    let fqn = match def.namespace.as_str() {
        "" => def.name.replace('/', "."),
        namespace => format!("{namespace}.{}", def.name.replace('/', ".")),
    };
    let label = label(def, value).unwrap_or_default();
    let file = format!("{data_dir}/Managed/{}", def.assembly);
    enum_marker(&label, value, &format!("type:{fqn}"), &file)
}

/// Literal name of `value`. For `[Flags]` enums the names of its bits.
fn label(def: &EnumDef, value: i64) -> Option<String> {
    if let Some((_, name)) = def.variants.iter().find(|(v, _)| *v == value) {
        return Some(name.clone());
    }
    if !def.flags {
        return None;
    }

    let mut by_value: Vec<&(i64, String)> = def.variants.iter().filter(|(v, _)| *v != 0).collect();
    by_value.sort_by_key(|(v, _)| std::cmp::Reverse(*v));

    let mut rest = value;
    let mut names = Vec::new();
    for (bits, name) in by_value {
        if rest & bits == *bits {
            names.push(name.as_str());
            rest &= !bits;
        }
    }
    if rest != 0 {
        return None;
    }
    names.reverse();
    Some(names.join(" | "))
}

fn as_i64(value: &Value) -> Option<i64> {
    Some(match *value {
        Value::I8(v) => v.into(),
        Value::I16(v) => v.into(),
        Value::I32(v) => v.into(),
        Value::I64(v) => v,
        Value::U8(v) => v.into(),
        Value::U16(v) => v.into(),
        Value::U32(v) => v.into(),
        Value::U64(v) => i64::try_from(v).ok()?,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Arc;

    use super::*;

    fn def(flags: bool, variants: &[(i64, &str)]) -> EnumDef {
        EnumDef {
            assembly: "Assembly-CSharp.dll".into(),
            namespace: "GlobalEnums".into(),
            name: "Outer/Mode".into(),
            flags,
            variants: variants.iter().map(|&(v, n)| (v, n.to_string())).collect(),
        }
    }

    fn map(entries: Vec<(&str, Value)>) -> Value {
        Value::Map(
            entries
                .into_iter()
                .map(|(k, v)| (Value::String(k.into()), v))
                .collect::<BTreeMap<_, _>>(),
        )
    }

    #[test]
    fn labels() {
        let plain = def(false, &[(0, "A"), (1, "B"), (1, "AlsoB")]);
        assert_eq!(label(&plain, 1), Some("B".into()));
        assert_eq!(label(&plain, 3), None);

        let flags = def(
            true,
            &[
                (0, "None"),
                (1, "Red"),
                (2, "Green"),
                (4, "Blue"),
                (3, "Yellow"),
            ],
        );
        assert_eq!(label(&flags, 0), Some("None".into()));
        assert_eq!(label(&flags, 3), Some("Yellow".into()));
        assert_eq!(label(&flags, 5), Some("Red | Blue".into()));
        assert_eq!(label(&flags, 7), Some("Yellow | Blue".into()));
        assert_eq!(label(&flags, 8), None);
    }

    #[test]
    fn annotates_nested_and_collection_fields() {
        let mode = Arc::new(def(false, &[(0, "Off"), (2, "On")]));
        let enums = FieldEnums(BTreeMap::from([
            ("mode".to_string(), EnumField::Enum(mode.clone())),
            ("modes".to_string(), EnumField::Enum(mode.clone())),
            (
                "holders".to_string(),
                EnumField::Fields(FieldEnums(BTreeMap::from([(
                    "inner".to_string(),
                    EnumField::Enum(mode.clone()),
                )]))),
            ),
            ("absent".to_string(), EnumField::Enum(mode)),
        ]));
        let mut value = map(vec![
            ("mode", Value::I32(2)),
            ("modes", Value::Seq(vec![Value::I32(0), Value::I32(5)])),
            (
                "holders",
                Value::Seq(vec![map(vec![
                    ("inner", Value::U8(2)),
                    ("other", Value::I32(2)),
                ])]),
            ),
            ("plain", Value::I32(2)),
        ]);

        annotate_fields(&enums, "Game_Data", &mut value).unwrap();

        let marker = |label: &str, value: i64| {
            Value::String(enum_marker(
                label,
                value,
                "type:GlobalEnums.Outer.Mode",
                "Game_Data/Managed/Assembly-CSharp.dll",
            ))
        };
        assert_eq!(
            value,
            map(vec![
                ("mode", marker("On", 2)),
                ("modes", Value::Seq(vec![marker("Off", 0), marker("", 5)])),
                (
                    "holders",
                    Value::Seq(vec![map(vec![
                        ("inner", marker("On", 2)),
                        ("other", Value::I32(2))
                    ])]),
                ),
                ("plain", Value::I32(2)),
            ])
        );
    }

    #[test]
    fn non_integer_enum_value_fails() {
        let enums = FieldEnums(BTreeMap::from([(
            "mode".to_string(),
            EnumField::Enum(Arc::new(def(false, &[(0, "Off")]))),
        )]));
        let mut value = map(vec![("mode", Value::String("x".into()))]);

        let err = annotate_fields(&enums, "Game_Data", &mut value).unwrap_err();
        assert_eq!(
            format!("{err:#}"),
            "field mode: expected an integer for enum Outer/Mode, got String(\"x\")"
        );
    }
}
