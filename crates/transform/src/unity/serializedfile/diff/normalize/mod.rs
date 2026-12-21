//! Engine objects whose serialized form differs between Unity versions while meaning the same.

mod audio_source;

use rabex_env::rabex::objects::ClassId;
use rabex_env::rabex::typetree::TypeTreeProvider;
use rabex_env::resolver::EnvResolver;

use crate::unity::serializedfile::dump_value::ReadObject;

/// Rewrite `object` into the form both Unity versions share.
pub(super) fn normalize<R: EnvResolver, P: TypeTreeProvider>(object: &mut ReadObject<'_, R, P>) {
    if object.class_id() == ClassId::AudioSource {
        audio_source::normalize(&mut object.value);
    }
}
