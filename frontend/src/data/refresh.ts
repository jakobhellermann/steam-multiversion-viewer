// TODO(ai-review): review for style and correctness
import type { QueryClient, QueryKey } from "@tanstack/react-query";

import { queryKeys } from "./queryKeys";

const steamBacked: QueryKey[] = [queryKeys.library(), ["app"]];

/// Resolves to whether any active query's data changed.
export async function refreshFromSteam(queryClient: QueryClient): Promise<boolean> {
  const cache = queryClient.getQueryCache();
  const active = steamBacked.flatMap((queryKey) => cache.findAll({ queryKey, type: "active" }));
  const before = active.map((q) => q.state.data);

  await Promise.all(
    steamBacked.map((queryKey) =>
      queryClient.invalidateQueries({ queryKey, refetchType: "active" }, { throwOnError: true }),
    ),
  );

  // Structural sharing keeps the reference of unchanged data.
  return active.some((q, i) => q.state.data !== before[i]);
}
