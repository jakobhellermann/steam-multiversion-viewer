//! Engine objects whose serialized form differs between Unity versions while meaning the same.

mod audio_source;
mod bundle_tables;

use anyhow::Result;
use rabex_env::rabex::objects::ClassId;
use rabex_env::rabex::typetree::TypeTreeProvider;
use rabex_env::resolver::EnvResolver;

use crate::unity::serializedfile::dump_value::ReadObject;

/// Rewrite `object` into the form both Unity versions share.
pub(super) fn normalize<R: EnvResolver, P: TypeTreeProvider>(
    object: &mut ReadObject<'_, R, P>,
) -> Result<()> {
    let class = object.class_id();
    let (file, value) = object.file_and_value();
    match class {
        ClassId::AudioSource => audio_source::normalize(value),
        ClassId::AssetBundle => bundle_tables::asset_bundle(file, value)?,
        ClassId::PreloadData => bundle_tables::preload_data(file, value)?,
        _ => {}
    }
    Ok(())
}
