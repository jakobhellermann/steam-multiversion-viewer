// TODO(ai-review): review for style and correctness
import { useQueries, useQuery } from "@tanstack/react-query";
import { useEffect, useMemo, useRef, useState } from "react";
import {
  fetchFileDiffTargets,
  fetchGameInfo,
  fetchManifestDiffTargets,
  type AppInfo,
  type ExtraManifestEntry,
  type GameInfo,
  type ManifestRef,
  type ManifestStatusEntry,
} from "../data/api";
import { BranchFilterList } from "./BranchFilterList";
import {
  buildDepotGroups,
  diffTargetKey,
  filterGroupsByBranch,
  type CompareCandidate,
  type DepotGroup,
} from "./compareCandidates";
import { formatDate } from "../lib/format";
import { useBranchFilter } from "../lib/useBranchFilter";
import { queryKeys } from "../data/queryKeys";
import { useDebouncedValue } from "../lib/useDebouncedValue";

export { diffTargetKey };

export type FileContext = {
  appid: number;
  base: ManifestRef;
  path: string;
};

function candidateHref(
  appid: number,
  c: CompareCandidate,
  fileContext: FileContext | undefined,
): string {
  const params = new URLSearchParams();
  if (c.branch !== "public") params.set("branch", c.branch);
  if (fileContext) {
    params.set("path", fileContext.path);
    return `/apps/${appid}/depots/${c.depotId}/manifests/${c.manifestId}/file?${params.toString()}`;
  }
  const qs = params.toString();
  return `/apps/${appid}/depots/${c.depotId}/manifests/${c.manifestId}${qs ? `?${qs}` : ""}`;
}

/// Picks the manifests to compare the current one against.
export function CompareMenu({
  appInfo,
  extras,
  statuses,
  currentDepotId,
  currentManifestId,
  selected,
  onChange,
  error,
  fileContext,
  searchQuery,
  searchBase,
}: {
  appInfo: AppInfo;
  extras: ExtraManifestEntry[];
  statuses: ManifestStatusEntry[] | undefined;
  currentDepotId: number;
  currentManifestId: string;
  selected: Set<string>;
  onChange: (next: Set<string>) => void;
  error?: Error | null;
  /// Lists only manifests where this file differs.
  fileContext?: FileContext;
  /// Without `fileContext`: lists only manifests where a path matching the query differs.
  searchQuery?: string;
  searchBase?: ManifestRef;
}) {
  const [open, setOpen] = useState(false);
  // The search filter follows the search box, so it is only requested once the trigger is used.
  const [searchWanted, setSearchWanted] = useState(false);
  const [activeDepotId, setActiveDepotId] = useState<number | null>(currentDepotId);
  const rootRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      if (rootRef.current && !rootRef.current.contains(e.target as Node)) {
        setOpen(false);
      }
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setOpen(false);
    };
    document.addEventListener("mousedown", onDown);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onDown);
      document.removeEventListener("keydown", onKey);
    };
  }, [open]);
  const groups = useMemo<DepotGroup[]>(
    () => buildDepotGroups(appInfo, extras, statuses, currentDepotId, currentManifestId),
    [appInfo, extras, statuses, currentDepotId, currentManifestId],
  );

  const allCandidateBranches = useMemo(() => {
    const ordered: string[] = [];
    const seen = new Set<string>();
    for (const g of groups) {
      for (const c of g.candidates) {
        if (c.isCurrent) continue;
        for (const b of c.branches) {
          if (!seen.has(b)) {
            seen.add(b);
            ordered.push(b);
          }
        }
      }
    }
    return ordered;
  }, [groups]);
  const {
    hidden: hiddenBranches,
    toggle: toggleBranch,
    showAll: showAllBranches,
    hideAll: hideAllBranches,
    only: onlyBranch,
  } = useBranchFilter(appInfo.appid, allCandidateBranches);
  const [branchMenuOpen, setBranchMenuOpen] = useState(false);
  useEffect(() => {
    if (!open) setBranchMenuOpen(false);
  }, [open]);

  const others = useMemo<ManifestRef[]>(() => {
    if (!fileContext) return [];
    return groups.flatMap((g) =>
      g.candidates
        .filter((c) => !c.isCurrent)
        .map((c) => ({
          depot_id: c.depotId,
          manifest_id: c.manifestId,
          branch: c.branch,
        })),
    );
  }, [fileContext, groups]);
  const fileDiff = useQuery({
    queryKey: [
      "file-diff-targets",
      fileContext?.appid,
      fileContext?.base.depot_id,
      fileContext?.base.manifest_id,
      fileContext?.path,
      // Sorted: candidates get reordered once creation times load.
      others
        .map((r) => `${r.depot_id}/${r.manifest_id}`)
        .sort()
        .join(","),
    ],
    queryFn: () =>
      fetchFileDiffTargets(fileContext!.appid, fileContext!.base, others, fileContext!.path),
    // Fetched before the menu opens so it opens filtered.
    enabled: fileContext != null && others.length > 0,
    staleTime: Infinity,
    // A POST the HTTP cache doesn't store; manifests are immutable.
    gcTime: 60 * 60 * 1000,
    placeholderData: (prev) => prev,
  });
  const fileStatusByKey = useMemo(() => {
    const map = new Map<string, "same" | "different" | "missing">();
    if (!fileDiff.data) return map;
    for (const s of fileDiff.data) {
      const key = diffTargetKey(s.depot_id, s.manifest_id, currentDepotId);
      map.set(key, s.status);
    }
    return map;
  }, [fileDiff.data, currentDepotId]);

  const settledQuery = useDebouncedValue(searchQuery?.trim() ?? "", 200);
  const searchActive = !fileContext && !!searchBase && settledQuery.length > 0;
  const searchOthers = useMemo<ManifestRef[]>(() => {
    if (!searchActive) return [];
    return groups.flatMap((g) =>
      g.candidates
        .filter((c) => !c.isCurrent)
        .map((c) => ({
          depot_id: c.depotId,
          manifest_id: c.manifestId,
          branch: c.branch,
        })),
    );
  }, [searchActive, groups]);
  const searchDiff = useQuery({
    queryKey: [
      "manifest-diff-targets",
      searchBase?.depot_id,
      searchBase?.manifest_id,
      searchBase?.branch,
      settledQuery,
      searchOthers
        .map((r) => `${r.depot_id}/${r.manifest_id}`)
        .sort()
        .join(","),
    ],
    queryFn: () => fetchManifestDiffTargets(appInfo.appid, searchBase!, searchOthers, settledQuery),
    enabled: (open || searchWanted) && searchActive && searchOthers.length > 0,
    staleTime: Infinity,
    gcTime: 60 * 60 * 1000,
    placeholderData: (prev) => prev,
  });
  const searchKeptKeys = useMemo<Set<string> | null>(() => {
    if (!searchActive) return null;
    if (!searchDiff.data) return null;
    const out = new Set<string>();
    for (const t of searchDiff.data) {
      out.add(diffTargetKey(t.depot_id, t.manifest_id, currentDepotId));
    }
    return out;
  }, [searchActive, searchDiff.data, currentDepotId]);

  const visibleGroups = useMemo<DepotGroup[]>(() => {
    const filterBranches = (gs: DepotGroup[]) =>
      filterGroupsByBranch(gs, hiddenBranches, currentDepotId);
    if (fileContext) {
      // Empty until loaded: the unfiltered list would flash before collapsing.
      if (!fileDiff.data) return [];
      const filtered = groups.map((g) => ({
        ...g,
        // `missing` has nothing to compare against.
        candidates: g.candidates.filter(
          (c) => c.isCurrent || fileStatusByKey.get(c.key) === "different",
        ),
      }));
      // The current depot stays, so its pane can say it has no differing manifests.
      return filterBranches(
        filtered.filter((g) => g.depotId === currentDepotId || g.candidates.length > 0),
      );
    }
    if (searchActive) {
      if (!searchKeptKeys) return [];
      const filtered = groups.map((g) => ({
        ...g,
        candidates: g.candidates.filter((c) => c.isCurrent || searchKeptKeys.has(c.key)),
      }));
      return filterBranches(
        filtered.filter((g) => g.depotId === currentDepotId || g.candidates.length > 0),
      );
    }
    return filterBranches(groups);
  }, [
    groups,
    fileContext,
    fileDiff.data,
    fileStatusByKey,
    currentDepotId,
    searchActive,
    searchKeptKeys,
    hiddenBranches,
  ]);

  useEffect(() => {
    if (!open) return;
    if (!visibleGroups.find((g) => g.depotId === activeDepotId)) {
      setActiveDepotId(visibleGroups[0]?.depotId ?? null);
    }
  }, [open, visibleGroups, activeDepotId]);

  const candidates = useMemo(() => visibleGroups.flatMap((g) => g.candidates), [visibleGroups]);
  const gameInfoQueries = useQueries({
    queries: candidates.map((c) => ({
      queryKey: queryKeys.gameInfo(appInfo.appid, c.depotId, c.manifestId),
      queryFn: () => fetchGameInfo(appInfo.appid, c.depotId, c.manifestId, c.branch),
      enabled: open,
      staleTime: Infinity,
      gcTime: 30 * 60 * 1000,
    })),
  });
  const bundleVersionByKey = useMemo(() => {
    const map = new Map<string, string>();
    candidates.forEach((c, i) => {
      const data = gameInfoQueries[i]?.data as GameInfo | undefined;
      const v = data?.engine?.engine === "unity" ? data.engine.data.bundle_version : undefined;
      if (v) map.set(c.key, v);
    });
    return map;
  }, [candidates, gameInfoQueries]);

  const activeGroup = visibleGroups.find((g) => g.depotId === activeDepotId) ?? visibleGroups[0];
  const toggle = (key: string) => {
    const next = new Set(selected);
    if (next.has(key)) next.delete(key);
    else next.add(key);
    onChange(next);
  };
  const count = selected.size;
  const shownBranches = allCandidateBranches.filter((b) => !hiddenBranches.has(b));
  const branchLabel =
    hiddenBranches.size === 0
      ? "all"
      : shownBranches.length === 0
        ? "none"
        : shownBranches.length === 1
          ? shownBranches[0]
          : `${shownBranches.length} of ${allCandidateBranches.length}`;
  return (
    <div ref={rootRef} className="relative">
      <button
        type="button"
        onClick={() => setOpen((o) => !o)}
        onMouseEnter={() => setSearchWanted(true)}
        onFocus={() => setSearchWanted(true)}
        className={`dropdown-trigger ${
          count > 0
            ? "border-sky-700 bg-sky-950/40 text-sky-200 hover:bg-sky-900/40"
            : "border-slate-700 text-slate-300 hover:border-slate-600"
        }`}
        aria-haspopup="dialog"
        aria-expanded={open}
        title="Show only files that differ from selected manifests"
      >
        Compare to{count > 0 && <span className="ml-1.5 tabular-nums">({count})</span>}
      </button>
      {open && (
        <div className="dropdown-panel -right-25 z-10 flex max-h-96 w-128 surface-float">
          <div className="flex w-56 flex-col border-r border-slate-800">
            {allCandidateBranches.length > 1 && (
              <div className="relative z-20 shrink-0 border-b border-slate-800">
                <button
                  type="button"
                  onClick={() => setBranchMenuOpen((o) => !o)}
                  aria-expanded={branchMenuOpen}
                  className="flex w-full items-center justify-between gap-2 px-3 py-1.5 text-xs text-slate-400 hover:bg-slate-700/60"
                >
                  <span className="truncate">
                    Branches: <span className="text-slate-300">{branchLabel}</span>
                  </span>
                  <span className="text-slate-500">{branchMenuOpen ? "▲" : "▼"}</span>
                </button>
                {branchMenuOpen && (
                  <div className="dropdown-panel left-0 z-20 flex max-h-72 w-48 flex-col overflow-hidden surface-float">
                    <BranchFilterList
                      branches={allCandidateBranches}
                      hidden={hiddenBranches}
                      onToggle={toggleBranch}
                      onShowAll={showAllBranches}
                      onHideAll={hideAllBranches}
                      onOnly={onlyBranch}
                    />
                  </div>
                )}
              </div>
            )}
            <div className="flex shrink-0 items-center justify-between border-b border-slate-800 px-3 py-1.5 text-xs text-slate-400">
              <span className="tabular-nums">compare to...</span>
              {count > 0 && (
                <button
                  type="button"
                  onClick={() => onChange(new Set())}
                  className="text-slate-500 hover:text-slate-200"
                >
                  clear
                </button>
              )}
            </div>
            <div className="flex-1 overflow-auto">
              {visibleGroups.length === 0 ? (
                <p className="px-3 py-2 text-sm text-slate-500">
                  {fileContext && fileDiff.isFetching
                    ? "Checking which manifests differ…"
                    : fileContext
                      ? "No manifests where this file differs."
                      : searchActive && searchDiff.isFetching
                        ? "Checking which manifests differ…"
                        : searchActive
                          ? "No manifests with changes in the search results."
                          : "No other manifests."}
                </p>
              ) : (
                <ul>
                  {visibleGroups.map((g) => {
                    const isActive = g.depotId === activeGroup?.depotId;
                    const selectedHere = g.candidates.reduce(
                      (n, c) => n + (selected.has(c.key) ? 1 : 0),
                      0,
                    );
                    return (
                      <li key={g.depotId}>
                        <button
                          type="button"
                          onClick={() => setActiveDepotId(g.depotId)}
                          className={`flex w-full items-center gap-2 px-3 py-1.5 text-left text-sm ${
                            isActive
                              ? "bg-slate-700 text-slate-100"
                              : "text-slate-300 hover:bg-slate-700/60"
                          }`}
                        >
                          <span className="min-w-0 flex-1">
                            <span className="block truncate">
                              {g.depotId === currentDepotId ? (
                                <span>This depot</span>
                              ) : (
                                <span>depot {g.depotId}</span>
                              )}
                            </span>
                            <span className="block truncate text-xs text-slate-500">{g.label}</span>
                          </span>
                          <span className="text-xs text-slate-500 tabular-nums">
                            {selectedHere > 0 ? `${selectedHere}/` : ""}
                            {g.candidates.length}
                          </span>
                        </button>
                      </li>
                    );
                  })}
                </ul>
              )}
            </div>
          </div>
          <div className="flex-1 overflow-auto">
            {error && (
              <p className="border-b border-slate-800 px-3 py-2 text-xs text-red-300">
                Diff failed: {error.message}
              </p>
            )}
            {!activeGroup ? (
              <p className="px-3 py-2 text-sm text-slate-500">Pick a depot on the left.</p>
            ) : activeGroup.candidates.length === 0 ? (
              <p className="px-3 py-2 text-sm text-slate-500">
                {fileContext
                  ? "No manifests where this file differs."
                  : searchActive
                    ? "No manifests with changes in the search results."
                    : "No manifests in this depot."}
              </p>
            ) : (
              <ul>
                {activeGroup.candidates.map((c) => {
                  const checked = selected.has(c.key);
                  if (c.isCurrent) {
                    return (
                      <li key={c.key}>
                        <div
                          aria-disabled="true"
                          className="flex w-full items-center gap-2 px-3 py-1 text-left text-sm text-slate-500"
                        >
                          <span aria-hidden="true" className="inline-block w-3 text-center">
                            •
                          </span>
                          <span className="min-w-0 flex-1">
                            <span
                              className={`block truncate tabular-nums ${
                                bundleVersionByKey.has(c.key) ? "" : "font-mono"
                              }`}
                              title={bundleVersionByKey.has(c.key) ? c.manifestId : undefined}
                            >
                              {bundleVersionByKey.get(c.key) ?? `${c.manifestId.slice(0, 8)}…`}
                            </span>
                            <span className="block truncate text-xs text-slate-600">
                              {c.creationTime > 0 ? formatDate(c.creationTime) : "date unknown"}
                            </span>
                          </span>
                          <span className="truncate text-xs">{c.branch}</span>
                        </div>
                      </li>
                    );
                  }
                  return (
                    <li key={c.key}>
                      {/* A link so modifier and middle clicks open the candidate on its own. */}
                      <a
                        href={candidateHref(appInfo.appid, c, fileContext)}
                        onClick={(e) => {
                          if (e.button !== 0 || e.metaKey || e.ctrlKey || e.altKey) return;
                          e.preventDefault();
                          toggle(c.key);
                        }}
                        aria-pressed={checked}
                        className={`flex w-full cursor-pointer items-center gap-2 px-3 py-1 text-left text-sm select-none ${
                          checked
                            ? "bg-sky-950/40 text-slate-100 hover:bg-sky-900/40"
                            : "text-slate-300 hover:bg-slate-700/60"
                        }`}
                      >
                        <span
                          aria-hidden="true"
                          className={`inline-block w-3 text-center ${
                            checked ? "text-sky-400" : "text-transparent"
                          }`}
                        >
                          ✓
                        </span>
                        <span className="min-w-0 flex-1">
                          <span
                            className={`block truncate tabular-nums ${
                              bundleVersionByKey.has(c.key) ? "" : "font-mono"
                            }`}
                            title={bundleVersionByKey.has(c.key) ? c.manifestId : undefined}
                          >
                            {bundleVersionByKey.get(c.key) ?? `${c.manifestId.slice(0, 8)}…`}
                          </span>
                          <span
                            className={`block truncate text-xs ${
                              checked ? "text-slate-400" : "text-slate-500"
                            }`}
                          >
                            {c.creationTime > 0 ? formatDate(c.creationTime) : "date unknown"}
                          </span>
                        </span>
                        <span
                          className={`truncate text-xs ${
                            checked ? "text-slate-400" : "text-slate-500"
                          }`}
                        >
                          {c.branch}
                        </span>
                      </a>
                    </li>
                  );
                })}
              </ul>
            )}
          </div>
        </div>
      )}
    </div>
  );
}
