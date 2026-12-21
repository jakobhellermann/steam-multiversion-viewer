// TODO(ai-review): review for style and correctness
//! Per-node content for the structured diff tree, fetched lazily per row.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::response::{IntoResponse as _, Response};
use bytes::Bytes;
use camino::Utf8Path;
use serde::Deserialize;
use transform::diff::{DiffInput, LineIndex, unified_diff_keyed};
use transform::structured::{DiffSide, NodeContent};

use crate::http::ApiError;
use crate::state::{AppState, Snapshot};
use crate::steam::{AppId, DepotId, ManifestId};
#[cfg(feature = "unity")]
use {
    crate::platform_paths::resolve_path,
    crate::state::manifest_cache::{ManifestScratch, ReadObject, UnityScratch},
    rabex_env::rabex::objects::pptr::PathId,
    transform::unity::serializedfile::diff::pair::prepare,
};

use super::dll_side_bytes;
use crate::routes::Result;
use crate::routes::diff::{default_branch, diff_label};
use crate::routes::dll_links::{self, ByteLink};

/// Query of the per-node structured-diff endpoint.
#[derive(Deserialize, utoipa::IntoParams)]
pub struct StructuredDiffNodeQuery {
    pub path: String,
    #[serde(default = "default_branch")]
    pub branch: String,
    pub target_depot_id: DepotId,
    pub target_manifest_id: ManifestId,
    #[serde(default = "default_branch")]
    pub target_branch: String,
    /// Diff tree row id, parsed per side by [`split_diff_id`].
    pub node_id: String,
}

/// Structured tree diff node content
///
/// Unified diff of both sides' dumps, as `/file/diff` renders it; the lone side's dump for an added/removed node.
#[utoipa::path(
    get,
    path = "/api/apps/{appid}/depots/{depot_id}/manifests/{manifest_id}/file/structured-diff/node",
    tag = "diff",
    params(StructuredDiffNodeQuery),
    responses(
        (
            status = 200,
            description = "Unified diff text, or one side's body for added/removed nodes",
            body = NodeContent,
        ),
        (status = 415, description = "File has no structured representation")
    )
)]
#[tracing::instrument(skip_all, fields(path = %q.path))]
pub async fn manifest_file_structured_diff_node(
    State(state): State<AppState>,
    Path((appid, depot_id, manifest_id)): Path<(AppId, DepotId, ManifestId)>,
    Query(q): Query<StructuredDiffNodeQuery>,
) -> Result<(crate::http::ImmutableCache, Response)> {
    use transform::Transformer;

    state.steam().await?; // 401 if not logged in
    let kind = transform::tools::transformer_for(&q.path, None);
    let supported = match kind {
        Some(Transformer::Dll) => true,
        #[cfg(feature = "unity")]
        Some(
            Transformer::UnitySerialized
            | Transformer::UnityBundle
            | Transformer::AddressablesCatalog,
        ) => true,
        _ => false,
    };
    if !supported {
        return Err(ApiError::unsupported_media_type(format!(
            "structured diff not supported for: {}",
            q.path
        )));
    }

    if matches!(kind, Some(Transformer::Dll)) {
        return dll_node_body(&state, appid, depot_id, manifest_id, &q).await;
    }

    #[cfg(feature = "unity")]
    if matches!(kind, Some(Transformer::AddressablesCatalog)) {
        return addressables_node_body(&state, appid, depot_id, manifest_id, &q).await;
    }

    #[cfg(feature = "unity")]
    {
        let bundle = matches!(kind, Some(Transformer::UnityBundle));
        return unity_node_body(&state, appid, depot_id, manifest_id, &q, bundle).await;
    }

    #[cfg(not(feature = "unity"))]
    unreachable!("non-Dll variants filtered out above when unity is disabled")
}

/// Per-node body of a Dll type (`type:<FQN>` ids), decompiled via `ilspycmd -t`.
async fn dll_node_body(
    state: &AppState,
    appid: AppId,
    depot_id: DepotId,
    manifest_id: ManifestId,
    q: &StructuredDiffNodeQuery,
) -> Result<(crate::http::ImmutableCache, Response)> {
    fn parse_type_id(id: &str) -> Option<&str> {
        id.strip_prefix("type:")
    }
    let (base_inner, target_inner) = split_diff_id(&q.node_id);
    let base_type = base_inner.and_then(parse_type_id);
    let target_type = target_inner.and_then(parse_type_id);
    if base_type.is_none() && target_type.is_none() {
        return Err(ApiError::bad_request(format!(
            "structured-diff/node: id has no body: {}",
            q.node_id
        )));
    }

    let cfg = state.config.load();
    let store_root = cfg.store_root.clone();

    let (base_side, target_side) = tokio::try_join!(
        open_dll_side(
            state,
            appid,
            depot_id,
            manifest_id,
            &q.branch,
            &q.path,
            base_type.is_some()
        ),
        open_dll_side(
            state,
            appid,
            q.target_depot_id,
            q.target_manifest_id,
            &q.target_branch,
            &q.path,
            target_type.is_some(),
        ),
    )?;

    let dump = async |type_name: Option<&str>, side: Option<&DllSide>| match type_name.zip(side) {
        Some((type_name, side)) => dll_side_dump(&store_root, side, &q.path, type_name)
            .await
            .map(Some),
        None => Ok(None),
    };
    let (base_text, target_text) = tokio::try_join!(
        dump(base_type, base_side.as_ref()),
        dump(target_type, target_side.as_ref())
    )?;

    let creation_time = |side: &Option<DllSide>| side.as_ref().map_or(0, |s| s.creation_time);
    let base_label = diff_label(depot_id, manifest_id, creation_time(&base_side));
    let target_label = diff_label(
        q.target_depot_id,
        q.target_manifest_id,
        creation_time(&target_side),
    );
    let body = node_body_response(base_text, target_text, &base_label, &target_label).ok_or_else(
        || ApiError::bad_request("structured-diff/node could not resolve either side"),
    )?;
    Ok((crate::http::ImmutableCache, body))
}

/// Per-node body of an addressables catalog key (`key:<…>` ids).
#[cfg(feature = "unity")]
async fn addressables_node_body(
    state: &AppState,
    appid: AppId,
    depot_id: DepotId,
    manifest_id: ManifestId,
    q: &StructuredDiffNodeQuery,
) -> Result<(crate::http::ImmutableCache, Response)> {
    enum DumpTarget {
        Key(String),
    }
    fn parse_target(id: &str) -> Option<DumpTarget> {
        transform::unity::addressables::parse_key_node_id(id)
            .map(|key| DumpTarget::Key(key.to_owned()))
    }

    let (base_inner, target_inner) = split_diff_id(&q.node_id);
    let base_target = base_inner.and_then(parse_target);
    let target_target = target_inner.and_then(parse_target);
    if base_target.is_none() && target_target.is_none() {
        return Err(ApiError::bad_request(format!(
            "addressables structured-diff/node: id has no body: {}",
            q.node_id
        )));
    }

    let (base_snap, target_snap) = tokio::try_join!(
        open_node_snapshot(
            state,
            appid,
            depot_id,
            manifest_id,
            &q.branch,
            base_target.is_some()
        ),
        open_node_snapshot(
            state,
            appid,
            q.target_depot_id,
            q.target_manifest_id,
            &q.target_branch,
            target_target.is_some(),
        ),
    )?;
    let base_ct = base_snap
        .as_ref()
        .map(|s| s.manifest().creation_time)
        .unwrap_or(0);
    let target_ct = target_snap
        .as_ref()
        .map(|s| s.manifest().creation_time)
        .unwrap_or(0);

    let base_bytes = match (&base_snap, &base_target) {
        (Some(snap), Some(_)) => Some(
            snap.read_full(&resolve_path(snap.manifest(), &q.path))
                .await?
                .to_vec(),
        ),
        _ => None,
    };
    let target_bytes = match (&target_snap, &target_target) {
        (Some(snap), Some(_)) => Some(
            snap.read_full(&resolve_path(snap.manifest(), &q.path))
                .await?
                .to_vec(),
        ),
        _ => None,
    };

    let (base_text, target_text) = tokio::task::spawn_blocking(move || {
        let dump = |bytes: Option<Vec<u8>>, target: Option<DumpTarget>| {
            bytes.zip(target).map(|(bytes, target)| {
                let text = match target {
                    DumpTarget::Key(key) => {
                        transform::unity::addressables::dump_key_json(&bytes, &key)?
                    }
                };
                anyhow::Ok(Dumped::plain("application/json", text))
            })
        };
        (
            dump(base_bytes, base_target),
            dump(target_bytes, target_target),
        )
    })
    .await
    .map_err(|e| ApiError::internal(format!("structured-diff/node task panicked: {e}")))?;

    let base_text = base_text
        .transpose()
        .map_err(|e| ApiError::internal(e.to_string()))?;
    let target_text = target_text
        .transpose()
        .map_err(|e| ApiError::internal(e.to_string()))?;

    let base_label = diff_label(depot_id, manifest_id, base_ct);
    let target_label = diff_label(q.target_depot_id, q.target_manifest_id, target_ct);
    let body = node_body_response(base_text, target_text, &base_label, &target_label).ok_or_else(
        || {
            ApiError::bad_request(format!(
                "addressables structured-diff/node could not resolve any side: {}",
                q.node_id
            ))
        },
    )?;
    Ok((crate::http::ImmutableCache, body))
}

/// Per-node body of a unity object, in a bundle (`archive:<entry>/…` ids) or a SerializedFile.
#[cfg(feature = "unity")]
async fn unity_node_body(
    state: &AppState,
    appid: AppId,
    depot_id: DepotId,
    manifest_id: ManifestId,
    q: &StructuredDiffNodeQuery,
    bundle: bool,
) -> Result<(crate::http::ImmutableCache, Response)> {
    let (base_object, target_object) = if bundle {
        parse_bundle_node_id(&q.node_id)
    } else {
        let (base, target) = split_diff_id(&q.node_id);
        let to_ref = |id| {
            transform::unity::serializedfile::tree::parse_object_node_id(id)
                .map(UnityObjectRef::Serialized)
        };
        (base.and_then(to_ref), target.and_then(to_ref))
    };
    if base_object.is_none() && target_object.is_none() {
        return Err(ApiError::bad_request(format!(
            "structured-diff/node: id has no object: {}",
            q.node_id
        )));
    }

    let (base_side, target_side) = tokio::try_join!(
        open_unity_side(
            state,
            appid,
            depot_id,
            manifest_id,
            &q.branch,
            &q.path,
            base_object
        ),
        open_unity_side(
            state,
            appid,
            q.target_depot_id,
            q.target_manifest_id,
            &q.target_branch,
            &q.path,
            target_object,
        ),
    )?;
    let creation_time = |side: &Option<UnitySide>| side.as_ref().map_or(0, |s| s.creation_time);
    let base_label = diff_label(depot_id, manifest_id, creation_time(&base_side));
    let target_label = diff_label(
        q.target_depot_id,
        q.target_manifest_id,
        creation_time(&target_side),
    );

    let (base_text, target_text) = tokio::task::spawn_blocking(move || {
        dump_unity_pair(base_side.as_ref(), target_side.as_ref())
    })
    .await
    .map_err(|e| ApiError::internal(format!("structured-diff/node task panicked: {e}")))?
    .map_err(|e| ApiError::internal(format!("{e:#}")))?;

    let body = node_body_response(base_text, target_text, &base_label, &target_label).ok_or_else(
        || {
            ApiError::bad_request(format!(
                "structured-diff/node: neither side has the object: {}",
                q.node_id
            ))
        },
    )?;
    Ok((crate::http::ImmutableCache, body))
}

#[cfg(feature = "unity")]
#[derive(Debug, PartialEq)]
enum UnityObjectRef {
    Serialized(PathId),
    /// Rows of a one-sided archive entry have no `base:`/`target:`; one bundle lacks `entry`.
    Bundle {
        entry: String,
        path_id: PathId,
    },
}

/// One side of a unity node: the manifest's unity scratch and the object to dump there.
#[cfg(feature = "unity")]
struct UnitySide {
    scratch: Arc<ManifestScratch>,
    data_dir: String,
    /// Depot path of the SerializedFile or bundle on this side.
    path: String,
    creation_time: u32,
    object: UnityObjectRef,
}

#[cfg(feature = "unity")]
async fn open_unity_side(
    state: &AppState,
    appid: AppId,
    depot_id: DepotId,
    manifest_id: ManifestId,
    branch: &str,
    path: &str,
    object: Option<UnityObjectRef>,
) -> Result<Option<UnitySide>> {
    let Some(object) = object else {
        return Ok(None);
    };
    let snap = Arc::new(
        state
            .open_manifest(appid, depot_id, manifest_id, branch)
            .await?,
    );
    let creation_time = snap.manifest().creation_time;
    let path = resolve_path(snap.manifest(), path);
    let (scratch, data_dir) =
        crate::routes::unity::scratch_side(state, appid, depot_id, manifest_id, branch, snap)?;
    Ok(Some(UnitySide {
        scratch,
        data_dir,
        path,
        creation_time,
        object,
    }))
}

#[cfg(feature = "unity")]
impl UnitySide {
    fn unity(&self) -> &UnityScratch {
        self.scratch
            .unity_already_initialized()
            .expect("scratch_side initialised the unity scratch")
    }

    fn read(&self) -> anyhow::Result<Option<ReadObject<'_>>> {
        use transform::unity::serializedfile::dump_value::{read_bundle_object, read_object};

        let env = &self.unity().env;
        match &self.object {
            UnityObjectRef::Serialized(path_id) => {
                read_object(env, &self.data_dir, &self.path, *path_id).map(Some)
            }
            UnityObjectRef::Bundle { entry, path_id } => {
                read_bundle_object(env, &self.data_dir, &self.path, entry, *path_id)
            }
        }
    }

    fn dump(&self, object: ReadObject<'_>) -> anyhow::Result<Dumped> {
        let (mime, text) = object.dump(&self.data_dir, self.unity().dump_options()?)?;
        Ok(Dumped::unity(mime, text))
    }
}

/// Read both sides, then dump them as a game-specific pair or [`prepare`]d and each on its own.
#[cfg(feature = "unity")]
fn dump_unity_pair(
    base: Option<&UnitySide>,
    target: Option<&UnitySide>,
) -> anyhow::Result<(Option<Dumped>, Option<Dumped>)> {
    let mut base_object = base.map(UnitySide::read).transpose()?.flatten();
    let mut target_object = target.map(UnitySide::read).transpose()?.flatten();

    if let (Some(base), Some(target), Some(base_object), Some(target_object)) =
        (base, target, &mut base_object, &mut target_object)
    {
        let pair = transform::unity::game_specific::try_dump_pair(
            base_object,
            base.unity().dump_options()?,
            target_object,
            target.unity().dump_options()?,
        )?;
        if let Some(pair) = pair {
            return Ok((
                Some(Dumped::unity(pair.mime, pair.base)),
                Some(Dumped::unity(pair.mime, pair.target)),
            ));
        }
        prepare(base_object, target_object)?;
    }

    let dump = |side: Option<&UnitySide>, object: Option<ReadObject<'_>>| {
        side.zip(object)
            .map(|(side, object)| side.dump(object))
            .transpose()
    };
    Ok((dump(base, base_object)?, dump(target, target_object)?))
}

/// MIME type of a decompiled C# body.
const MIME_CSHARP: &str = "text/x-csharp";

/// One side of a Dll node; `sha` keys the decompile cache.
struct DllSide {
    snap: Arc<Snapshot>,
    bytes: Bytes,
    sha: [u8; 20],
    creation_time: u32,
    refs: Option<camino::Utf8PathBuf>,
}

/// Decompile `type_name` on one side, linking the types it names within that side's manifest.
async fn dll_side_dump(
    store_root: &Utf8Path,
    side: &DllSide,
    path: &str,
    type_name: &str,
) -> Result<Dumped> {
    let decompile = async {
        transform::dll::decompile_type(
            store_root,
            &side.sha,
            &side.bytes,
            side.refs.as_deref(),
            type_name,
        )
        .await
        .map_err(ApiError::from_transform)
    };
    let (text, targets) = tokio::try_join!(
        decompile,
        dll_links::link_targets(&side.snap, path, side.bytes.clone(), type_name)
    )?;
    let (text, links) = dll_links::link_type_names(text, targets, type_name).await?;
    Ok(Dumped {
        mime: MIME_CSHARP,
        text,
        links,
        diff_key: None,
    })
}

/// One side's rendered body plus its MIME; the MIME must reach the response or a one-sided node gets mislabelled.
struct Dumped {
    mime: &'static str,
    text: String,
    /// Byte ranges of `text`.
    links: Vec<ByteLink>,
    /// What `text`'s lines are compared by in a diff, when not by themselves.
    diff_key: Option<String>,
}

impl Dumped {
    #[cfg(any(feature = "unity", test))]
    fn plain(mime: &'static str, text: String) -> Self {
        Dumped {
            mime,
            text,
            links: Vec::new(),
            diff_key: None,
        }
    }

    /// A unity object dump, whose pptrs compare by their targets rather than their path ids.
    #[cfg(feature = "unity")]
    fn unity(mime: &'static str, text: String) -> Self {
        use std::borrow::Cow;
        use transform::unity::serializedfile::dump_value::MIME_JSON;
        use transform::unity::serializedfile::markers::pptr_diff_key;

        let refs_blanked = pptr_diff_key(&text);
        let diff_key = if mime == MIME_JSON && refs_blanked.contains(",\n") {
            Some(refs_blanked.replace(",\n", "\n"))
        } else {
            match refs_blanked {
                Cow::Borrowed(_) => None,
                Cow::Owned(key) => Some(key),
            }
        };
        Dumped {
            diff_key,
            ..Dumped::plain(mime, text)
        }
    }

    fn diff_input(&self) -> DiffInput<'_> {
        DiffInput {
            text: &self.text,
            key: self.diff_key.as_deref().unwrap_or(&self.text),
        }
    }
}

/// Build the per-node body: a unified diff when both sides are present, the lone side verbatim otherwise; `None` if neither resolved.
fn node_body_response(
    base: Option<Dumped>,
    target: Option<Dumped>,
    base_label: &str,
    target_label: &str,
) -> Option<Response> {
    let content = node_body(base, target, base_label, target_label)?;
    Some(Json(content).into_response())
}

/// Each side's links follow its lines into the diff; a context line keeps the base side's.
fn node_body(
    base: Option<Dumped>,
    target: Option<Dumped>,
    base_label: &str,
    target_label: &str,
) -> Option<NodeContent> {
    let on_side = |l: ByteLink, side| ByteLink {
        side: Some(side),
        ..l
    };
    let (mime, text, links) = match (base, target) {
        (Some(b), Some(t)) => {
            let diff = unified_diff_keyed(b.diff_input(), t.diff_input(), base_label, target_label);
            let mut links = Vec::new();
            for (side, dumped) in [(DiffSide::Base, b), (DiffSide::Target, t)] {
                let lines = LineIndex::new(&dumped.text);
                links.extend(dumped.links.into_iter().filter_map(|l| {
                    let range = diff.map_range(side, &lines, l.range.clone())?;
                    Some(on_side(ByteLink { range, ..l }, side))
                }));
            }
            links.sort_by_key(|l| l.range.start);
            ("text/x-diff", diff.text, links)
        }
        (Some(b), None) => {
            let links = b
                .links
                .into_iter()
                .map(|l| on_side(l, DiffSide::Base))
                .collect();
            (b.mime, b.text, links)
        }
        (None, Some(t)) => {
            let links = t
                .links
                .into_iter()
                .map(|l| on_side(l, DiffSide::Target))
                .collect();
            (t.mime, t.text, links)
        }
        (None, None) => return None,
    };
    Some(NodeContent {
        mime: mime.to_string(),
        links: dll_links::to_text_links(&text, links),
        text,
    })
}

/// `None` for a side without an object.
#[cfg(feature = "unity")]
fn parse_bundle_node_id(node_id: &str) -> (Option<UnityObjectRef>, Option<UnityObjectRef>) {
    let Some((entry, inner)) = transform::unity::bundle::parse_archive_id(node_id) else {
        return (None, None);
    };
    let (base_inner, target_inner) = split_diff_id(inner);
    let parse_obj = |s: &str| {
        transform::unity::serializedfile::tree::parse_object_node_id(s).map(|path_id| {
            UnityObjectRef::Bundle {
                entry: entry.to_string(),
                path_id,
            }
        })
    };
    (
        base_inner.and_then(parse_obj),
        target_inner.and_then(parse_obj),
    )
}

/// Resolves a diff-tree id into per-side inner ids; `None` for a side means don't dump it.
fn split_diff_id(node_id: &str) -> (Option<&str>, Option<&str>) {
    if let Some(rest) = node_id.strip_prefix("base:") {
        return (Some(rest), None);
    }
    if let Some(rest) = node_id.strip_prefix("target:") {
        return (None, Some(rest));
    }
    if let Some(rest) = node_id.strip_prefix("mod:")
        && let Some((b, t)) = rest.split_once(',')
    {
        return (Some(b), Some(t));
    }
    // No prefix: matched node with same id on both sides.
    (Some(node_id), Some(node_id))
}

/// Open one side's manifest and read its assembly bytes + sha, or `None` if not needed.
async fn open_dll_side(
    state: &AppState,
    appid: AppId,
    depot_id: DepotId,
    manifest_id: ManifestId,
    branch: &str,
    path: &str,
    needed: bool,
) -> Result<Option<DllSide>> {
    let Some(snap) =
        open_node_snapshot(state, appid, depot_id, manifest_id, branch, needed).await?
    else {
        return Ok(None);
    };
    let creation_time = snap.manifest().creation_time;
    let (bytes, sha) = dll_side_bytes(&snap, path).await?;
    let cfg = state.config.load();
    let refs = crate::state::dll_refs::ensure_dll_refs(&cfg.store_root, &snap, path)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Some(DllSide {
        snap,
        bytes: Bytes::from(bytes),
        sha,
        creation_time,
        refs,
    }))
}

/// Open one side's manifest for a node-body request, or `None` if that side isn't needed.
async fn open_node_snapshot(
    state: &AppState,
    appid: AppId,
    depot_id: DepotId,
    manifest_id: ManifestId,
    branch: &str,
    needed: bool,
) -> Result<Option<Arc<Snapshot>>> {
    if !needed {
        return Ok(None);
    }
    Ok(Some(Arc::new(
        state
            .open_manifest(appid, depot_id, manifest_id, branch)
            .await?,
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "unity")]
    fn bundle_ref(entry: &str, path_id: PathId) -> UnityObjectRef {
        UnityObjectRef::Bundle {
            entry: entry.to_string(),
            path_id,
        }
    }

    fn link(range: std::ops::Range<usize>, node_id: &str) -> ByteLink {
        ByteLink {
            range,
            node_id: node_id.to_string(),
            file: None,
            side: None,
        }
    }

    #[test]
    fn node_body_keeps_the_one_sided_mime() {
        let one = Dumped::plain("text/x-playmaker-fsm", "state Idle\n".to_string());
        assert_eq!(
            node_body(Some(one), None, "base", "target"),
            Some(NodeContent {
                mime: "text/x-playmaker-fsm".to_string(),
                text: "state Idle\n".to_string(),
                links: Vec::new(),
            })
        );
    }

    #[test]
    fn node_body_diffs_both_sides() {
        let base = Dumped::plain("application/json", "a\n".to_string());
        let target = Dumped::plain("application/json", "b\n".to_string());
        assert_eq!(
            node_body(Some(base), Some(target), "base", "target"),
            Some(NodeContent {
                mime: "text/x-diff".to_string(),
                text: "--- target\n+++ base\n@@ -1 +1 @@\n-b\n+a\n".to_string(),
                links: Vec::new(),
            })
        );
    }

    #[cfg(feature = "unity")]
    #[test]
    fn node_body_ignores_pptr_renumbers() {
        use transform::unity::serializedfile::markers::pptr_marker;
        let dump = |pid: i64, name: &str| {
            let target = pptr_marker(&format!("obj:{pid}"), "Moss", "Transform", "");
            Dumped::unity("application/json", format!("\"{target}\"\n\"{name}\"\n"))
        };
        let content = node_body(Some(dump(1, "new")), Some(dump(7, "old")), "b", "t").unwrap();
        assert_eq!(
            content.text,
            format!(
                "--- t\n+++ b\n@@ -1,2 +1,2 @@\n \"{}\"\n-\"old\"\n+\"new\"\n",
                pptr_marker("obj:1", "Moss", "Transform", ""),
            )
        );
    }

    #[cfg(feature = "unity")]
    #[test]
    fn node_body_ignores_trailing_commas_in_json() {
        let dump = |text: &str| Dumped::unity("application/json", text.to_string());
        let old = dump("[\n  \"a\",\n  \"b\"\n]\n");
        let new = dump("[\n  \"a\",\n  \"b\",\n  \"c\"\n]\n");
        let content = node_body(Some(new), Some(old), "b", "t").unwrap();
        assert_eq!(
            content.text,
            "--- t\n+++ b\n@@ -1,4 +1,5 @@\n [\n   \"a\",\n   \"b\",\n+  \"c\"\n ]\n"
        );
    }

    #[test]
    fn node_body_moves_each_sides_links_onto_its_diff_lines() {
        let base = Dumped {
            mime: MIME_CSHARP,
            text: "Foo x;\nBaz y;\n".to_string(),
            links: vec![link(0..3, "type:Foo"), link(7..10, "type:Baz")],
            diff_key: None,
        };
        let target = Dumped {
            mime: MIME_CSHARP,
            text: "Foo x;\nBar y;\n".to_string(),
            links: vec![link(0..3, "type:Foo"), link(7..10, "type:Bar")],
            diff_key: None,
        };
        let content = node_body(Some(base), Some(target), "b", "t").unwrap();
        assert_eq!(
            content.text,
            "--- t\n+++ b\n@@ -1,2 +1,2 @@\n Foo x;\n-Bar y;\n+Baz y;\n"
        );
        let links: Vec<_> = content
            .links
            .iter()
            .map(|l| (&content.text[l.start..l.end], l.node_id.as_str(), l.side))
            .collect();
        assert_eq!(
            links,
            vec![
                ("Foo", "type:Foo", Some(DiffSide::Base)),
                ("Bar", "type:Bar", Some(DiffSide::Target)),
                ("Baz", "type:Baz", Some(DiffSide::Base)),
            ]
        );
    }

    #[test]
    fn node_body_tags_a_lone_sides_links_with_its_side() {
        let target = Dumped {
            mime: MIME_CSHARP,
            text: "Bar y;\n".to_string(),
            links: vec![link(0..3, "type:Bar")],
            diff_key: None,
        };
        let content = node_body(None, Some(target), "b", "t").unwrap();
        let sides: Vec<_> = content.links.iter().map(|l| l.side).collect();
        assert_eq!(sides, vec![Some(DiffSide::Target)]);
    }

    #[test]
    fn node_body_is_none_without_a_resolved_side() {
        assert_eq!(node_body(None, None, "base", "target"), None);
    }

    #[test]
    fn split_diff_id_handles_side_prefixes() {
        assert_eq!(split_diff_id("obj:42"), (Some("obj:42"), Some("obj:42")));
        assert_eq!(split_diff_id("base:obj:42"), (Some("obj:42"), None));
        assert_eq!(split_diff_id("target:obj:42"), (None, Some("obj:42")));
        assert_eq!(
            split_diff_id("mod:obj:1,obj:2"),
            (Some("obj:1"), Some("obj:2"))
        );
    }

    #[cfg(feature = "unity")]
    #[test]
    fn parse_bundle_node_id_matched_pair() {
        let (base, target) = parse_bundle_node_id("archive:CAB-abc/obj:42");
        assert_eq!(base, Some(bundle_ref("CAB-abc", 42)));
        assert_eq!(target, Some(bundle_ref("CAB-abc", 42)));
    }

    /// The side prefix sits inside the archive prefix.
    #[cfg(feature = "unity")]
    #[test]
    fn parse_bundle_node_id_one_sided_target() {
        let (base, target) =
            parse_bundle_node_id("archive:CAB-d2149d4004bbc85c803fc79e72339a31/target:obj:335");
        assert_eq!(base, None);
        assert_eq!(
            target,
            Some(bundle_ref("CAB-d2149d4004bbc85c803fc79e72339a31", 335))
        );
    }

    #[cfg(feature = "unity")]
    #[test]
    fn parse_bundle_node_id_one_sided_base() {
        let (base, target) = parse_bundle_node_id("archive:CAB-abc/base:obj:7");
        assert_eq!(base, Some(bundle_ref("CAB-abc", 7)));
        assert_eq!(target, None);
    }

    #[cfg(feature = "unity")]
    #[test]
    fn parse_bundle_node_id_mod_pair() {
        let (base, target) = parse_bundle_node_id("archive:CAB-abc/mod:obj:10,obj:11");
        assert_eq!(base, Some(bundle_ref("CAB-abc", 10)));
        assert_eq!(target, Some(bundle_ref("CAB-abc", 11)));
    }

    #[cfg(feature = "unity")]
    #[test]
    fn parse_bundle_node_id_non_object_inner() {
        let (base, target) = parse_bundle_node_id("archive:CAB-abc/section:hierarchy");
        assert_eq!(base, None);
        assert_eq!(target, None);
    }

    #[cfg(feature = "unity")]
    #[test]
    fn parse_bundle_node_id_no_archive_prefix() {
        let (base, target) = parse_bundle_node_id("obj:42");
        assert_eq!(base, None);
        assert_eq!(target, None);
    }
}
