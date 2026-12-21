//! Both versions of an object, read and reduced to what tells them apart.

use anyhow::Result;
use rabex_env::rabex::typetree::TypeTreeProvider;
use rabex_env::resolver::EnvResolver;

use super::{normalize, one_sided};
use crate::unity::serializedfile::dump_value::ReadObject;

/// Drop from both objects what differs without changing their meaning.
pub fn prepare<R: EnvResolver, P: TypeTreeProvider>(
    base: &mut ReadObject<'_, R, P>,
    target: &mut ReadObject<'_, R, P>,
) -> Result<()> {
    normalize::normalize(base)?;
    normalize::normalize(target)?;
    if one_sided::ENABLED && one_sided::has_one_sided_fields(&base.value, &target.value) {
        let base_defaults = one_sided::object_defaults(base.file(), base.path_id())?;
        let target_defaults = one_sided::object_defaults(target.file(), target.path_id())?;
        one_sided::strip(
            &mut base.value,
            base_defaults,
            &mut target.value,
            target_defaults,
        );
    }
    Ok(())
}
