// TODO(ai-review): review for style and correctness
import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";

import { refreshFromSteam } from "../data/refresh";

declare global {
  // eslint-disable-next-line @typescript-eslint/consistent-type-definitions -- augmentation needs interface merging
  interface Window {
    // Injected by the native `--window` webview.
    __nativeWindow?: true;
  }
}

type RefreshState =
  | { phase: "running" }
  | { phase: "done"; changed: boolean }
  | { phase: "failed"; message: string };

const DONE_VISIBLE_MS = 1500;

export function RefreshToast() {
  const queryClient = useQueryClient();
  const [state, setState] = useState<RefreshState | null>(null);
  const running = useRef(false);

  useEffect(() => {
    if (!window.__nativeWindow) return;
    const onKey = (e: KeyboardEvent) => {
      if (!(e.ctrlKey || e.metaKey) || e.altKey || e.shiftKey || e.code !== "KeyR") return;
      e.preventDefault();
      // A second invalidate would cancel the running fetch and reject the first refresh.
      if (running.current) return;

      running.current = true;
      setState({ phase: "running" });
      refreshFromSteam(queryClient)
        .then(
          (changed) => setState({ phase: "done", changed }),
          (err: unknown) =>
            setState({
              phase: "failed",
              message: err instanceof Error ? err.message : String(err),
            }),
        )
        .finally(() => {
          running.current = false;
        });
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [queryClient]);

  useEffect(() => {
    if (state?.phase !== "done") return;
    const t = setTimeout(() => setState(null), DONE_VISIBLE_MS);
    return () => clearTimeout(t);
  }, [state]);

  if (!state) return null;

  const label =
    state.phase === "running"
      ? "Refreshing from Steam…"
      : state.phase === "failed"
        ? `Refresh failed: ${state.message}`
        : state.changed
          ? "Updated"
          : "Up to date";

  return (
    <div
      role="status"
      onClick={state.phase === "failed" ? () => setState(null) : undefined}
      className={`fixed right-3 bottom-3 z-50 max-w-md rounded border border-slate-700 surface-float px-3 py-1.5 text-sm shadow ${
        state.phase === "failed" ? "cursor-pointer" : ""
      }`}
    >
      {label}
    </div>
  );
}
