// TODO(ai-review): review for style and correctness
//! Candidate list of the compare menu.
import type { AppInfo, ExtraManifestEntry, ManifestStatusEntry } from "../data/api";

export type CompareCandidate = {
  key: string;
  depotId: number;
  manifestId: string;
  /// Shown and sent to the backend; one of `branches` that the filter doesn't hide.
  branch: string;
  /// Every branch whose head is this manifest.
  branches: string[];
  creationTime: number;
  isCurrent: boolean;
};

export type DepotGroup = {
  depotId: number;
  label: string;
  candidates: CompareCandidate[];
};

/// `compare_to` URL key: bare manifest id within the depot, `<depot>-<manifest>` across depots.
export function diffTargetKey(depotId: number, manifestId: string, currentDepotId: number): string {
  return depotId === currentDepotId ? manifestId : `${depotId}-${manifestId}`;
}

/// One candidate per manifest, newest first, grouped by depot with the current depot first.
export function buildDepotGroups(
  appInfo: AppInfo,
  extras: ExtraManifestEntry[],
  statuses: ManifestStatusEntry[] | undefined,
  currentDepotId: number,
  currentManifestId: string,
): DepotGroup[] {
  const creationByKey = new Map<string, number>();
  for (const s of statuses ?? []) {
    creationByKey.set(`${s.depot_id}/${s.manifest_id}`, s.creation_time);
  }
  const groupMap = new Map<number, DepotGroup>();
  const byKey = new Map<string, CompareCandidate>();
  const add = (depotId: number, manifestId: string, branch: string) => {
    const group = groupMap.get(depotId);
    if (!group) return;
    const mk = `${depotId}/${manifestId}`;
    let cand = byKey.get(mk);
    if (!cand) {
      cand = {
        key: diffTargetKey(depotId, manifestId, currentDepotId),
        depotId,
        manifestId,
        branch,
        branches: [],
        creationTime: creationByKey.get(mk) ?? 0,
        isCurrent: depotId === currentDepotId && manifestId === currentManifestId,
      };
      byKey.set(mk, cand);
      group.candidates.push(cand);
    }
    if (!cand.branches.includes(branch)) cand.branches.push(branch);
  };
  for (const d of appInfo.depots) {
    const tag = [d.oslist, d.osarch, d.language].filter(Boolean).join(" · ");
    const label = tag ? `depot ${d.depot_id} · ${tag}` : `depot ${d.depot_id}`;
    groupMap.set(d.depot_id, { depotId: d.depot_id, label, candidates: [] });
    for (const m of d.manifests) add(d.depot_id, m.manifest_id, m.branch);
  }
  for (const e of extras) add(e.depot_id, e.manifest_id, e.branch ?? "public");
  for (const g of groupMap.values()) {
    g.candidates.sort((a, b) => {
      if (b.creationTime !== a.creationTime) return b.creationTime - a.creationTime;
      return a.manifestId.localeCompare(b.manifestId);
    });
  }
  return [...groupMap.values()]
    .filter((g) => g.candidates.length > 0)
    .sort((a, b) => {
      if (a.depotId === currentDepotId) return -1;
      if (b.depotId === currentDepotId) return 1;
      return a.depotId - b.depotId;
    });
}

/// Keeps the current manifest and the current depot, even when filtered out.
export function filterGroupsByBranch(
  groups: DepotGroup[],
  hidden: Set<string>,
  currentDepotId: number,
): DepotGroup[] {
  if (hidden.size === 0) return groups;
  return groups
    .map((g) => ({
      ...g,
      candidates: g.candidates
        .filter((c) => c.isCurrent || c.branches.some((b) => !hidden.has(b)))
        .map((c) =>
          c.isCurrent || !hidden.has(c.branch)
            ? c
            : { ...c, branch: c.branches.find((b) => !hidden.has(b)) ?? c.branch },
        ),
    }))
    .filter((g) => g.depotId === currentDepotId || g.candidates.length > 0);
}
