// TODO(ai-review): review for style and correctness
import { useQueries, useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { Loader2 } from "lucide-react";
import { useMemo, useState, type ReactNode } from "react";

import {
  fetchFileHistory,
  fetchFileStructured,
  fetchGameInfo,
  type FileHistoryEntry,
  type FileHistoryProgress,
  type HistoryStatus,
  type ManifestRef,
  type StructuredNode,
} from "../../data/api";
import { ErrorBox } from "../../components/ErrorBox";
import { BranchFilter } from "../../components/BranchFilter";
import { formatDate } from "../../lib/format";
import { manifestRefOf, type DepotManifest } from "../../data/useDepotManifests";
import { useBranchFilter } from "../../lib/useBranchFilter";
import { queryKeys } from "../../data/queryKeys";
import { useServerEvent } from "../../data/serverEvents";

function statusClass(status: HistoryStatus): string {
  switch (status) {
    case "added":
      return "text-emerald-300";
    case "removed":
      return "text-rose-300";
    case "changed":
      return "text-amber-300";
    default:
      return "text-slate-500";
  }
}

export function HistoryView({
  appid,
  appidParam,
  current,
  previous,
  path,
  nodeId,
  inputsReady,
}: {
  appid: number;
  appidParam: string;
  current: ManifestRef;
  previous: DepotManifest[];
  path: string;
  nodeId?: string;
  /// Whether `previous` is complete; querying earlier would fetch twice.
  inputsReady: boolean;
}) {
  const [onlyChanged, setOnlyChanged] = useState(false);
  // A version stays in the history while any of its branches is visible.
  const branches = useMemo(
    () => [...new Set(previous.flatMap((manifest) => manifest.branches))].sort(),
    [previous],
  );
  const branchFilter = useBranchFilter(appid, branches);
  const filteredPrevious = useMemo(
    () =>
      previous.filter((manifest) =>
        manifest.branches.some((branch) => !branchFilter.hidden.has(branch)),
      ),
    [branchFilter.hidden, previous],
  );
  const historyQuery = useQuery({
    queryKey: ["file-history", appid, current, filteredPrevious, path, nodeId],
    queryFn: () =>
      fetchFileHistory(appid, current, filteredPrevious.map(manifestRefOf), path, nodeId),
    enabled: path.length > 0 && inputsReady,
    staleTime: Infinity,
  });
  const [lastProgress, setLastProgress] = useState<FileHistoryProgress | null>(null);
  useServerEvent("file_history_progress", (data) => setLastProgress(data as FileHistoryProgress));
  const progress =
    lastProgress &&
    lastProgress.current.depot_id === current.depot_id &&
    lastProgress.current.manifest_id === current.manifest_id &&
    lastProgress.current.branch === current.branch &&
    lastProgress.path === path &&
    (lastProgress.node_id ?? undefined) === nodeId
      ? lastProgress
      : null;
  const treeQuery = useQuery({
    queryKey: [
      "file-structured",
      appid,
      current.depot_id,
      current.manifest_id,
      current.branch,
      path,
    ],
    queryFn: () =>
      fetchFileStructured(appid, current.depot_id, current.manifest_id, current.branch, path),
    enabled: nodeId != null,
    staleTime: Infinity,
  });
  const selectedNode = nodeId && treeQuery.data ? findNode(treeQuery.data.root, nodeId) : undefined;
  const entries = useMemo(() => historyQuery.data ?? [], [historyQuery.data]);
  const versions = useQueries({
    queries: entries.map((entry) => ({
      // Keyed without the branch: game info depends only on the manifest.
      queryKey: queryKeys.gameInfo(appid, entry.depot_id, entry.manifest_id),
      queryFn: () => fetchGameInfo(appid, entry.depot_id, entry.manifest_id, entry.branch),
      staleTime: Infinity,
    })),
  });
  const visibleEntries = onlyChanged
    ? entries.filter((entry) => entry.status !== "unchanged" && entry.status !== "initial")
    : entries;
  // The branch filter uses all tracked branches so it stays usable after filtering rows away.
  const entryBranches = new Set(entries.map((entry) => entry.branch));
  const showBranchColumn = entryBranches.size > 1;
  const showBranchFilter = branches.length > 1;

  return (
    <section>
      <div className="mb-3 flex items-center gap-3">
        <div className="min-w-0 flex-1">
          <h1 className="font-mono text-sm break-all">
            {path}
            {nodeId && (
              <>
                <span className="text-slate-600">{" :: "}</span>
                <Link
                  to="/apps/$appid/depots/$depotId/manifests/$manifestId/file"
                  params={{
                    appid: appidParam,
                    depotId: String(current.depot_id),
                    manifestId: current.manifest_id,
                  }}
                  search={{
                    branch: current.branch === "public" ? undefined : current.branch,
                    path,
                  }}
                  hash={nodeId}
                  className="text-sky-300 hover:underline"
                >
                  {selectedNode?.label ?? nodeId}
                </Link>
                {selectedNode?.badge && (
                  <span className="ml-1.5 font-sans text-xs text-slate-500">
                    {selectedNode.badge}
                  </span>
                )}
              </>
            )}
          </h1>
        </div>
        {/* Anchored to the header, not the table, whose width changes while filtering. */}
        <div className="flex shrink-0 items-center gap-2">
          <label
            className="flex cursor-pointer items-center gap-1.5 rounded border border-slate-700 px-3 py-1.5 text-sm whitespace-nowrap text-slate-300 select-none hover:border-slate-600"
            title="Hide versions where the file didn't change"
          >
            <input
              type="checkbox"
              checked={onlyChanged}
              onChange={(event) => setOnlyChanged(event.target.checked)}
              className="accent-sky-500"
            />
            Only changed
          </label>
          {showBranchFilter && (
            <BranchFilter
              branches={branches}
              hidden={branchFilter.hidden}
              onToggle={branchFilter.toggle}
              onShowAll={branchFilter.showAll}
              onHideAll={branchFilter.hideAll}
              onOnly={branchFilter.only}
              size="md"
            />
          )}
        </div>
      </div>

      {inputsReady && filteredPrevious.length <= 1 && (
        <p className="mb-3 text-sm text-slate-500">No other tracked manifests for this depot.</p>
      )}
      {historyQuery.isFetching && !historyQuery.data && (
        <p className="mb-3 flex items-center gap-2 text-sm text-slate-500">
          <Loader2 size={13} className="animate-spin" />
          Comparing versions
          {progress && (
            <span className="tabular-nums">
              {progress.done}/{progress.total}
            </span>
          )}
        </p>
      )}
      {historyQuery.error && (
        <ErrorBox title="History failed" error={historyQuery.error as Error} />
      )}

      {historyQuery.data && (
        <table className="text-left text-sm">
          <thead>
            <tr className="border-b border-slate-700">
              <th className="px-3 py-2">Status</th>
              <th className="px-3 py-2">Created</th>
              <th className="px-3 py-2">Version</th>
              {showBranchColumn && <th className="px-3 py-2">Branch</th>}
            </tr>
          </thead>
          <tbody>
            {visibleEntries.length === 0 && (
              <tr>
                <td colSpan={showBranchColumn ? 4 : 3} className="px-3 py-3 text-slate-500">
                  No versions match the filters.
                </td>
              </tr>
            )}
            {visibleEntries.map((entry) => {
              const index = entries.indexOf(entry);
              const creationTime = entry.creation_time;
              const gameVersion = versions[index]?.data?.engine?.data.bundle_version;
              const created =
                creationTime != null && creationTime > 0 ? formatDate(creationTime) : "—";
              const version = gameVersion ? `v${gameVersion}` : "—";
              return (
                <tr
                  key={`${entry.depot_id}-${entry.manifest_id}`}
                  className="border-b border-slate-800 hover:bg-slate-800"
                >
                  <td className="p-0">
                    <EntryLink
                      entry={entry}
                      appidParam={appidParam}
                      path={path}
                      primary
                      className={`capitalize ${statusClass(entry.status)}`}
                    >
                      {entry.status}
                    </EntryLink>
                  </td>
                  <td className="p-0">
                    <EntryLink
                      entry={entry}
                      appidParam={appidParam}
                      path={path}
                      className="text-slate-500 tabular-nums"
                    >
                      {created}
                    </EntryLink>
                  </td>
                  <td className="p-0">
                    <EntryLink
                      entry={entry}
                      appidParam={appidParam}
                      path={path}
                      className={version === "—" ? "text-slate-600" : "text-sky-300"}
                    >
                      {version}
                    </EntryLink>
                  </td>
                  {showBranchColumn && (
                    <td className="p-0">
                      <EntryLink
                        entry={entry}
                        appidParam={appidParam}
                        path={path}
                        className="text-slate-500"
                      >
                        {entry.branch}
                      </EntryLink>
                    </td>
                  )}
                </tr>
              );
            })}
          </tbody>
        </table>
      )}
    </section>
  );
}

function findNode(node: StructuredNode, id: string): StructuredNode | undefined {
  if (node.id === id) return node;
  for (const child of node.children) {
    const found = findNode(child, id);
    if (found) return found;
  }
  return undefined;
}

/// Link of one history cell: the diff to the previous version for changes, the file otherwise.
// Only the primary cell is focusable, so a row is a single tab stop.
function EntryLink({
  entry,
  appidParam,
  path,
  primary = false,
  className = "",
  children,
}: {
  entry: FileHistoryEntry;
  appidParam: string;
  path: string;
  primary?: boolean;
  className?: string;
  children: ReactNode;
}) {
  const params = {
    appid: appidParam,
    depotId: String(entry.depot_id),
    manifestId: entry.manifest_id,
  };
  const previous =
    entry.status === "changed" || entry.status === "added" ? entry.previous : undefined;
  if (previous) {
    return (
      <Link
        to="/apps/$appid/depots/$depotId/manifests/$manifestId/diff"
        params={params}
        search={{
          branch: entry.branch === "public" ? undefined : entry.branch,
          path,
          target_depot_id: previous.depot_id,
          target_manifest_id: previous.manifest_id,
          target_branch: previous.branch === "public" ? undefined : previous.branch,
        }}
        hash={entry.diff_node_id}
        title={`manifest ${entry.manifest_id}`}
        tabIndex={primary ? undefined : -1}
        aria-hidden={primary ? undefined : "true"}
        className={`block px-3 py-2 ${className}`}
      >
        {children}
      </Link>
    );
  }
  return (
    <Link
      to="/apps/$appid/depots/$depotId/manifests/$manifestId/file"
      params={params}
      search={{ branch: entry.branch === "public" ? undefined : entry.branch, path }}
      hash={entry.node_id}
      title={`manifest ${entry.manifest_id}`}
      tabIndex={primary ? undefined : -1}
      aria-hidden={primary ? undefined : "true"}
      className={`block px-3 py-2 ${className}`}
    >
      {children}
    </Link>
  );
}
