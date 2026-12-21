// TODO(ai-review): review for style and correctness
//! insta snapshots for the addressables tree/diff builders, over
//! synthetic catalogs — no binary catalog fixture needed because the
//! builders work off the parsed `AddressablesCatalog` struct.

use std::sync::Arc;

use indexmap::IndexMap;
use rabex_env::addressables::catalog::{
    AddressablesCatalog, AssemblyClass, AssetBundleRequestOptions, CatalogKey, CatalogString,
    CommonInfo, CommonInfoFlags, Hash128, ObjectInitializationData, ResourceLocation,
    SerializedObject,
};

const AB_PROVIDER: &str = "UnityEngine.ResourceManagement.ResourceProviders.AssetBundleProvider";
const BA_PROVIDER: &str = "UnityEngine.ResourceManagement.ResourceProviders.BundledAssetProvider";

fn arc(s: &str) -> Arc<String> {
    Arc::from(s.to_owned())
}

fn class(name: &str) -> AssemblyClass {
    AssemblyClass::new("Assembly-CSharp", name)
}

fn abro(bundle_name: &str, size: u32) -> AssetBundleRequestOptions {
    AssetBundleRequestOptions {
        hash: Hash128::from_u32s([0, 0, 0, 0]),
        crc: 0,
        common_info: CommonInfo {
            timeout: 0,
            redirect_limit: 0,
            retry_count: 0,
            flags: CommonInfoFlags::empty(),
        },
        bundle_name: arc(bundle_name),
        bundle_size: size,
    }
}

/// An AssetBundleProvider location for `StandaloneWindows64/<group>.bundle`;
/// its ABRO carries the stable bundle name, its primary key the file
/// name including the content hash.
fn bundle_location(group: &str, hash: &str, name: &str, size: u32) -> ResourceLocation {
    ResourceLocation {
        internal_id: arc(&format!(
            "{{UnityEngine.AddressableAssets.Addressables.RuntimePath}}\\StandaloneWindows64\\{group}.bundle"
        )),
        provider_id: arc(AB_PROVIDER),
        dependencies: Vec::new(),
        data: Some(SerializedObject {
            type_: None,
            object: Some(abro(name, size)),
        }),
        dependency_hash_code: 0,
        primary_key: arc(&format!("{group}_{hash}.bundle")),
        type_: class("IAssetBundleResource"),
    }
}

/// A BundledAssetProvider location resolving into the location with
/// index `bundle`.
fn asset_location(type_name: &str, internal_id: &str, bundle: usize) -> ResourceLocation {
    ResourceLocation {
        internal_id: arc(internal_id),
        provider_id: arc(BA_PROVIDER),
        dependencies: vec![bundle],
        data: None,
        dependency_hash_code: 0,
        primary_key: arc(internal_id),
        type_: class(type_name),
    }
}

fn catalog_key(s: &str) -> CatalogKey {
    SerializedObject {
        type_: None,
        object: Some(CatalogString {
            value: arc(s),
            separator: None,
        }),
    }
}

/// Registers locations under their key, tracking the index each
/// location got in the catalog's location table (dependencies and
/// resources refer to it).
#[derive(Default)]
struct CatalogBuilder {
    locations: Vec<ResourceLocation>,
    resources: IndexMap<CatalogKey, Vec<usize>>,
}

impl CatalogBuilder {
    fn add(&mut self, key: &str, loc: ResourceLocation) -> usize {
        let idx = self.locations.len();
        self.locations.push(loc);
        self.resources
            .entry(catalog_key(key))
            .or_default()
            .push(idx);
        idx
    }

    fn build(self) -> AddressablesCatalog {
        AddressablesCatalog {
            locator_id: arc("test"),
            build_result_hash: Some(arc("hash")),
            instance_provider_data: ObjectInitializationData {
                id: arc(""),
                object_type: class("x"),
                data: Some(arc("")),
            },
            scene_provider_data: ObjectInitializationData {
                id: arc(""),
                object_type: class("x"),
                data: Some(arc("")),
            },
            resource_provider_data: Vec::new(),
            locations: self.locations,
            resources: self.resources,
        }
    }
}

#[test]
fn tree_keys() {
    let mut cat = CatalogBuilder::default();
    let scenes_bundle = cat.add(
        "scenes_scenes_scenes/bone_03_2be02a4c3c388aa804c5e27c1c61b803.bundle",
        bundle_location(
            "scenes_scenes_scenes/bone_03",
            "2be02a4c3c388aa804c5e27c1c61b803",
            "a874959409ad38db2ca2f6d6e2e6b7c9",
            606_928,
        ),
    );
    let atlas_bundle = cat.add(
        "atlases_assets_925f32bd8c05421a3ccb60c371036f72.bundle",
        bundle_location(
            "atlases_assets",
            "925f32bd8c05421a3ccb60c371036f72",
            "94b2ee223104f6444fdf139f7d9ffc43",
            4_096,
        ),
    );
    cat.add(
        "Scenes/Bone_03",
        asset_location(
            "SceneInstance",
            "Assets/Scenes/Bone_03.unity",
            scenes_bundle,
        ),
    );
    cat.add(
        "Scenes/Hornet/Bone_03",
        asset_location(
            "SceneInstance",
            "Assets/Scenes/Hornet/Bone_03.unity",
            scenes_bundle,
        ),
    );
    cat.add(
        "AreaBone",
        asset_location(
            "SceneInstance",
            "Assets/Scenes/Bone_03.unity",
            scenes_bundle,
        ),
    );
    cat.add(
        "AreaBone",
        asset_location("TextAsset", "Assets/Text/bone.json", atlas_bundle),
    );

    let cat = cat.build();
    let view = crate::unity::addressables::view(&cat);
    let tree = crate::structured::StructuredTree {
        root: crate::unity::addressables::tree::build_root(&view, "catalog.bin"),
    };
    insta::assert_yaml_snapshot!(tree);
}

#[test]
fn diff_rebuilt_bundle_pairs_instead_of_add_remove() {
    // The same bundle (stable name) rebuilt with a different content
    // hash: bundle row + self-key row both `changed`, the self-key
    // `mod:`-paired across the differing file names. The scene key is
    // unchanged — its dependency keeps the stable name.
    let mut base = CatalogBuilder::default();
    let base_bundle = base.add(
        "scenes_scenes_scenes/bone_03_2be02a4c3c388aa804c5e27c1c61b803.bundle",
        bundle_location(
            "scenes_scenes_scenes/bone_03",
            "2be02a4c3c388aa804c5e27c1c61b803",
            "a874959409ad38db2ca2f6d6e2e6b7c9",
            100,
        ),
    );
    base.add(
        "Scenes/Bone_03",
        asset_location("SceneInstance", "Assets/Scenes/Bone_03.unity", base_bundle),
    );

    let mut target = CatalogBuilder::default();
    let target_bundle = target.add(
        "scenes_scenes_scenes/bone_03_99999999999999999999999999999999.bundle",
        bundle_location(
            "scenes_scenes_scenes/bone_03",
            "99999999999999999999999999999999",
            "a874959409ad38db2ca2f6d6e2e6b7c9",
            200,
        ),
    );
    target.add(
        "Scenes/Bone_03",
        asset_location(
            "SceneInstance",
            "Assets/Scenes/Bone_03.unity",
            target_bundle,
        ),
    );

    let base_cat = base.build();
    let target_cat = target.build();
    let base = crate::unity::addressables::view(&base_cat);
    let target = crate::unity::addressables::view(&target_cat);
    let tree =
        crate::unity::addressables::diff::build_diff_from_views(&base, &target, "catalog.bin");
    insta::assert_yaml_snapshot!(tree);
}

#[test]
fn diff_added_and_removed_keys() {
    // A scene key only in base (Added), a label only in target
    // (Removed), and one whose dependency bundle moved (changed).
    let mut base = CatalogBuilder::default();
    let base_bundle = base.add(
        "a_00000000000000000000000000000001.bundle",
        bundle_location("a", "00000000000000000000000000000001", "aaa", 10),
    );
    let _other_bundle = base.add(
        "b_00000000000000000000000000000002.bundle",
        bundle_location("b", "00000000000000000000000000000002", "bbb", 20),
    );
    base.add(
        "Scenes/OnlyBase",
        asset_location("SceneInstance", "Assets/Scenes/OnlyBase.unity", base_bundle),
    );
    base.add(
        "Scenes/Moved",
        asset_location("SceneInstance", "Assets/Scenes/Moved.unity", base_bundle),
    );

    let mut target = CatalogBuilder::default();
    let target_bundle = target.add(
        "a_00000000000000000000000000000009.bundle",
        bundle_location("a", "00000000000000000000000000000009", "aaa", 10),
    );
    let other_bundle = target.add(
        "b_00000000000000000000000000000002.bundle",
        bundle_location("b", "00000000000000000000000000000002", "bbb", 20),
    );
    target.add(
        "Scenes/OnlyTarget",
        asset_location(
            "SceneInstance",
            "Assets/Scenes/OnlyTarget.unity",
            target_bundle,
        ),
    );
    target.add(
        "Scenes/Moved",
        asset_location("SceneInstance", "Assets/Scenes/Moved.unity", other_bundle),
    );

    let base_cat = base.build();
    let target_cat = target.build();
    let base = crate::unity::addressables::view(&base_cat);
    let target = crate::unity::addressables::view(&target_cat);
    let tree =
        crate::unity::addressables::diff::build_diff_from_views(&base, &target, "catalog.bin");
    insta::assert_yaml_snapshot!(tree);
}

#[test]
fn strip_bundle_hash_takes_the_hash_from_either_side() {
    use crate::unity::addressables::strip_bundle_hash;

    let names = [
        "atlases_assets_abyss_0a1b2c3d4e5f60718293a4b5c6d7e8f9.bundle",
        "7847508b8eac42edb86c183375f47275_unitybuiltinassets.bundle",
        "dust_02.bundle",
        "catalog.bin",
    ];

    assert_eq!(
        names.map(strip_bundle_hash),
        [
            "atlases_assets_abyss",
            "unitybuiltinassets",
            "dust_02.bundle",
            "catalog.bin",
        ]
    );
}
