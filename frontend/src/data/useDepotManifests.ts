// TODO(ai-review): review for style and correctness
import type { UseQueryResult } from "@tanstack/react-query";
import { useMemo } from "react";

import { type AppInfo, type ExtraManifestEntry, type ManifestRef } from "./api";
import { useAppInfo, useExtraManifests } from "./appManifests";

/// A manifest can be the head of several branches; `branch` is the one sent to the backend,
/// `public` when possible.
export type DepotManifest = ManifestRef & { branches: string[] };

export function manifestRefOf(manifest: DepotManifest): ManifestRef {
  return {
    depot_id: manifest.depot_id,
    manifest_id: manifest.manifest_id,
    branch: manifest.branch,
  };
}

/// Tracked manifests of a depot: branch heads and extras, one entry per manifest id.
/// `seed` adds one that neither list contains, e.g. from a deep link.
export function depotManifestRefs(
  appInfo: AppInfo | undefined,
  extras: ExtraManifestEntry[] | undefined,
  depotId: number,
  seed?: { manifest_id: string; branch: string },
): DepotManifest[] {
  const byId = new Map<string, DepotManifest>();
  const add = (manifestId: string, branch: string) => {
    let manifest = byId.get(manifestId);
    if (!manifest) {
      manifest = { depot_id: depotId, manifest_id: manifestId, branch, branches: [] };
      byId.set(manifestId, manifest);
    }
    if (!manifest.branches.includes(branch)) {
      manifest.branches.push(branch);
    }
  };
  if (seed) {
    add(seed.manifest_id, seed.branch);
  }
  const depot = appInfo?.depots.find((entry) => entry.depot_id === depotId);
  for (const manifest of depot?.manifests ?? []) {
    add(manifest.manifest_id, manifest.branch);
  }
  for (const extra of extras ?? []) {
    if (extra.depot_id !== depotId) continue;
    add(extra.manifest_id, extra.branch ?? "public");
  }
  return [...byId.values()].map((manifest) => ({
    ...manifest,
    branch: manifest.branches.includes("public") ? "public" : manifest.branch,
  }));
}

/// `ready` once the manifest list is complete.
export function useDepotManifests(
  appid: number,
  depotId: number,
  seed?: { manifest_id: string; branch: string },
): {
  appInfo: UseQueryResult<AppInfo>;
  extras: UseQueryResult<ExtraManifestEntry[]>;
  manifests: DepotManifest[];
  ready: boolean;
} {
  const appInfo = useAppInfo(appid);
  const extras = useExtraManifests(appid);
  const seedId = seed?.manifest_id;
  const seedBranch = seed?.branch;
  const manifests = useMemo(
    () =>
      depotManifestRefs(
        appInfo.data,
        extras.data,
        depotId,
        seedId != null && seedBranch != null
          ? { manifest_id: seedId, branch: seedBranch }
          : undefined,
      ),
    [appInfo.data, extras.data, depotId, seedId, seedBranch],
  );
  return { appInfo, extras, manifests, ready: appInfo.isSuccess && extras.isSuccess };
}
