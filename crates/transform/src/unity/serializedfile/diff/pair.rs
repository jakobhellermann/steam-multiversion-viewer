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
    if one_sided::ENABLED {
        one_sided::strip(&mut base.value, &mut target.value);
    }
    Ok(())
}
