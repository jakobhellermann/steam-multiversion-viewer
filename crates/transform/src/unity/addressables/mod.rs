// TODO(ai-review): review for style and correctness
//! Addressables content catalog (`StreamingAssets/aa/catalog.bin`): the
//! map from keys (addresses, labels, GUIDs, bundle file names) to
//! resource locations, plus one `AssetBundleProvider` location per
//! bundle. Tree/diff builders work off the parsed catalog; per-node
//! content is dumped as JSON by [`dump_key_json`].

mod diff;
mod tree;

pub use diff::build_diff;
pub use tree::build_tree;

#[cfg(test)]
mod test;

use std::collections::BTreeMap;
use std::io::Cursor;
use std::path::Path;

use anyhow::{Context as _, Result};
use rabex_env::Environment;
use rabex_env::addressables::ArchivePath;
use rabex_env::addressables::catalog::{
    AddressablesCatalog, AssetBundleRequestOptions, ResourceLocation, resource_providers,
};
use rabex_env::rabex::typetree::TypeTreeProvider;
use rabex_env::resolver::EnvResolver;

use crate::structured::Node;

/// Nest a key leaf under its `/` path prefix, creating `key-group`
/// nodes on the way (`Scenes/Peak_07` nests under `Scenes`; keys
/// without `/` land at the top level).
pub(crate) fn insert_key_group(children: &mut Vec<Node>, key: &str, leaf: Node) {
    let segments: Vec<&str> = key.split('/').collect();
    let mut children = children;
    for i in 0..segments.len().saturating_sub(1) {
        let prefix = segments[..=i].join("/");
        let existing = children
            .iter()
            .position(|c| c.kind == "key-group" && c.label == prefix);
        children = match existing {
            Some(idx) => &mut children[idx].children,
            None => {
                children.push(Node {
                    id: format!("key-group:{prefix}"),
                    label: prefix.to_string(),
                    kind: "key-group".to_string(),
                    badge: None,
                    default_collapsed: true,
                    children: Vec::new(),
                    ..Default::default()
                });
                let group = children.last_mut().expect("group just pushed");
                &mut group.children
            }
        };
    }
    children.push(leaf);
}

/// Leaf count per `key-group` subtree, for badges.
pub(crate) fn count_leaves(node: &Node) -> usize {
    if node.kind != "key-group" {
        return 1;
    }
    node.children.iter().map(count_leaves).sum()
}

/// `key:<…>` node id → the catalog key.
pub fn parse_key_node_id(id: &str) -> Option<&str> {
    id.strip_prefix("key:")
}

pub(crate) fn parse_catalog(bytes: &[u8]) -> Result<AddressablesCatalog> {
    AddressablesCatalog::from_reader(Cursor::new(bytes)).context("parsing addressables catalog")
}

/// Keys with their locations (as indices into the catalog's location
/// table), sorted. Keys whose locations are all `AssetBundleProvider`
/// are the bundles' own self-references (their key is the hash-suffixed
/// file name).
pub(crate) struct CatalogView<'a> {
    locations: &'a [ResourceLocation],
    pub keys: BTreeMap<String, Vec<usize>>,
}

impl<'a> CatalogView<'a> {
    /// The catalog's location table, for resolving the indices kept in
    /// keys and dependencies.
    pub(crate) fn all_locations(&self) -> &'a [ResourceLocation] {
        self.locations
    }

    /// The resolved locations behind a key.
    pub(crate) fn key_locations(&self, key: &str) -> Vec<&'a ResourceLocation> {
        self.keys
            .get(key)
            .map(|idxs| idxs.iter().map(|&i| &self.locations[i]).collect())
            .unwrap_or_default()
    }
}

pub(crate) fn view(catalog: &AddressablesCatalog) -> CatalogView<'_> {
    let keys = catalog
        .resources
        .iter()
        .map(|(k, v)| (k.as_str().to_string(), v.clone()))
        .collect();
    CatalogView {
        locations: &catalog.locations,
        keys,
    }
}

/// A location's `AssetBundleRequestOptions`, when the location is a bundle.
pub(crate) fn bundle_of(loc: &ResourceLocation) -> Option<&AssetBundleRequestOptions> {
    if loc.provider_id.as_ref() == resource_providers::ASSET_BUNDLE {
        loc.abro()
    } else {
        None
    }
}

/// The bundle containing a (non-bundle) location: its first
/// `AssetBundleProvider` dependency.
pub(crate) fn containing_bundle<'a>(
    loc: &ResourceLocation,
    locations: &'a [ResourceLocation],
) -> Option<&'a ResourceLocation> {
    loc.dependencies
        .iter()
        .filter_map(|&i| locations.get(i))
        .find(|dep| dep.provider_id.as_ref() == resource_providers::ASSET_BUNDLE)
}

/// The location and bundle options behind a bundle self-reference key.
pub(crate) fn self_bundle<'a>(
    locations: &[&'a ResourceLocation],
) -> Option<(&'a ResourceLocation, &'a AssetBundleRequestOptions)> {
    locations
        .iter()
        .copied()
        .find_map(|loc| bundle_of(loc).map(|abro| (loc, abro)))
}

/// Signature of what a key resolves to: provider, internal id, type,
/// and the dependency bundles' stable names — file-name hash churn
/// stays outside it.
pub(crate) fn location_signature(loc: &ResourceLocation, locations: &[ResourceLocation]) -> String {
    let deps = loc
        .dependencies
        .iter()
        .filter_map(|&i| locations.get(i))
        .map(|dep| match bundle_of(dep) {
            Some(abro) => abro.bundle_name.to_string(),
            None => dep.internal_id.to_string(),
        })
        .collect::<Vec<_>>();
    format!(
        "{}|{}|{}|{}",
        loc.provider_name(),
        loc.internal_id,
        loc.type_.class_name(),
        deps.join(",")
    )
}

const RUNTIME_PATH: &str = "{UnityEngine.AddressableAssets.Addressables.RuntimePath}";

/// Bundle label: the hash-stripped file name from the location's
/// primary key.
pub(crate) fn bundle_label(loc: &ResourceLocation) -> String {
    strip_bundle_hash(&loc.primary_key)
}

/// internal_id → data-dir-relative file path: replaces the RuntimePath
/// placeholder with `StreamingAssets/aa` and normalizes `\` to `/`.
pub(crate) fn runtime_file_path(internal_id: &str) -> String {
    internal_id
        .replace(RUNTIME_PATH, "StreamingAssets/aa")
        .replace('\\', "/")
}

/// Bundle file name without its build hash: `<group>_<hash32>.bundle` and Unity's built-in
/// `<hash32>_unitybuiltinassets.bundle` become `<group>` and `unitybuiltinassets`.
pub(crate) fn strip_bundle_hash(file_name: &str) -> String {
    let Some(stem) = file_name.strip_suffix(".bundle") else {
        return file_name.to_owned();
    };
    if let Some((group, hash)) = stem.rsplit_once('_')
        && is_hash32(hash)
    {
        return group.to_owned();
    }
    if let Some((hash, name)) = stem.split_once('_')
        && is_hash32(hash)
    {
        return name.to_owned();
    }
    file_name.to_owned()
}

/// `path` with [`strip_bundle_hash`] applied to its file name: the same bundle across rebuilds.
pub(crate) fn without_bundle_hash(path: &str) -> String {
    match path.rsplit_once('/') {
        Some((dir, name)) => format!("{dir}/{}", strip_bundle_hash(name)),
        None => strip_bundle_hash(path),
    }
}

/// An external file's name with an addressables CAB replaced by its hash-free bundle path. A rebuild
/// changes the CAB name together with the bundle hash; the suffix keeps a scene's `.sharedAssets` apart.
pub(crate) fn external_file_key<R: EnvResolver, P: TypeTreeProvider>(
    env: &Environment<R, P>,
    path_name: &str,
) -> Option<String> {
    let Some(archive) = ArchivePath::try_parse(Path::new(path_name)).ok()? else {
        return Some(path_name.to_owned());
    };
    let bundle = cab_bundle(env, archive.bundle).ok()??;
    let entry = archive
        .file
        .strip_prefix(archive.bundle)
        .unwrap_or(archive.file);
    Some(format!("{}{entry}", without_bundle_hash(bundle.to_str()?)))
}

/// The bundle holding the archive `cab`, relative to the addressables build folder.
pub(crate) fn cab_bundle<'env, R: EnvResolver, P: TypeTreeProvider>(
    env: &'env Environment<R, P>,
    cab: &str,
) -> Result<Option<&'env Path>> {
    Ok(env
        .addressables()?
        .and_then(|addressables| addressables.cab_to_bundle.get(cab))
        .map(|bundle| bundle.as_path()))
}

fn is_hash32(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// JSON body for `key:<key>` nodes: the key's locations with their
/// resolved dependency bundles. For a bundle's self-reference key, the
/// reverse index joins: the keys whose locations resolve into this
/// bundle.
pub fn dump_key_json(bytes: &[u8], key: &str) -> Result<String> {
    let catalog = parse_catalog(bytes)?;
    let locations = catalog
        .resources
        .iter()
        .find(|(k, _)| k.as_str() == key)
        .map(|(_, v)| v)
        .with_context(|| format!("key not in catalog: {key}"))?;
    let locations: Vec<&ResourceLocation> =
        locations.iter().map(|&i| &catalog.locations[i]).collect();
    let mut body = serde_json::json!({
        "key": key,
        "locations": locations
            .iter()
            .map(|l| location_json(l, &catalog.locations))
            .collect::<Vec<_>>(),
    });
    if let Some((_, abro)) = self_bundle(&locations) {
        body["resident_keys"] = serde_json::json!(bundle_residents(&catalog, &abro.bundle_name));
    }
    Ok(serde_json::to_string_pretty(&body)?)
}

/// Keys whose locations resolve directly into the bundle `bundle_name`.
fn bundle_residents(catalog: &AddressablesCatalog, bundle_name: &str) -> Vec<String> {
    catalog
        .resources
        .iter()
        .filter(|(_, indices)| {
            indices.iter().any(|&i| {
                containing_bundle(&catalog.locations[i], &catalog.locations).is_some_and(|b| {
                    bundle_of(b).is_some_and(|abro| abro.bundle_name.as_str() == bundle_name)
                })
            })
        })
        .map(|(key, _)| key.as_str().to_string())
        .collect()
}

fn location_json(loc: &ResourceLocation, locations: &[ResourceLocation]) -> serde_json::Value {
    serde_json::json!({
        "provider": loc.provider_name(),
        "type": loc.type_.class_name(),
        "internal_id": runtime_file_path(&loc.internal_id),
        "dependencies": loc
            .dependencies
            .iter()
            .filter_map(|&i| locations.get(i))
            .map(dependency_label)
            .collect::<Vec<_>>(),
        "bundle": bundle_of(loc).map(|abro| serde_json::json!({
            "name": abro.bundle_name.as_str(),
            "size": abro.bundle_size,
            "crc": abro.crc,
        })),
    })
}

fn dependency_label(dep: &ResourceLocation) -> String {
    if bundle_of(dep).is_some() {
        bundle_label(dep)
    } else {
        dep.internal_id.to_string()
    }
}
