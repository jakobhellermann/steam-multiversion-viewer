// TODO(ai-review): review for style and correctness
import { useQueryClient } from "@tanstack/react-query";
import { useMemo, useState } from "react";

export type BranchFilter = {
  hidden: Set<string>;
  toggle: (name: string) => void;
  showAll: () => void;
  hideAll: () => void;
  only: (name: string) => void;
};

function defaultHidden(branches: string[]): Set<string> {
  return branches.includes("public") ? new Set(branches.filter((b) => b !== "public")) : new Set();
}

/// Per-app branch visibility, kept in the query cache so it survives navigation.
/// Read once on mount: its users are never mounted at the same time.
/// `pin` captures the scroll position before a change and returns its restore.
export function useBranchFilter(
  appid: number,
  branches: string[],
  pin?: () => () => void,
): BranchFilter {
  const queryClient = useQueryClient();
  const key = ["branch-filter", appid] as const;
  // `null` until the user chooses; the default must follow `branches`, which load after mount.
  const [stored, setStored] = useState<Set<string> | null>(
    () => queryClient.getQueryData<Set<string>>(key) ?? null,
  );
  // `branches` is a new array every render. Branch names contain no spaces.
  const branchKey = branches.join(" ");
  // eslint-disable-next-line react-hooks/exhaustive-deps
  const fallback = useMemo(() => defaultHidden(branches), [branchKey]);
  const hidden = stored ?? fallback;
  const set = (next: Set<string> | ((prev: Set<string>) => Set<string>)) => {
    const restore = pin?.();
    setStored((prev) => {
      const base = prev ?? defaultHidden(branches);
      const value = typeof next === "function" ? next(base) : next;
      queryClient.setQueryData(key, value);
      return value;
    });
    if (restore) requestAnimationFrame(restore);
  };
  return {
    hidden,
    toggle: (name) =>
      set((prev) => {
        const n = new Set(prev);
        if (n.has(name)) n.delete(name);
        else n.add(name);
        return n;
      }),
    showAll: () => set(new Set()),
    hideAll: () => set(new Set(branches)),
    only: (name) => set(new Set(branches.filter((b) => b !== name))),
  };
}
