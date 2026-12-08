export type AppId = number;

export type OwnedGame = {
  appid: AppId;
  name: string;
  playtime_minutes: number;
};

export type AppInfo = {
  appid: AppId;
  name: string;
  type: string;
  developer: string | null;
  publisher: string | null;
  homepage: string | null;
  logo_url: string | null;
  icon_url: string;
  branches: BranchInfo[];
  depots: DepotEntry[];
  private_branches: boolean;
};

export type BranchInfo = {
  name: string;
  build_id: number;
  time_updated: number | null;
  description: string | null;
};

export type DepotEntry = {
  depot_id: number;
  oslist: string | null;
  osarch: string | null;
  language: string | null;
  from_app_id: number | null;
  manifests: DepotManifest[];
};

export type DepotManifest = {
  branch: string;
  manifest_id: string;
  size: number;
  download_size: number;
};

async function extractErrorMessage(r: Response): Promise<string> {
  let message = `${r.status} ${r.statusText}`;
  try {
    const body = await r.json();
    if (body && typeof body.error === "string") message = body.error;
  } catch {
    const text = await r.text().catch(() => "");
    if (text) message = text;
  }
  return message;
}

async function getJson<T>(path: string): Promise<T> {
  const r = await fetch(path);
  if (!r.ok) {
    throw new Error(await extractErrorMessage(r));
  }
  return r.json();
}

export function fetchLibrary(): Promise<OwnedGame[]> {
  return getJson("/api/library");
}

export type LoginPhase =
  | { phase: "starting" }
  | { phase: "waiting_device" }
  | { phase: "need_code"; code_type: string; details: string; device_available: boolean }
  | { phase: "error"; message: string };

export type AuthStatus = {
  authenticated: boolean;
  /** Present while logged in or while a login is pending. */
  account?: string;
  /** Steam3 id (`[U:1:...]`), present only while logged in. */
  steamid?: string;
  pending?: LoginPhase | null;
  /** Saved session is being resumed at startup; Steam-backed requests wait for it. */
  resuming: boolean;
};

export function fetchAuthStatus(): Promise<AuthStatus> {
  return getJson("/api/auth/status");
}

export async function login(credentials: {
  account: string;
  password: string;
}): Promise<AuthStatus> {
  const r = await fetch("/api/auth/login", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(credentials),
  });
  if (!r.ok) throw new Error(await extractErrorMessage(r));
  return r.json();
}

/** Only for typed codes: a mobile-app confirmation completes the login without a call. */
export async function submitLoginCode(code: string): Promise<AuthStatus> {
  const r = await fetch("/api/auth/login/code", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ code }),
  });
  if (!r.ok) throw new Error(await extractErrorMessage(r));
  return r.json();
}

export async function logout(): Promise<AuthStatus> {
  const r = await fetch("/api/auth/logout", { method: "POST" });
  if (!r.ok) throw new Error(await extractErrorMessage(r));
  return r.json();
}

export function fetchAppInfo(appid: AppId): Promise<AppInfo> {
  return getJson(`/api/apps/${appid}`);
}

export type ManifestStatusEntry = {
  depot_id: number;
  manifest_id: string;
  /** `"not cached"` if absent locally, or another diagnostic message. */
  error: string | null;
  chunks_total: number;
  chunks_missing: number;
  bytes_total: number;
  bytes_total_compressed: number;
  bytes_missing_compressed: number;
  /** Unix seconds, 0 when `error` is set. */
  creation_time: number;
};

export type DeepDiffProgress = {
  depot_id: number;
  manifest_id: string;
  target_depot_id: number;
  target_manifest_id: string;
  done: number;
  total: number;
};

export type ManifestRef = { depot_id: number; manifest_id: string; branch: string };

/** Counts compared consecutive version pairs. */
export type FileHistoryProgress = {
  current: ManifestRef;
  path: string;
  node_id: string | null;
  done: number;
  total: number;
};

export type ExtraManifestEntry = {
  depot_id: number;
  manifest_id: string;
  branch: string | null;
};

export async function fetchExtraManifests(appid: AppId): Promise<ExtraManifestEntry[]> {
  const r = await fetch(`/api/apps/${appid}/extra_manifests`);
  if (!r.ok) throw new Error(`${r.status} ${r.statusText}`);
  return r.json();
}

export async function putExtraManifests(
  appid: AppId,
  entries: ExtraManifestEntry[],
): Promise<ExtraManifestEntry[]> {
  const r = await fetch(`/api/apps/${appid}/extra_manifests`, {
    method: "PUT",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ entries }),
  });
  if (!r.ok) throw new Error(await extractErrorMessage(r));
  return r.json();
}

export async function deleteExtraManifest(
  appid: AppId,
  depotId: number,
  manifestId: string,
): Promise<ExtraManifestEntry[]> {
  const r = await fetch(`/api/apps/${appid}/extra_manifests/${depotId}/${manifestId}`, {
    method: "DELETE",
  });
  if (!r.ok) throw new Error(await extractErrorMessage(r));
  return r.json();
}

/// Unified diff of the transformed text (e.g. decompiled C# for .dll), null for untransformable binaries.
export async function fetchFileDiff(
  appid: AppId,
  baseDepotId: number,
  baseManifestId: string,
  baseBranch: string,
  target: { depot_id: number; manifest_id: string; branch: string },
  path: string,
): Promise<string | null> {
  const qs = new URLSearchParams({ branch: baseBranch, path });
  const r = await fetch(
    `/api/apps/${appid}/depots/${baseDepotId}/manifests/${baseManifestId}/file/diff?${qs}`,
    {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ path, target }),
    },
  );
  if (r.status === 415) return null;
  if (!r.ok) throw new Error(await extractErrorMessage(r));
  return r.text();
}

export type ManifestDiffStatus = "added" | "changed" | "removed";

export type ManifestDiffEntry = {
  path: string;
  status: ManifestDiffStatus;
  /// Only set on `removed` rows: the file's size in the compare target.
  size?: number;
};

export async function fetchManifestDiff(
  appid: AppId,
  base: ManifestRef,
  others: ManifestRef[],
): Promise<ManifestDiffEntry[]> {
  if (others.length === 0) return [];
  const r = await fetch(`/api/apps/${appid}/manifests/diff`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ base, others }),
  });
  if (!r.ok) throw new Error(await extractErrorMessage(r));
  const body: { entries: ManifestDiffEntry[] } = await r.json();
  return body.entries;
}

/// Drops `changed` files whose structured diff is empty. Slow: downloads both sides of every changed file.
export async function fetchManifestDiffDeep(
  appid: AppId,
  base: ManifestRef,
  target: ManifestRef,
  signal?: AbortSignal,
): Promise<ManifestDiffEntry[]> {
  const qs = new URLSearchParams({
    branch: base.branch,
    target_depot_id: String(target.depot_id),
    target_manifest_id: target.manifest_id,
    target_branch: target.branch,
  });
  const r = await fetch(
    `/api/apps/${appid}/depots/${base.depot_id}/manifests/${base.manifest_id}/structured-diff-filter?${qs}`,
    { signal },
  );
  if (!r.ok) throw new Error(await extractErrorMessage(r));
  const body: { entries: ManifestDiffEntry[] } = await r.json();
  return body.entries;
}

/// Branch stays out of the key: the result depends only on the manifest contents.
export function manifestDiffDeepKey(appid: AppId, base: ManifestRef, target: ManifestRef) {
  return [
    "manifest-diff-deep",
    appid,
    base.depot_id,
    base.manifest_id,
    target.depot_id,
    target.manifest_id,
  ] as const;
}

export type ManifestDiffTarget = {
  depot_id: number;
  manifest_id: string;
};

/// The `others` where at least one path matching `query` (case-insensitive, all whitespace tokens) differs from base.
export async function fetchManifestDiffTargets(
  appid: AppId,
  base: ManifestRef,
  others: ManifestRef[],
  query: string,
): Promise<ManifestDiffTarget[]> {
  if (others.length === 0) return [];
  const r = await fetch(`/api/apps/${appid}/manifests/diff-targets`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ base, others, query }),
  });
  if (!r.ok) throw new Error(await extractErrorMessage(r));
  const body: { matching_targets: ManifestDiffTarget[] } = await r.json();
  return body.matching_targets;
}

export type FileDiffStatus = "same" | "different" | "missing";

export type FileDiffTargetStatus = {
  depot_id: number;
  manifest_id: string;
  status: FileDiffStatus;
};

export async function fetchFileDiffTargets(
  appid: AppId,
  base: ManifestRef,
  others: ManifestRef[],
  path: string,
): Promise<FileDiffTargetStatus[]> {
  if (others.length === 0) return [];
  const r = await fetch(`/api/apps/${appid}/file/diff-targets`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ base, others, path }),
  });
  if (!r.ok) throw new Error(await extractErrorMessage(r));
  const body: { statuses: FileDiffTargetStatus[] } = await r.json();
  return body.statuses;
}

/// Every tracked manifest of the app: app-info heads and extras.
export function fetchAppManifestStatuses(appid: AppId): Promise<ManifestStatusEntry[]> {
  return getJson(`/api/apps/${appid}/manifests/status`);
}

export async function fetchManifestStatuses(
  appid: AppId,
  manifests: ManifestRef[],
): Promise<ManifestStatusEntry[]> {
  if (manifests.length === 0) return [];
  const r = await fetch(`/api/apps/${appid}/manifests/status`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ manifests }),
  });
  if (!r.ok) throw new Error(await extractErrorMessage(r));
  return r.json();
}

export type ManifestInfo = {
  depot_id: number;
  manifest_id: string;
  creation_time: number;
  size_uncompressed: number;
  size_compressed: number;
  file_count: number;
};

export type ManifestFileKind = "file" | "directory" | "symlink";

export type ManifestFile = {
  path: string;
  size: number;
  kind: ManifestFileKind;
  chunk_count: number;
  linktarget: string | null;
};

export type FileContentKind = "text" | "binary" | "unknown" | "too_large";

export type FileView = {
  path: string;
  size: number;
  kind: ManifestFileKind;
  chunk_count: number;
  chunks_present: number;
  linktarget: string | null;
  content_kind: FileContentKind;
  content: string | null;
  preview_cap_bytes: number;
  rich_view: RichView | null;
};

export type RichView = "transformed" | "structured";

export type StructuredNode = {
  id: string;
  label: string;
  badge?: string;
  /// Backend decides expansion; the frontend never infers it from `kind` or `id`.
  default_collapsed?: boolean;
  /// Hidden unless it matches the active search or facet filter.
  hide_unless_matched?: boolean;
  /// A filter match on this row also shows all its descendants.
  include_descendants_on_match?: boolean;
  /// Filter dimension to value; keys are format-specific and not interpreted.
  facets?: Record<string, string>;
  /// Only set in diff trees.
  status?: NodeStatus;
  /// Whether the content endpoint serves a body for this node.
  has_content?: boolean;
  /// Set when known up front and not plain text, e.g. `"image/png"` for a texture.
  content_mime?: string;
  children: StructuredNode[];
};

export type StructuredTree = {
  root: StructuredNode;
};

export type NodeContent = {
  mime: string;
  text: string;
  /// In source order.
  links?: TextLink[];
};

export type TextLink = {
  /// UTF-16 offsets into `text`.
  start: number;
  end: number;
  /// Node id in `file`'s tree.
  node_id: string;
  /// Depot path of the file holding the target, `null` for this file.
  file: string | null;
  /// Diff bodies only: the manifest `file` and `node_id` belong to.
  side?: "base" | "target";
};

export type NodeStatus = "unchanged" | "changed" | "added" | "removed";

export type HistoryStatus = NodeStatus | "initial" | "missing" | "unsupported";

export type FileHistoryEntry = ManifestRef & {
  creation_time: number;
  status: HistoryStatus;
  node_id?: string;
  diff_node_id?: string;
  previous?: ManifestRef;
};

export type ManifestHistoryEntry = ManifestRef & {
  creation_time: number;
  previous?: ManifestRef;
  added: number;
  removed: number;
  changed: number;
};

export async function fetchFileHistory(
  appid: AppId,
  current: ManifestRef,
  previous: ManifestRef[],
  path: string,
  nodeId?: string,
): Promise<FileHistoryEntry[]> {
  const r = await fetch(`/api/apps/${appid}/file/history`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ current, previous, path, node_id: nodeId }),
  });
  if (!r.ok) throw new Error(await extractErrorMessage(r));
  return r.json();
}

export async function fetchManifestHistory(
  appid: AppId,
  manifests: ManifestRef[],
): Promise<ManifestHistoryEntry[]> {
  const r = await fetch(`/api/apps/${appid}/manifests/history`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ manifests }),
  });
  if (!r.ok) throw new Error(await extractErrorMessage(r));
  return r.json();
}

/// Null when the file has no structured view; fall back to the text diff.
export async function fetchStructuredDiff(
  appid: AppId,
  baseDepotId: number,
  baseManifestId: string,
  baseBranch: string,
  target: { depot_id: number; manifest_id: string; branch: string },
  path: string,
): Promise<StructuredTree | null> {
  const qs = new URLSearchParams({
    path,
    branch: baseBranch,
    target_depot_id: String(target.depot_id),
    target_manifest_id: target.manifest_id,
    target_branch: target.branch,
  });
  const r = await fetch(
    `/api/apps/${appid}/depots/${baseDepotId}/manifests/${baseManifestId}/file/structured-diff?${qs}`,
  );
  if (r.status === 415) return null;
  if (!r.ok) throw new Error(await extractErrorMessage(r));
  return r.json();
}

/// `nodeId` is the raw diff-tree id; its prefix (`base:`, `target:`, `mod:`, none) selects the sides.
export async function fetchStructuredDiffNode(
  appid: AppId,
  baseDepotId: number,
  baseManifestId: string,
  baseBranch: string,
  target: { depot_id: number; manifest_id: string; branch: string },
  path: string,
  nodeId: string,
): Promise<NodeContent> {
  const qs = new URLSearchParams({
    path,
    branch: baseBranch,
    target_depot_id: String(target.depot_id),
    target_manifest_id: target.manifest_id,
    target_branch: target.branch,
    node_id: nodeId,
  });
  const r = await fetch(
    `/api/apps/${appid}/depots/${baseDepotId}/manifests/${baseManifestId}/file/structured-diff/node?${qs}`,
  );
  if (!r.ok) throw new Error(await extractErrorMessage(r));
  return r.json();
}

/// Texture2D node as PNG.
export function structuredNodeImageUrl(
  appid: AppId,
  depotId: number,
  manifestId: string,
  branch: string,
  path: string,
  nodeId: string,
): string {
  const qs = new URLSearchParams({ branch, path, node_id: nodeId });
  return `/api/apps/${appid}/depots/${depotId}/manifests/${manifestId}/file/structured/node/image?${qs}`;
}

export async function fetchFileStructured(
  appid: AppId,
  depotId: number,
  manifestId: string,
  branch: string,
  path: string,
): Promise<StructuredTree> {
  const qs = new URLSearchParams({ branch, path });
  const r = await fetch(
    `/api/apps/${appid}/depots/${depotId}/manifests/${manifestId}/file/structured?${qs}`,
  );
  if (!r.ok) throw new Error(await extractErrorMessage(r));
  return r.json();
}

export async function fetchStructuredNodeContent(
  appid: AppId,
  depotId: number,
  manifestId: string,
  branch: string,
  path: string,
  nodeId: string,
): Promise<NodeContent> {
  const qs = new URLSearchParams({ branch, path, node_id: nodeId });
  const r = await fetch(
    `/api/apps/${appid}/depots/${depotId}/manifests/${manifestId}/file/structured/node?${qs}`,
  );
  if (!r.ok) throw new Error(await extractErrorMessage(r));
  return r.json();
}

export function fetchFileView(
  appid: AppId,
  depotId: number,
  manifestId: string,
  branch: string,
  path: string,
): Promise<FileView> {
  const qs = new URLSearchParams({ branch, path });
  return getJson(`/api/apps/${appid}/depots/${depotId}/manifests/${manifestId}/file?${qs}`);
}

/// Served with a Content-Type guessed from the extension, usable as `<img>`/`<audio>` src.
export function fileRawUrl(
  appid: AppId,
  depotId: number,
  manifestId: string,
  branch: string,
  path: string,
): string {
  const qs = new URLSearchParams({ branch, path });
  return `/api/apps/${appid}/depots/${depotId}/manifests/${manifestId}/file/raw?${qs}`;
}

export type TransformedFile = {
  text: string;
  /// e.g. `text/x-csharp`.
  mime: string;
};

/// Decompiled or disassembled text, null without a transformer for the extension.
/// The first call per file content can take minutes; results are cached.
export async function fetchTransformedFile(
  appid: AppId,
  depotId: number,
  manifestId: string,
  branch: string,
  path: string,
): Promise<TransformedFile | null> {
  const qs = new URLSearchParams({ branch, path });
  const r = await fetch(
    `/api/apps/${appid}/depots/${depotId}/manifests/${manifestId}/file/transformed?${qs}`,
  );
  if (r.status === 415) return null;
  if (!r.ok) throw new Error(await extractErrorMessage(r));
  const mime = (r.headers.get("content-type") ?? "text/plain").split(";")[0].trim();
  const text = await r.text();
  return { text, mime };
}

/// Null when the file is absent from the manifest.
export async function fetchFileViewOptional(
  appid: AppId,
  depotId: number,
  manifestId: string,
  branch: string,
  path: string,
): Promise<FileView | null> {
  const qs = new URLSearchParams({ branch, path });
  const r = await fetch(`/api/apps/${appid}/depots/${depotId}/manifests/${manifestId}/file?${qs}`);
  if (r.status === 404) return null;
  if (!r.ok) throw new Error(await extractErrorMessage(r));
  return r.json();
}

export type ManifestFiles = {
  depot_id: number;
  manifest_id: string;
  files: ManifestFile[];
};

export function fetchManifestInfo(
  appid: AppId,
  depotId: number,
  manifestId: string,
  branch: string,
): Promise<ManifestInfo> {
  const qs = new URLSearchParams({ branch });
  return getJson(`/api/apps/${appid}/depots/${depotId}/manifests/${manifestId}?${qs}`);
}

export type EngineInfo = {
  engine: "unity";
  data: { version: string; bundle_version?: string };
};
export type GameInfo = { engine: EngineInfo | null };

export function fetchGameInfo(
  appid: AppId,
  depotId: number,
  manifestId: string,
  branch: string,
): Promise<GameInfo> {
  const qs = new URLSearchParams({ branch });
  return getJson(`/api/apps/${appid}/depots/${depotId}/manifests/${manifestId}/game_info?${qs}`);
}

export type VibrancyEffect = "none" | "mica" | "acrylic";

export type Config = {
  store_root: string;
  mountpoint: string;
  mount_by_name: boolean;
  export_dir: string;
  vibrancy_effect: VibrancyEffect;
  vibrancy_tint: number;
  restart_required: boolean;
};

export function fetchConfig(): Promise<Config> {
  return getJson("/api/config");
}

export async function patchConfig(patch: {
  store_root?: string;
  mountpoint?: string;
  mount_by_name?: boolean;
  export_dir?: string;
  vibrancy_effect?: VibrancyEffect;
  vibrancy_tint?: number;
}): Promise<Config> {
  const r = await fetch("/api/config", {
    method: "PATCH",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(patch),
  });
  if (!r.ok) throw new Error(await extractErrorMessage(r));
  return r.json();
}

export type MountStatus = { state: "idle" } | { state: "mounted"; mountpoint: string };

export function fetchMountStatus(): Promise<MountStatus> {
  return getJson("/api/mount/status");
}

/// Windows only: result of the UAC prompt shown when ProjFS was disabled. The mount itself did not start.
export type ProjfsEnableOutcome = "enabled" | "restart_needed" | "cancelled";

export type StartMountResult =
  | { kind: "mounted"; mountpoint: string }
  | { kind: "projfs_prompt"; outcome: ProjfsEnableOutcome };

export async function startMount(): Promise<StartMountResult> {
  const r = await fetch("/api/mount/start", { method: "POST" });
  if (!r.ok) throw new Error(await extractErrorMessage(r));
  return r.json();
}

export async function stopMount(): Promise<MountStatus> {
  const r = await fetch("/api/mount/stop", { method: "POST" });
  if (!r.ok) throw new Error(await extractErrorMessage(r));
  return r.json();
}

export type DownloadStats = {
  chunks_total: number;
  chunks_completed: number;
  chunks_failed: number;
  bytes_total: number;
  bytes_completed: number;
  last_error: string | null;
};

/// SSE `chunks` event: per-file chunk counts after downloads landed.
export type ChunkUpdate = {
  depot_id: number;
  manifest_id: string;
  files: { path: string; chunks_present: number }[];
};

export type EnqueueSummary = {
  enqueued_chunks: number;
  enqueued_bytes: number;
  already_present_chunks: number;
};

export async function downloadManifest(
  appid: AppId,
  depotId: number,
  manifestId: string,
  body: { branch: string; paths?: string[] },
): Promise<EnqueueSummary> {
  const r = await fetch(`/api/apps/${appid}/depots/${depotId}/manifests/${manifestId}/download`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(body),
  });
  if (!r.ok) {
    let message = `${r.status} ${r.statusText}`;
    try {
      const j = await r.json();
      if (j && typeof j.error === "string") message = j.error;
    } catch {
      /* ignore */
    }
    throw new Error(message);
  }
  return r.json();
}

export function fetchDownloads(): Promise<DownloadStats> {
  return getJson("/api/downloads");
}

export type ExportState = "idle" | "running" | "done" | "failed" | "cancelled";

export type ExportTarget = {
  app_id: number;
  depot_id: number;
  manifest_id: string;
};

export type ExportStatus = {
  state: ExportState;
  target: ExportTarget | null;
  target_dir: string | null;
  files_total: number;
  files_done: number;
  bytes_total: number;
  bytes_written: number;
  current_path: string | null;
  error: string | null;
};

export async function exportManifest(
  appid: AppId,
  depotId: number,
  manifestId: string,
  body: { branch: string; subdir?: string },
): Promise<ExportStatus> {
  const r = await fetch(`/api/apps/${appid}/depots/${depotId}/manifests/${manifestId}/export`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(body),
  });
  if (!r.ok) throw new Error(await extractErrorMessage(r));
  return r.json();
}

export function fetchExportStatus(): Promise<ExportStatus> {
  return getJson("/api/export");
}

export async function cancelExport(): Promise<ExportStatus> {
  const r = await fetch("/api/export/cancel", { method: "POST" });
  if (!r.ok) throw new Error(await extractErrorMessage(r));
  return r.json();
}

export async function cancelDownloads(): Promise<DownloadStats> {
  const r = await fetch("/api/downloads/cancel", { method: "POST" });
  if (!r.ok) throw new Error(`${r.status} ${r.statusText}`);
  return r.json();
}

export function fetchManifestFiles(
  appid: AppId,
  depotId: number,
  manifestId: string,
  branch: string,
): Promise<ManifestFiles> {
  const qs = new URLSearchParams({ branch });
  return getJson(`/api/apps/${appid}/depots/${depotId}/manifests/${manifestId}/files?${qs}`);
}

export type StoreManifest = {
  manifest_id: string;
  creation_time: number;
  chunks_total: number;
  chunks_present: number;
  bytes_total: number;
  bytes_on_disk: number;
  bytes_unique: number;
};

export type StoreDepot = {
  depot_id: number;
  manifests: StoreManifest[];
};

export type StoreApp = {
  app_id: AppId;
  bytes_on_disk: number;
  depots: StoreDepot[];
};

export type StoreOverview = {
  total_bytes_on_disk: number;
  total_chunks_on_disk: number;
  unreferenced: { chunks: number; bytes: number };
  apps: StoreApp[];
};

export type StoreManifestRef = {
  app_id: AppId;
  depot_id: number;
  manifest_id: string;
};

export type PruneRequest = {
  free_chunks?: StoreManifestRef[];
  delete_metadata?: StoreManifestRef[];
  include_unreferenced?: boolean;
};

export type PruneResult = { freed_bytes: number; freed_chunks: number };

export function fetchStore(): Promise<StoreOverview> {
  return getJson("/api/store");
}

export async function prunePreview(body: PruneRequest): Promise<PruneResult> {
  const r = await fetch("/api/store/prune/preview", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(body),
  });
  if (!r.ok) throw new Error(await extractErrorMessage(r));
  return r.json();
}

export async function prune(body: PruneRequest): Promise<PruneResult> {
  const r = await fetch("/api/store/prune", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(body),
  });
  if (!r.ok) throw new Error(await extractErrorMessage(r));
  return r.json();
}
