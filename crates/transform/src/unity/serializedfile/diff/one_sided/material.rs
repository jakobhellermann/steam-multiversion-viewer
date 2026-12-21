//! A material without a property uses the default its shader declares for it.

use anyhow::{Context, Result};
use rabex_env::handle::SerializedFileHandle;
use rabex_env::rabex::typetree::TypeTreeProvider;
use rabex_env::resolver::EnvResolver;
use rabex_env::unity_typetree_gen::{FieldDefault, FieldDefaults};
use serde::Deserialize;
use serde_value::Value;

use crate::unity::serializedfile::markers::pptr_from_map;

#[derive(Deserialize)]
#[allow(non_snake_case)]
struct ShaderProperties {
    m_ParsedForm: ParsedForm,
}

#[derive(Deserialize)]
#[allow(non_snake_case)]
struct ParsedForm {
    m_PropInfo: PropInfo,
}

#[derive(Deserialize)]
#[allow(non_snake_case)]
struct PropInfo {
    m_Props: Vec<ShaderProperty>,
}

#[derive(Deserialize)]
#[allow(non_snake_case)]
struct ShaderProperty {
    m_Name: String,
    m_Type: i32,
    #[serde(rename = "m_DefValue[0]")]
    x: f32,
    #[serde(rename = "m_DefValue[1]")]
    y: f32,
    #[serde(rename = "m_DefValue[2]")]
    z: f32,
    #[serde(rename = "m_DefValue[3]")]
    w: f32,
}

/// The defaults the shader of `material` declares for its properties.
pub(super) fn defaults<R: EnvResolver, P: TypeTreeProvider>(
    file: &SerializedFileHandle<'_, R, P>,
    material: &Value,
) -> Result<FieldDefaults> {
    let shader = match material {
        Value::Map(map) => match map.get(&Value::String("m_Shader".to_owned())) {
            Some(Value::Map(shader)) => pptr_from_map(shader),
            _ => None,
        },
        _ => None,
    }
    .context("Material without an m_Shader pptr")?;
    let properties = file
        .deref(shader.typed::<ShaderProperties>())?
        .read()?
        .m_ParsedForm
        .m_PropInfo
        .m_Props;

    let (mut colors, mut floats, mut ints, mut textures) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for property in properties {
        let float = |v: f32| FieldDefault::Float(v.into());
        // UnityEngine.Rendering.ShaderPropertyType
        match property.m_Type {
            0 | 1 => colors.push((
                property.m_Name,
                fields([
                    ("r", float(property.x)),
                    ("g", float(property.y)),
                    ("b", float(property.z)),
                    ("a", float(property.w)),
                ]),
            )),
            2 | 3 => floats.push((property.m_Name, float(property.x))),
            4 => textures.push((
                property.m_Name,
                fields([("m_Scale", fields([("x", float(1.0)), ("y", float(1.0))]))]),
            )),
            5 => ints.push((property.m_Name, FieldDefault::Int(property.x as i64))),
            other => anyhow::bail!(
                "unknown shader property type {other} of {}",
                property.m_Name
            ),
        }
    }

    let saved_properties = fields([
        ("m_Colors", owned_fields(colors)),
        ("m_Floats", owned_fields(floats)),
        ("m_Ints", owned_fields(ints)),
        ("m_TexEnvs", owned_fields(textures)),
    ]);
    Ok(FieldDefaults(
        [("m_SavedProperties".to_owned(), saved_properties)].into(),
    ))
}

fn fields<'a>(entries: impl IntoIterator<Item = (&'a str, FieldDefault)>) -> FieldDefault {
    owned_fields(
        entries
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value)),
    )
}

fn owned_fields(entries: impl IntoIterator<Item = (String, FieldDefault)>) -> FieldDefault {
    FieldDefault::Fields(FieldDefaults(entries.into_iter().collect()))
}
