// TODO(ai-review): review for style and correctness
//! JSON dump of a single Unity object, with the markers from [`super::markers`] applied.

mod field_enums;
pub mod layer_masks;

use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::io::Cursor;
use std::path::Path;

use anyhow::Result;
use rabex_env::Environment;
use rabex_env::env::Data;
use rabex_env::handle::SerializedFileHandle;
use rabex_env::rabex::files::SerializedFile;
use rabex_env::rabex::files::bundlefile::{BundleFileReader, ExtractionConfig};
use rabex_env::rabex::objects::ClassId;
use rabex_env::rabex::objects::pptr::{PPtr, PathId};
use rabex_env::rabex::typetree::TypeTreeProvider;
use rabex_env::resolver::EnvResolver;
use rabex_env::unity::types::GameObject;
use serde_value::Value;

use crate::unity::game_specific::{self, playmaker};
use crate::unity::{class_label, relative_to_data_dir};

use self::layer_masks::LayerNamesSource;
use super::markers::{
    classref_marker, color_from_map, color_marker, pptr_from_map, pptr_marker, shape_marker,
};

/// Class-specific rewrites of a dump; the default renders everything as JSON.
#[derive(Default, Clone, Copy)]
pub struct DumpOptions<'a> {
    /// Decrypts TextAssets whose `m_Script` is `base64(AES-256-ECB-PKCS7(utf8))` under this key.
    pub spp_key: Option<&'a [u8]>,
    /// Resolves the enum and layer names a `PlayMakerFSM` carries as bare integers.
    pub playmaker_game: Option<&'a dyn playmaker::GameContextSource>,
    /// Name MonoBehaviour enum fields. Needs `Managed/`, which IL2CPP builds lack.
    pub field_enums: bool,
    /// Layer names of `LayerMask` fields
    pub layer_names: Option<&'a dyn LayerNamesSource>,
}

pub const MIME_JSON: &str = "application/json";
pub const MIME_PLAIN: &str = "text/plain";
/// Most of the localised language sheets are XML.
pub const MIME_XML: &str = "application/xml";

fn sniff_mime(body: &str) -> &'static str {
    let trimmed = body.trim();
    if trimmed.starts_with('<') && trimmed.ends_with('>') {
        MIME_XML
    } else {
        MIME_PLAIN
    }
}

/// One object read for dumping; [`Self::value`] may be edited before [`Self::dump`].
pub struct ReadObject<'env, R: EnvResolver, P: TypeTreeProvider> {
    file: SerializedFileHandle<'env, R, P>,
    /// Tree-id prefix of same-file pptrs: `archive:<entry>/` inside a bundle, empty otherwise.
    local_ref_prefix: String,
    path_id: PathId,
    class_id: ClassId,
    pub value: Value,
}

/// Read `path_id` of the SerializedFile at depot path `path`.
pub fn read_object<'env, R: EnvResolver, P: TypeTreeProvider>(
    env: &'env Environment<R, P>,
    data_dir: &str,
    path: &str,
    path_id: PathId,
) -> Result<ReadObject<'env, R, P>> {
    let file = env.load_serialized(relative_to_data_dir(data_dir, path))?;
    ReadObject::new(file, String::new(), path_id)
}

/// Read `path_id` of `archive_entry` in the bundle at `bundle_path`; `None` without that entry.
pub fn read_bundle_object<'env, R: EnvResolver, P: TypeTreeProvider>(
    env: &'env Environment<R, P>,
    data_dir: &str,
    bundle_path: &str,
    archive_entry: &str,
    path_id: PathId,
) -> Result<Option<ReadObject<'env, R, P>>> {
    let Some(file) = open_bundle_entry(env, data_dir, bundle_path, archive_entry)? else {
        return Ok(None);
    };
    let object = ReadObject::new(file, format!("archive:{archive_entry}/"), path_id)?;
    Ok(Some(object))
}

#[tracing::instrument(skip_all, fields(path, path_id))]
pub fn dump_object_json<R: EnvResolver, P: TypeTreeProvider>(
    env: &Environment<R, P>,
    data_dir: &str,
    path: &str,
    path_id: PathId,
    opts: DumpOptions<'_>,
) -> Result<(&'static str, String)> {
    read_object(env, data_dir, path, path_id)?.dump(data_dir, opts)
}

#[tracing::instrument(skip_all, fields(archive_entry, path_id))]
pub fn dump_bundle_object_json<R: EnvResolver, P: TypeTreeProvider>(
    env: &Environment<R, P>,
    data_dir: &str,
    bundle_path: &str,
    archive_entry: &str,
    path_id: PathId,
    opts: DumpOptions<'_>,
) -> Result<(&'static str, String)> {
    read_bundle_object(env, data_dir, bundle_path, archive_entry, path_id)?
        .ok_or_else(|| anyhow::anyhow!("entry {archive_entry} not found in bundle"))?
        .dump(data_dir, opts)
}

#[cfg(test)]
pub(crate) fn dump_object_json_from_handle<R: EnvResolver, P: TypeTreeProvider>(
    file: &SerializedFileHandle<'_, R, P>,
    data_dir: &str,
    local_ref_prefix: &str,
    path_id: PathId,
    opts: DumpOptions<'_>,
) -> Result<(&'static str, String)> {
    ReadObject::new(file.reborrow(), local_ref_prefix.to_string(), path_id)?.dump(data_dir, opts)
}

impl<'env, R: EnvResolver, P: TypeTreeProvider> ReadObject<'env, R, P> {
    pub(crate) fn class_id(&self) -> ClassId {
        self.class_id
    }

    pub(crate) fn file(&self) -> &SerializedFileHandle<'env, R, P> {
        &self.file
    }

    pub(crate) fn path_id(&self) -> PathId {
        self.path_id
    }

    pub(crate) fn file_and_value(&mut self) -> (&SerializedFileHandle<'env, R, P>, &mut Value) {
        (&self.file, &mut self.value)
    }

    pub(crate) fn new(
        file: SerializedFileHandle<'env, R, P>,
        local_ref_prefix: String,
        path_id: PathId,
    ) -> Result<Self> {
        // serde_value keeps non-UTF-8 strings as `Bytes`; serde_json::Value would fail on them.
        let object = file.object_at::<Value>(path_id)?;
        let (class_id, value) = (object.class_id(), object.read()?);
        Ok(ReadObject {
            file,
            local_ref_prefix,
            path_id,
            class_id,
            value,
        })
    }

    /// `(mime, body)`: pretty JSON, or another representation picked by [`DumpOptions`].
    pub fn dump(self, data_dir: &str, opts: DumpOptions<'_>) -> Result<(&'static str, String)> {
        let ReadObject {
            file,
            local_ref_prefix,
            path_id,
            class_id,
            mut value,
        } = self;

        if class_id == ClassId::TextAsset
            && let Some(plain) = try_decrypt_textasset(&value, opts.spp_key)
        {
            return Ok((sniff_mime(&plain), plain));
        }
        if let Some(dumped) = game_specific::try_dump(&file, class_id, path_id, opts)? {
            return Ok(dumped);
        }

        match class_id {
            ClassId::Shader => remove_shader_blobs(&mut value),
            ClassId::MonoBehaviour if opts.field_enums => {
                field_enums::annotate(&file, data_dir, path_id, &mut value)?;
            }
            _ => {}
        }
        {
            let _span = tracing::info_span!("simplify_for_dump").entered();
            simplify_for_dump(&file, data_dir, &local_ref_prefix, &mut value);
        }
        if let Some(layer_names) = opts.layer_names {
            layer_masks::annotate(&mut value, data_dir, layer_names)?;
        }
        if class_id == ClassId::MonoScript {
            link_monoscript_classname(data_dir, &mut value);
        }

        let _span = tracing::info_span!("serialize_json").entered();
        Ok((MIME_JSON, serde_json::to_string_pretty(&value)?))
    }
}

/// The programs are the shader's tree children, decoded by [`super::shader::decode_one_program`].
fn remove_shader_blobs(value: &mut Value) {
    let Value::Map(map) = value else { return };
    for key in [
        "compressedBlob",
        "offsets",
        "compressedLengths",
        "decompressedLengths",
    ] {
        map.remove(&svalue_str(key));
    }
}

/// Plaintext of a `SecurePlayerPrefs` blob in `m_Script`, if it decrypts under `key`.
fn try_decrypt_textasset(value: &Value, key: Option<&[u8]>) -> Option<String> {
    let key = key?;
    let Value::String(blob) = lookup(value, "m_Script")? else {
        return None;
    };
    super::super::secure_player_prefs::decrypt(key, blob)
}

/// Turn a MonoScript's `m_ClassName` into a `classref` marker into `Managed/<Assembly>.dll`.
fn link_monoscript_classname(data_dir: &str, value: &mut Value) {
    let Some(class_name) = lookup_str(value, "m_ClassName") else {
        return;
    };
    if class_name.is_empty() {
        return;
    }

    let assembly = lookup_str(value, "m_AssemblyName").unwrap_or_default();
    let assembly = if assembly.ends_with(".dll") {
        assembly
    } else {
        format!("{assembly}.dll")
    };
    let namespace = lookup_str(value, "m_Namespace").unwrap_or_default();
    let fqn = if namespace.is_empty() {
        class_name
    } else {
        format!("{namespace}.{class_name}")
    };

    let Value::Map(map) = value else { return };
    let file = format!("{data_dir}/Managed/{assembly}");
    let marker = classref_marker(&format!("type:{fqn}"), &fqn, &file);
    map.insert(svalue_str("m_ClassName"), svalue_str(marker));
}

pub fn dump_shader_program<R: EnvResolver, P: TypeTreeProvider>(
    env: &Environment<R, P>,
    data_dir: &str,
    path: &str,
    path_id: PathId,
    platform: u32,
    blob_index: u32,
) -> Result<(&'static str, String)> {
    let file = env.load_serialized(relative_to_data_dir(data_dir, path))?;
    decode_shader_program(&file, path_id, platform, blob_index)
}

pub fn dump_bundle_shader_program<R: EnvResolver, P: TypeTreeProvider>(
    env: &Environment<R, P>,
    data_dir: &str,
    bundle_path: &str,
    archive_entry: &str,
    path_id: PathId,
    platform: u32,
    blob_index: u32,
) -> Result<(&'static str, String)> {
    let file = open_bundle_entry(env, data_dir, bundle_path, archive_entry)?
        .ok_or_else(|| anyhow::anyhow!("entry {archive_entry} not found in bundle"))?;
    decode_shader_program(&file, path_id, platform, blob_index)
}

fn decode_shader_program<R: EnvResolver, P: TypeTreeProvider>(
    file: &SerializedFileHandle<'_, R, P>,
    path_id: PathId,
    platform: u32,
    blob_index: u32,
) -> Result<(&'static str, String)> {
    let value = file.object_at::<Value>(path_id)?.read()?;
    let version = file.env.unity_version()?.version_tuple();
    super::shader::decode_one_program(&value, platform, blob_index, version)
        .ok_or_else(|| anyhow::anyhow!("could not decode shader program {blob_index}"))
}

/// Load `archive_entry` of the bundle at `bundle_path` into the env's cache; `None` without it.
fn open_bundle_entry<'env, R: EnvResolver, P: TypeTreeProvider>(
    env: &'env Environment<R, P>,
    data_dir: &str,
    bundle_path: &str,
    archive_entry: &str,
) -> Result<Option<SerializedFileHandle<'env, R, P>>> {
    let bundle_bytes = env
        .game_files
        .read_path(Path::new(relative_to_data_dir(data_dir, bundle_path)))?;
    let unity_version = env.unity_version()?.clone();
    let bundle = BundleFileReader::from_reader(
        Cursor::new(bundle_bytes.as_ref()),
        &ExtractionConfig::default().with_fallback_unity_version(unity_version.clone()),
    )?;
    let Some(entry_bytes) = bundle.read_at(archive_entry)? else {
        return Ok(None);
    };

    let sf = SerializedFile::from_reader_with_version(
        &mut Cursor::new(entry_bytes.as_slice()),
        &unity_version,
    )?;
    Ok(Some(env.insert_cache(
        archive_entry.into(),
        sf,
        Data::InMemory(entry_bytes),
    )))
}

/// Replace a byte blob or numeric array (index buffers, vertex data, bindposes) with its length and
/// a hash of its content, so a changed element still changes the line.
fn collapse_scalar_blob(value: &mut Value) -> bool {
    const MAX: usize = 16;
    let summary = match value {
        Value::Bytes(b) if b.len() > MAX => {
            format!("<{} bytes #{:08x}>", b.len(), short_hash(value))
        }
        Value::Seq(items) if items.len() > MAX && items.iter().all(is_scalar_number) => {
            format!("<{} values #{:08x}>", items.len(), short_hash(value))
        }
        _ => return false,
    };
    *value = svalue_str(summary);
    true
}

fn short_hash(value: &Value) -> u32 {
    let mut hasher = std::hash::DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish() as u32
}

fn is_scalar_number(value: &Value) -> bool {
    matches!(
        value,
        Value::U8(_)
            | Value::U16(_)
            | Value::U32(_)
            | Value::U64(_)
            | Value::I8(_)
            | Value::I16(_)
            | Value::I32(_)
            | Value::I64(_)
            | Value::F32(_)
            | Value::F64(_)
    )
}

/// Rewrite pptrs, colors and `m_PhysicsShape` into markers, collapse blobs, and turn maps with
/// non-string keys into `[{key, value}]` lists.
pub(crate) fn simplify_for_dump<R: EnvResolver, P: TypeTreeProvider>(
    file: &SerializedFileHandle<'_, R, P>,
    data_dir: &str,
    local_ref_prefix: &str,
    value: &mut Value,
) {
    if collapse_scalar_blob(value) {
        return;
    }
    match value {
        Value::Map(map) => {
            if let Some(pptr) = pptr_from_map(map) {
                *value = qualify_pptr(file, data_dir, local_ref_prefix, pptr);
                return;
            }
            if let Some(components) = color_from_map(map) {
                *value = svalue_str(color_marker(&components));
                return;
            }
            // ScriptMapper's `m_ObjectToName` keys are pptrs: most become marker strings, but
            // unresolvable ones stay `{$target, error}` maps, so one such key flattens the map.
            let taken = std::mem::take(map);
            let mut any_non_string = false;
            for (mut k, mut v) in taken {
                simplify_for_dump(file, data_dir, local_ref_prefix, &mut k);
                if matches!(&k, Value::String(s) if s == "m_PhysicsShape")
                    && let Some(marker) = physics_shape_marker(&v)
                {
                    v = svalue_str(marker);
                }
                // A null pptr key became `Value::Unit`, which JSON can't use as a key.
                if matches!(k, Value::Unit) {
                    k = svalue_str(pptr_marker("", "", "", ""));
                }
                simplify_for_dump(file, data_dir, local_ref_prefix, &mut v);
                if !matches!(k, Value::String(_)) {
                    any_non_string = true;
                }
                map.insert(k, v);
            }
            if any_non_string {
                let taken = std::mem::take(map);
                let pairs: Vec<Value> = taken
                    .into_iter()
                    .map(|(k, v)| {
                        let mut pair = BTreeMap::new();
                        pair.insert(svalue_str("key"), k);
                        pair.insert(svalue_str("value"), v);
                        Value::Map(pair)
                    })
                    .collect();
                *value = Value::Seq(pairs);
            }
        }
        Value::Seq(items) => {
            for v in items {
                simplify_for_dump(file, data_dir, local_ref_prefix, v);
            }
        }
        Value::Newtype(inner) => simplify_for_dump(file, data_dir, local_ref_prefix, inner),
        Value::Option(Some(inner)) => {
            simplify_for_dump(file, data_dir, local_ref_prefix, inner);
        }
        _ => {}
    }
}

/// A `pptr` marker; `Value::Unit` for a null pptr, a `{$target, error}` map if it doesn't resolve.
fn qualify_pptr<R: EnvResolver, P: TypeTreeProvider>(
    file: &SerializedFileHandle<'_, R, P>,
    data_dir: &str,
    local_ref_prefix: &str,
    pptr: PPtr,
) -> Value {
    let Some(pptr) = pptr.optional() else {
        return Value::Unit;
    };
    let obj = match file.deref(pptr.typed::<Value>()) {
        Ok(o) => o,
        Err(e) => {
            let reason = format!("{e:#}");
            tracing::warn!(pptr = ?pptr, %reason, "qualify_pptr deref failed");
            return pptr_placeholder(pptr, &reason);
        }
    };
    let class_id_raw = obj.class_id();
    let class_id = class_label(&obj.file, class_id_raw, pptr.m_PathID);
    let data = obj.read().ok();
    let target = data
        .as_ref()
        .map(|data| display_name(&obj, data))
        .unwrap_or_else(|| "(unreadable)".to_string());

    // A Transform has no tree row of its own, so link to its GameObject's row.
    let ref_pid = if class_id_raw == ClassId::Transform {
        data.as_ref()
            .and_then(|data| lookup(data, "m_GameObject"))
            .and_then(as_pptr)
            .and_then(|p| p.optional())
            .map(|p| p.m_PathID)
            .unwrap_or(pptr.m_PathID)
    } else {
        pptr.m_PathID
    };

    let (file_part, ref_part) = if pptr.is_local() {
        (String::new(), format!("{local_ref_prefix}obj:{ref_pid}"))
    } else {
        let raw_name = pptr
            .file_identifier(file.file)
            .map(|ext| ext.pathName.clone())
            .unwrap_or_default();
        external_target(file.env, data_dir, &raw_name, ref_pid)
    };
    svalue_str(pptr_marker(&ref_part, &target, &class_id, &file_part))
}

/// `(depot path, tree-row id)` of an external pptr target. An addressables CAB
/// (`archive:/<bundle>/<file>`) without a known bundle keeps its raw name, a visibly wrong path.
fn external_target<R: EnvResolver, P: TypeTreeProvider>(
    env: &rabex_env::Environment<R, P>,
    data_dir: &str,
    raw_name: &str,
    path_id: PathId,
) -> (String, String) {
    use rabex_env::addressables::ArchivePath;

    let bare_ref = format!("obj:{path_id}");

    let Some(archive) = ArchivePath::try_parse(Path::new(raw_name)).ok().flatten() else {
        return (external_to_depot_path(data_dir, raw_name), bare_ref);
    };

    let aa_build = env.addressables_build_folder().ok().flatten();
    let bundle_rel = crate::unity::addressables::cab_bundle(env, archive.bundle)
        .ok()
        .flatten();
    let (Some(aa_build), Some(bundle_rel)) = (aa_build, bundle_rel) else {
        return (external_to_depot_path(data_dir, raw_name), bare_ref);
    };

    let depot_path = format!("{data_dir}/{}/{}", aa_build.display(), bundle_rel.display());
    (
        depot_path,
        format!("archive:{}/obj:{path_id}", archive.file),
    )
}

/// Depot path of an external file name; `Library/unity default resources` lives under
/// `<DataDir>/Resources/`, like in rabex-env-steam-depot-vfs.
fn external_to_depot_path(data_dir: &str, name: &str) -> String {
    if let Some(rest) = name.strip_prefix("Library/") {
        format!("{data_dir}/Resources/{rest}")
    } else {
        format!("{data_dir}/{name}")
    }
}

fn pptr_placeholder(pptr: PPtr, reason: &str) -> Value {
    let mut map = BTreeMap::new();
    map.insert(
        svalue_str("$target"),
        svalue_str(format!(
            "PPtr<file={:?},path={}>",
            pptr.m_FileID, pptr.m_PathID
        )),
    );
    map.insert(svalue_str("error"), svalue_str(reason));
    Value::Map(map)
}

/// `Foo`, `/Player/Hand`, or `'Foo' on /Player/Hand` from `m_Name` and the GameObject path.
fn display_name<R: EnvResolver, P: TypeTreeProvider>(
    object: &rabex_env::handle::ObjectRefHandle<'_, Value, R, P>,
    val: &Value,
) -> String {
    let m_name = lookup_str(val, "m_Name").unwrap_or_default();
    // A failure here degrades the label to a bare PathID, so it is logged.
    let go_path = lookup(val, "m_GameObject")
        .and_then(as_pptr)
        .and_then(|p| p.optional())
        .and_then(|p| {
            match object.file.deref_optional(p.typed::<GameObject>()) {
                Ok(Some(go)) => Some(go),
                Ok(None) => {
                    tracing::warn!(path_id = ?object.path_id(), "display_name: m_GameObject deref returned None");
                    None
                }
                Err(err) => {
                    tracing::warn!(path_id = ?object.path_id(), reason = format!("{err:#}"), "display_name: m_GameObject deref failed");
                    None
                }
            }
        })
        .and_then(|go| match go.path() {
            Ok(path) => Some(path),
            Err(err) => {
                tracing::warn!(path_id = ?object.path_id(), reason = format!("{err:#}"), "display_name: gameobject path() failed");
                None
            }
        });

    match (m_name.is_empty(), go_path) {
        (false, Some(path)) => format!("'{m_name}' on {path}"),
        (false, None) => m_name,
        (true, Some(path)) if !path.is_empty() => path,
        (true, _) => format!("PathID={}", object.path_id()),
    }
}

fn lookup<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    let Value::Map(map) = v else {
        return None;
    };
    map.get(&svalue_str(key))
}

fn lookup_str(v: &Value, key: &str) -> Option<String> {
    match lookup(v, key)? {
        Value::String(s) => Some(s.clone()),
        _ => None,
    }
}

fn as_pptr(v: &Value) -> Option<PPtr> {
    let Value::Map(map) = v else {
        return None;
    };
    pptr_from_map(map)
}

fn svalue_str(s: impl Into<String>) -> Value {
    Value::String(s.into())
}

/// `shape` marker of a sprite's `m_PhysicsShape`, a list of polygons of `{x, y}` points.
fn physics_shape_marker(value: &Value) -> Option<String> {
    let Value::Seq(polygons) = value else {
        return None;
    };
    let polygons: Option<Vec<Vec<(f32, f32)>>> = polygons
        .iter()
        .map(|poly| match poly {
            Value::Seq(points) => points.iter().map(point_xy).collect(),
            _ => None,
        })
        .collect();
    let polygons = polygons?;
    if polygons.iter().all(Vec::is_empty) {
        return None;
    }
    Some(shape_marker(&polygons))
}

fn point_xy(v: &Value) -> Option<(f32, f32)> {
    let Value::Map(map) = v else { return None };
    let x = as_f32(map.get(&svalue_str("x"))?)?;
    let y = as_f32(map.get(&svalue_str("y"))?)?;
    Some((x, y))
}

fn as_f32(v: &Value) -> Option<f32> {
    match v {
        Value::F32(f) => Some(*f),
        Value::F64(f) => Some(*f as f32),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(x: f32, y: f32) -> Value {
        let mut m = BTreeMap::new();
        m.insert(svalue_str("x"), Value::F32(x));
        m.insert(svalue_str("y"), Value::F32(y));
        Value::Map(m)
    }

    #[test]
    fn physics_shape_marker_from_polygons() {
        let shape = Value::Seq(vec![Value::Seq(vec![point(0.0, 1.0), point(2.0, 3.0)])]);
        assert_eq!(
            physics_shape_marker(&shape).as_deref(),
            Some("__MARK__shape\u{241e}0,1;2,3")
        );
    }

    #[test]
    fn physics_shape_marker_rejects_empty_and_wrong_shapes() {
        assert!(physics_shape_marker(&Value::Seq(vec![])).is_none());
        assert!(physics_shape_marker(&Value::Seq(vec![Value::Seq(vec![])])).is_none());
        assert!(physics_shape_marker(&svalue_str("nope")).is_none());
        // A list of non-point maps is not a shape.
        let mut m = BTreeMap::new();
        m.insert(svalue_str("foo"), Value::F32(1.0));
        assert!(physics_shape_marker(&Value::Seq(vec![Value::Seq(vec![Value::Map(m)])])).is_none());
    }

    #[test]
    fn collapsed_arrays_differ_when_an_element_differs() {
        let sprite_ids = |changed: i32| {
            let mut ids: Vec<Value> = (0..1024).map(|_| Value::I32(0)).collect();
            ids[533] = Value::I32(changed);
            Value::Seq(ids)
        };
        let collapsed = |mut value: Value| {
            assert!(collapse_scalar_blob(&mut value));
            value
        };

        assert_eq!(collapsed(sprite_ids(0)), collapsed(sprite_ids(0)));
        assert_ne!(collapsed(sprite_ids(0)), collapsed(sprite_ids(-1)));
    }
}
