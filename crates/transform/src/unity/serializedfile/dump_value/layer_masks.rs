//! `enum` markers naming the layers of `LayerMask` fields, which dump as `{"m_Bits": <u32>}`.

use anyhow::{Context, Result};
use rabex_env::Environment;
use rabex_env::rabex::objects::pptr::PathId;
use rabex_env::rabex::typetree::TypeTreeProvider;
use rabex_env::resolver::EnvResolver;
use rabex_env::unity::types::TagManager;
use serde_value::Value;

use super::super::markers::enum_marker;

/// The layer names of a build's `TagManager`.
pub struct LayerNames {
    /// Indexed by layer; unused layers are empty.
    names: Vec<String>,
    tag_manager: PathId,
}

impl LayerNames {
    pub fn read<R: EnvResolver, P: TypeTreeProvider>(env: &Environment<R, P>) -> Result<Self> {
        let ggm = env.globalgamemanagers()?;
        let tag_manager = ggm
            .objects_of::<TagManager>()
            .next()
            .context("globalgamemanagers has no TagManager")?;
        Ok(LayerNames {
            names: tag_manager.read()?.layers,
            tag_manager: tag_manager.path_id(),
        })
    }

    /// `Enemies | Corpse`; Unity's `Nothing` and `Everything` for no and all bits.
    fn label(&self, bits: u32) -> String {
        match bits {
            0 => "Nothing".to_string(),
            u32::MAX => "Everything".to_string(),
            _ => (0..32)
                .filter(|layer| bits & (1 << layer) != 0)
                .map(
                    |layer| match self.names.get(layer).filter(|n| !n.is_empty()) {
                        Some(name) => name.clone(),
                        None => format!("Layer {layer}"),
                    },
                )
                .collect::<Vec<_>>()
                .join(" | "),
        }
    }
}

/// Supplies the layer names on demand, so dumps without a `LayerMask` never read them.
pub trait LayerNamesSource {
    fn layer_names(&self) -> Result<&LayerNames>;
}

pub(crate) fn annotate(
    value: &mut Value,
    data_dir: &str,
    source: &dyn LayerNamesSource,
) -> Result<()> {
    match value {
        Value::Map(map) => {
            if let Some(bits) = layer_mask_bits(map) {
                let layers = source.layer_names()?;
                let marker = enum_marker(
                    &layers.label(bits),
                    bits.into(),
                    &format!("obj:{}", layers.tag_manager),
                    &format!("{data_dir}/globalgamemanagers"),
                );
                *value = Value::String(marker);
                return Ok(());
            }
            for v in map.values_mut() {
                annotate(v, data_dir, source)?;
            }
        }
        Value::Seq(items) => {
            for v in items {
                annotate(v, data_dir, source)?;
            }
        }
        Value::Option(Some(inner)) | Value::Newtype(inner) => annotate(inner, data_dir, source)?,
        _ => {}
    }
    Ok(())
}

fn layer_mask_bits(map: &std::collections::BTreeMap<Value, Value>) -> Option<u32> {
    let [(Value::String(key), Value::U32(bits))] = map.iter().collect::<Vec<_>>()[..] else {
        return None;
    };
    (key == "m_Bits").then_some(*bits)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixed(LayerNames);

    impl LayerNamesSource for Fixed {
        fn layer_names(&self) -> Result<&LayerNames> {
            Ok(&self.0)
        }
    }

    struct Unreadable;

    impl LayerNamesSource for Unreadable {
        fn layer_names(&self) -> Result<&LayerNames> {
            anyhow::bail!("no TagManager")
        }
    }

    fn layers() -> Fixed {
        let mut names = vec![String::new(); 32];
        names[0] = "Default".to_string();
        names[11] = "Enemies".to_string();
        names[26] = "Corpse".to_string();
        Fixed(LayerNames {
            names,
            tag_manager: 3,
        })
    }

    fn mask(bits: u32) -> Value {
        Value::Map([(Value::String("m_Bits".to_string()), Value::U32(bits))].into())
    }

    fn annotated(bits: u32) -> Value {
        let mut value =
            Value::Map([(Value::String("m_ExcludeLayers".to_string()), mask(bits))].into());
        annotate(&mut value, "Game_Data", &layers()).unwrap();
        value
    }

    fn expected(label: &str, bits: u32) -> Value {
        let marker = enum_marker(label, bits.into(), "obj:3", "Game_Data/globalgamemanagers");
        Value::Map(
            [(
                Value::String("m_ExcludeLayers".to_string()),
                Value::String(marker),
            )]
            .into(),
        )
    }

    #[test]
    fn names_the_set_layers() {
        assert_eq!(annotated(1 << 26), expected("Corpse", 1 << 26));
        assert_eq!(
            annotated(1 << 11 | 1 << 26),
            expected("Enemies | Corpse", 1 << 11 | 1 << 26)
        );
    }

    #[test]
    fn names_unnamed_layers_by_index() {
        assert_eq!(annotated(1 << 3), expected("Layer 3", 1 << 3));
    }

    #[test]
    fn names_no_and_all_layers_like_unity() {
        assert_eq!(annotated(0), expected("Nothing", 0));
        assert_eq!(annotated(u32::MAX), expected("Everything", u32::MAX));
    }

    #[test]
    fn leaves_other_maps_and_skips_reading_names() {
        let mut value = Value::Map(
            [
                (Value::String("m_Bits".to_string()), Value::U32(1)),
                (Value::String("other".to_string()), Value::U32(2)),
            ]
            .into(),
        );
        let before = value.clone();
        annotate(&mut value, "Game_Data", &Unreadable).unwrap();
        assert_eq!(value, before);
    }

    #[test]
    fn fails_when_a_mask_needs_unreadable_names() {
        let mut value = mask(1);
        assert!(annotate(&mut value, "Game_Data", &Unreadable).is_err());
    }
}
