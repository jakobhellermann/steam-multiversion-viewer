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
#[cfg(feature = "unity")]
use crate::platform_paths::resolve_path;
use crate::state::{AppState, Snapshot};
use crate::steam::{AppId, DepotId, ManifestId};

use super::dll_side_bytes;
use crate::routes::Result;
use crate::routes::diff::{default_branch, diff_label};
use crate::routes::dll_links::{self, ByteLink};

/// Query string for the per-node structured-diff content endpoint; `node_id` is the raw tree-row id, parsed into per-side dump targets by [`split_diff_id`]'s prefix shape.
#[derive(Deserialize, utoipa::IntoParams)]
pub struct StructuredDiffNodeQuery {
    pub path: String,
    #[serde(default = "default_branch")]
    pub branch: String,
    pub target_depot_id: DepotId,
    pub target_manifest_id: ManifestId,
    #[serde(default = "default_branch")]
    pub target_branch: String,
    /// Opaque node id from the diff tree's `id` field.
    pub node_id: String,
}

/// Structured tree diff node content
///
/// Dumps both sides as JSON and runs the same unified-diff as `/file/diff`. When only one side has a path-id, returns that side's JSON unchanged (no `+`/`-` decorations) for an added/removed node.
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
    if matches!(kind, Some(Transformer::UnityBundle)) {
        return bundle_node_body(&state, appid, depot_id, manifest_id, &q).await;
    }

    #[cfg(feature = "unity")]
    {
        return unity_serialized_node_body(&state, appid, depot_id, manifest_id, &q).await;
    }

    #[cfg(not(feature = "unity"))]
    unreachable!("non-Dll variants filtered out above when unity is disabled")
}

/// Per-node body for the Dll route: `base_id`/`target_id` are `type:<FQN>` ids from [`transform::dll::diff::build_tree`]; decompiles via `ilspycmd -t` (cached) and returns a unified diff, or the lone side verbatim for added/removed.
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

/// Per-node body for the addressables catalog: [`split_diff_id`]-shaped
/// ids wrapping `key:<…>` / `bundle:<…>`; each side dumps the node's
/// JSON, both together go through the unified diff.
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

/// Per-node body for the UnityBundle route. Bundle node ids carry an `archive:<entry>/` prefix wrapping the [`split_diff_id`] shapes (`base:`/`target:`/`mod:`); stripping both gives a plain `obj:<pid>` for [`transform::unity::serializedfile::dump_value::dump_bundle_object_json`].
///
/// One-sided (fully Added/Removed) rows have no `base:`/`target:` wrapper, so both sides are tried speculatively; the expected missing-side error is swallowed rather than failing the request.
#[cfg(feature = "unity")]
async fn bundle_node_body(
    state: &AppState,
    appid: AppId,
    depot_id: DepotId,
    manifest_id: ManifestId,
    q: &StructuredDiffNodeQuery,
) -> Result<(crate::http::ImmutableCache, Response)> {
    let (base_target, target_target) = parse_bundle_node_id(&q.node_id);
    if base_target.is_none() && target_target.is_none() {
        return Err(ApiError::bad_request(format!(
            "bundle structured-diff/node: id has no body: {}",
            q.node_id
        )));
    }

    let base_snap = open_node_snapshot(
        state,
        appid,
        depot_id,
        manifest_id,
        &q.branch,
        base_target.is_some(),
    )
    .await?;
    let target_snap = open_node_snapshot(
        state,
        appid,
        q.target_depot_id,
        q.target_manifest_id,
        &q.target_branch,
        target_target.is_some(),
    )
    .await?;

    let base_ct = base_snap
        .as_ref()
        .map(|s| s.manifest().creation_time)
        .unwrap_or(0);
    let target_ct = target_snap
        .as_ref()
        .map(|s| s.manifest().creation_time)
        .unwrap_or(0);
    let base_path = base_snap
        .as_ref()
        .map(|s| resolve_path(s.manifest(), &q.path));
    let target_path = target_snap
        .as_ref()
        .map(|s| resolve_path(s.manifest(), &q.path));

    let base_side = base_snap
        .as_ref()
        .map(|s| unity_side_with_scratch(state, appid, depot_id, manifest_id, &q.branch, s.clone()))
        .transpose()?;
    let target_side = target_snap
        .as_ref()
        .map(|s| {
            unity_side_with_scratch(
                state,
                appid,
                q.target_depot_id,
                q.target_manifest_id,
                &q.target_branch,
                s.clone(),
            )
        })
        .transpose()?;

    // PPtr markers are side-agnostic; per-line side comes from the unified-diff `+`/`-` gutter.
    let (base_text, target_text) = tokio::task::spawn_blocking(move || {
        let dump_side =
            |side: Option<(Arc<crate::state::manifest_cache::ManifestScratch>, String)>,
             bundle_path: Option<String>,
             target: Option<(String, rabex_env::rabex::objects::pptr::PathId)>|
             -> Option<anyhow::Result<Dumped>> {
                side.zip(bundle_path).zip(target).map(
                    |(((scratch, data_dir), bundle_path), (entry, pid))| {
                        let unity = scratch
                            .unity_already_initialized()
                            .expect("unity scratch was initialised on the async side");
                        let env = &unity.env;
                        let opts = transform::unity::serializedfile::dump_value::DumpOptions {
                            spp_key: unity.secure_player_prefs_key(),
                            playmaker_game: Some(unity),
                        };
                        let (mime, text) =
                            transform::unity::serializedfile::dump_value::dump_bundle_object_json(
                                env,
                                &data_dir,
                                &bundle_path,
                                &entry,
                                pid,
                                opts,
                            )?;
                        Ok(Dumped::unity(mime, text))
                    },
                )
            };
        (
            dump_side(base_side, base_path, base_target),
            dump_side(target_side, target_path, target_target),
        )
    })
    .await
    .map_err(|e| ApiError::internal(format!("structured-diff/node task panicked: {e}")))?;

    // Per-side errors degrade to "no content" rather than failing the request: a one-sided row has no wrapper, so both sides were tried speculatively and one is expected to error.
    let base_text = base_text.and_then(|r| r.ok());
    let target_text = target_text.and_then(|r| r.ok());

    let base_label = diff_label(depot_id, manifest_id, base_ct);
    let target_label = diff_label(q.target_depot_id, q.target_manifest_id, target_ct);
    let body = match node_body_response(base_text, target_text, &base_label, &target_label) {
        Some(body) => body,
        None => {
            return Err(ApiError::bad_request(format!(
                "bundle structured-diff/node could not resolve any side: {}",
                q.node_id
            )));
        }
    };
    Ok((crate::http::ImmutableCache, body))
}

#[cfg(feature = "unity")]
async fn unity_serialized_node_body(
    state: &AppState,
    appid: AppId,
    depot_id: DepotId,
    manifest_id: ManifestId,
    q: &StructuredDiffNodeQuery,
) -> Result<(crate::http::ImmutableCache, Response)> {
    // Split into per-side inner ids, then parse the unity `obj:<pathid>` shape; other shapes (section headers, class-stats rows) have no per-object content.
    fn parse_obj_id(node_id: &str) -> Option<i64> {
        transform::unity::serializedfile::tree::parse_object_node_id(node_id)
    }
    let (base_inner, target_inner) = split_diff_id(&q.node_id);
    let base_pid = base_inner.and_then(parse_obj_id);
    let target_pid = target_inner.and_then(parse_obj_id);

    let base_snap = open_node_snapshot(
        state,
        appid,
        depot_id,
        manifest_id,
        &q.branch,
        base_pid.is_some(),
    )
    .await?;
    let target_snap = open_node_snapshot(
        state,
        appid,
        q.target_depot_id,
        q.target_manifest_id,
        &q.target_branch,
        target_pid.is_some(),
    )
    .await?;

    let base_path = base_snap
        .as_ref()
        .map(|s| resolve_path(s.manifest(), &q.path));
    let target_path = target_snap
        .as_ref()
        .map(|s| resolve_path(s.manifest(), &q.path));
    let base_ct = base_snap
        .as_ref()
        .map(|s| s.manifest().creation_time)
        .unwrap_or(0);
    let target_ct = target_snap
        .as_ref()
        .map(|s| s.manifest().creation_time)
        .unwrap_or(0);

    let base_side = base_snap
        .as_ref()
        .map(|s| unity_side_with_scratch(state, appid, depot_id, manifest_id, &q.branch, s.clone()))
        .transpose()?;
    let target_side = target_snap
        .as_ref()
        .map(|s| {
            unity_side_with_scratch(
                state,
                appid,
                q.target_depot_id,
                q.target_manifest_id,
                &q.target_branch,
                s.clone(),
            )
        })
        .transpose()?;

    let (base_text, target_text) = tokio::task::spawn_blocking(move || {
        let dump_side =
            |side: Option<(Arc<crate::state::manifest_cache::ManifestScratch>, String)>,
             path: Option<String>,
             pid: Option<rabex_env::rabex::objects::pptr::PathId>|
             -> Option<anyhow::Result<Dumped>> {
                side.zip(path)
                    .zip(pid)
                    .map(|(((scratch, data_dir), path), pid)| {
                        let unity = scratch
                            .unity_already_initialized()
                            .expect("unity scratch was initialised on the async side");
                        let opts = transform::unity::serializedfile::dump_value::DumpOptions {
                            spp_key: unity.secure_player_prefs_key(),
                            playmaker_game: Some(unity),
                        };
                        let (mime, text) =
                            transform::unity::serializedfile::dump_value::dump_object_json(
                                &unity.env, &data_dir, &path, pid, opts,
                            )?;
                        Ok(Dumped::unity(mime, text))
                    })
            };
        (
            dump_side(base_side, base_path, base_pid),
            dump_side(target_side, target_path, target_pid),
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
    let body = match node_body_response(base_text, target_text, &base_label, &target_label) {
        Some(body) => body,
        None => {
            return Err(ApiError::bad_request(
                "structured-diff/node ids did not parse to object ids",
            ));
        }
    };
    Ok((crate::http::ImmutableCache, body))
}

/// MIME type of a decompiled C# body.
const MIME_CSHARP: &str = "text/x-csharp";

/// One side of a Dll node: its manifest, assembly bytes, the sha the decompile cache is keyed on, and the manifest's creation time.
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
        let diff_key = match transform::unity::serializedfile::markers::without_pptr_refs(&text) {
            Cow::Borrowed(_) => None,
            Cow::Owned(key) => Some(key),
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

/// Resolve a bundle diff-tree node id to per-side `(archive_entry, obj_pid)` tuples: strips the outer `archive:<entry>/` prefix, then [`split_diff_id`]s and parses the object path-id on each side.
/// `None` for a side with no parseable object id (section headers, class-stats rows, malformed input).
#[cfg(feature = "unity")]
type ArchiveObjectRef = (String, i64);

#[cfg(feature = "unity")]
fn parse_bundle_node_id(node_id: &str) -> (Option<ArchiveObjectRef>, Option<ArchiveObjectRef>) {
    let Some((entry, inner)) = transform::unity::bundle::parse_archive_id(node_id) else {
        return (None, None);
    };
    let (base_inner, target_inner) = split_diff_id(inner);
    let parse_obj = |s: &str| {
        transform::unity::serializedfile::tree::parse_object_node_id(s)
            .map(|pid| (entry.to_string(), pid))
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

/// Resolve the per-manifest unity `Environment` + data_dir — see
/// [`crate::routes::unity::scratch_side`]; 415s if the manifest isn't a
/// unity game.
#[cfg(feature = "unity")]
use crate::routes::unity::scratch_side as unity_side_with_scratch;

#[cfg(test)]
mod tests {
    use super::*;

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

    /// Matched-pair (both sides see the same object) inside a bundle:
    /// `archive:<entry>/obj:N`. Both per-side targets resolve to the
    /// same `(entry, pid)`.
    #[cfg(feature = "unity")]
    #[test]
    fn parse_bundle_node_id_matched_pair() {
        let (base, target) = parse_bundle_node_id("archive:CAB-abc/obj:42");
        assert_eq!(base, Some(("CAB-abc".to_string(), 42)));
        assert_eq!(target, Some(("CAB-abc".to_string(), 42)));
    }

    /// One-sided row inside a matched archive subtree: the side marker lives *inside* the archive prefix.
    /// Regression test for the "id has no body" bug where the outer split saw no side prefix against `archive:CAB-.../target:obj:335`.
    #[cfg(feature = "unity")]
    #[test]
    fn parse_bundle_node_id_one_sided_target() {
        let (base, target) =
            parse_bundle_node_id("archive:CAB-d2149d4004bbc85c803fc79e72339a31/target:obj:335");
        assert_eq!(base, None);
        assert_eq!(
            target,
            Some(("CAB-d2149d4004bbc85c803fc79e72339a31".to_string(), 335))
        );
    }

    #[cfg(feature = "unity")]
    #[test]
    fn parse_bundle_node_id_one_sided_base() {
        let (base, target) = parse_bundle_node_id("archive:CAB-abc/base:obj:7");
        assert_eq!(base, Some(("CAB-abc".to_string(), 7)));
        assert_eq!(target, None);
    }

    /// Renumbered object: same logical asset on both sides but its
    /// path-id changed between manifests.
    #[cfg(feature = "unity")]
    #[test]
    fn parse_bundle_node_id_mod_pair() {
        let (base, target) = parse_bundle_node_id("archive:CAB-abc/mod:obj:10,obj:11");
        assert_eq!(base, Some(("CAB-abc".to_string(), 10)));
        assert_eq!(target, Some(("CAB-abc".to_string(), 11)));
    }

    /// Section header / class-stats row inside an archive: no per-object body to dump.
    #[cfg(feature = "unity")]
    #[test]
    fn parse_bundle_node_id_non_object_inner() {
        let (base, target) = parse_bundle_node_id("archive:CAB-abc/section:hierarchy");
        assert_eq!(base, None);
        assert_eq!(target, None);
    }

    /// Ids that don't even carry the archive prefix don't belong in this endpoint at all.
    #[cfg(feature = "unity")]
    #[test]
    fn parse_bundle_node_id_no_archive_prefix() {
        let (base, target) = parse_bundle_node_id("obj:42");
        assert_eq!(base, None);
        assert_eq!(target, None);
    }
}
