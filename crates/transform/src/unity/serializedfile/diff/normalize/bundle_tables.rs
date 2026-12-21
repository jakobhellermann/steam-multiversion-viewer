//! AssetBundle and PreloadData order their lists by the dependencies' CAB names, so a renamed
//! dependency reorders them and shifts every `preloadIndex`.

use std::collections::BTreeMap;

use anyhow::{Result, bail};
use rabex_env::handle::SerializedFileHandle;
use rabex_env::rabex::typetree::TypeTreeProvider;
use rabex_env::resolver::EnvResolver;
use serde_value::Value;

use crate::unity::addressables::{cab_bundle, external_file_key, without_bundle_hash};
use crate::unity::serializedfile::markers::pptr_from_map;

/// Sort PreloadData's assets and dependencies by their hash-free bundle names.
pub(super) fn preload_data<R: EnvResolver, P: TypeTreeProvider>(
    file: &SerializedFileHandle<'_, R, P>,
    value: &mut Value,
) -> Result<()> {
    let Value::Map(map) = value else {
        return Ok(());
    };
    if let Some(Value::Seq(assets)) = map.get_mut(&key("m_Assets")) {
        sort_pptrs(file, assets);
    }
    rename_dependencies(file, map)
}

/// Give each container entry its own sorted preloads instead of a range into `m_PreloadTable`.
pub(super) fn asset_bundle<R: EnvResolver, P: TypeTreeProvider>(
    file: &SerializedFileHandle<'_, R, P>,
    value: &mut Value,
) -> Result<()> {
    let Value::Map(map) = value else {
        return Ok(());
    };
    inline_preloads(file, map)?;
    rename_dependencies(file, map)
}

fn inline_preloads<R: EnvResolver, P: TypeTreeProvider>(
    file: &SerializedFileHandle<'_, R, P>,
    map: &mut BTreeMap<Value, Value>,
) -> Result<()> {
    let Some(Value::Seq(table)) = map.remove(&key("m_PreloadTable")) else {
        return Ok(());
    };
    let mut covered = vec![false; table.len()];

    let mut infos: Vec<&mut Value> = Vec::new();
    for (name, value) in map.iter_mut() {
        let Value::String(name) = name else { continue };
        if name == "m_MainAsset" {
            infos.push(value);
        } else if name == "m_Container"
            && let Value::Map(container) = value
        {
            infos.extend(container.values_mut());
        }
    }
    for info in infos {
        let Value::Map(info) = info else { continue };
        let (Some(index), Some(size)) = (
            info.get(&key("preloadIndex")).and_then(as_usize),
            info.get(&key("preloadSize")).and_then(as_usize),
        ) else {
            continue;
        };
        let Some(range) = table.get(index..index + size) else {
            bail!(
                "preloads {index}..{} outside m_PreloadTable of {}",
                index + size,
                table.len()
            );
        };

        let mut preloads = range.to_vec();
        sort_pptrs(file, &mut preloads);
        covered[index..index + size].fill(true);
        info.remove(&key("preloadIndex"));
        info.remove(&key("preloadSize"));
        info.insert(key("preloads"), Value::Seq(preloads));
    }

    let mut rest: Vec<Value> = table
        .into_iter()
        .zip(covered)
        .filter(|(_, covered)| !covered)
        .map(|(pptr, _)| pptr)
        .collect();
    sort_pptrs(file, &mut rest);
    map.insert(key("m_PreloadTable"), Value::Seq(rest));
    Ok(())
}

fn sort_pptrs<R: EnvResolver, P: TypeTreeProvider>(
    file: &SerializedFileHandle<'_, R, P>,
    pptrs: &mut [Value],
) {
    pptrs.sort_by_cached_key(|value| {
        let Value::Map(map) = value else { return None };
        let pptr = pptr_from_map(map)?;
        let file_key = if pptr.is_local() {
            String::new()
        } else {
            external_file_key(file.env, &pptr.file_identifier(file.file)?.pathName)?
        };
        Some((file_key, pptr.m_PathID))
    });
}

/// `cab-<hash>` dependencies become hash-free bundle paths.
fn rename_dependencies<R: EnvResolver, P: TypeTreeProvider>(
    file: &SerializedFileHandle<'_, R, P>,
    map: &mut BTreeMap<Value, Value>,
) -> Result<()> {
    let Some(Value::Seq(dependencies)) = map.get_mut(&key("m_Dependencies")) else {
        return Ok(());
    };
    for dependency in dependencies.iter_mut() {
        if let Value::String(name) = dependency
            && let Some(hash) = name.strip_prefix("cab-")
            && let Some(bundle) = cab_bundle(file.env, &format!("CAB-{hash}"))?
        {
            *name = without_bundle_hash(&bundle.to_string_lossy());
        }
    }
    dependencies.sort();
    Ok(())
}

fn key(name: &str) -> Value {
    Value::String(name.to_owned())
}

fn as_usize(value: &Value) -> Option<usize> {
    match *value {
        Value::I32(n) => usize::try_from(n).ok(),
        _ => None,
    }
}
