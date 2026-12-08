// TODO(ai-review): review for style and correctness
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { fetchMountStatus, type ProjfsEnableOutcome, startMount, stopMount } from "../data/api";
import { queryKeys } from "../data/queryKeys";

/// Header icon-button that toggles the depot mount.
export function MountToggle() {
  const qc = useQueryClient();
  const status = useQuery({ queryKey: queryKeys.mountStatus(), queryFn: fetchMountStatus });

  const [info, setInfo] = useState<string | null>(null);

  const mutation = useMutation({
    mutationFn: async () => {
      if (status.data?.state === "mounted") {
        return { action: "stopped" as const, status: await stopMount() };
      }
      return { action: "started" as const, result: await startMount() };
    },
    onSuccess: (data) => {
      if (data.action === "stopped") {
        qc.setQueryData(queryKeys.mountStatus(), data.status);
        return;
      }
      const r = data.result;
      if (r.kind === "mounted") {
        qc.setQueryData(queryKeys.mountStatus(), { state: "mounted", mountpoint: r.mountpoint });
        setInfo(`${r.mountpoint}`);
        return;
      }
      // ProjFS was off: the backend ran the enable prompt instead of mounting.
      setInfo(projfsMessage(r.outcome));
      qc.invalidateQueries({ queryKey: queryKeys.mountStatus() });
    },
    // The backend state may have diverged from ours; refetch before the next click.
    onError: () => qc.invalidateQueries({ queryKey: queryKeys.mountStatus() }),
  });

  const mounted = status.data?.state === "mounted";
  const title = mutation.error
    ? `Mount: ${(mutation.error as Error).message}`
    : mounted
      ? `Mounted at ${status.data?.state === "mounted" ? status.data.mountpoint : ""}`
      : "Mount (idle) — click to mount the depot tree";

  const lastError = mutation.error as Error | null;

  const popoverRef = useRef<HTMLDivElement | null>(null);
  useEffect(() => {
    if (!lastError && !info) return;
    function onDown(e: MouseEvent) {
      if (!(e.target instanceof Node)) return;
      if (popoverRef.current?.contains(e.target)) return;
      mutation.reset();
      setInfo(null);
    }
    // Attach after the click that opened the popover has finished.
    const id = window.setTimeout(() => window.addEventListener("mousedown", onDown), 0);
    return () => {
      window.clearTimeout(id);
      window.removeEventListener("mousedown", onDown);
    };
  }, [lastError, info, mutation]);

  return (
    <div className="relative">
      <button
        type="button"
        onClick={() => mutation.mutate()}
        // Start vs. stop needs the status: the backend may still be mounted from a previous session.
        disabled={mutation.isPending || status.isPending || status.data === undefined}
        className={`relative rounded p-1 ${
          mounted ? "text-sky-400 hover:text-sky-300" : "text-slate-400 hover:text-sky-400"
        } disabled:opacity-50`}
        aria-label={mounted ? "Unmount" : "Mount"}
        title={title}
      >
        <svg
          xmlns="http://www.w3.org/2000/svg"
          width="20"
          height="20"
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          strokeWidth="2"
          strokeLinecap="round"
          strokeLinejoin="round"
        >
          <path d="M20 10a1 1 0 0 0 1-1V6a1 1 0 0 0-1-1h-2.5l-1-1.5a1 1 0 0 0-.8-.5H12a1 1 0 0 0-1 1v5a1 1 0 0 0 1 1z" />
          <path d="M20 21a1 1 0 0 0 1-1v-3a1 1 0 0 0-1-1h-7a1 1 0 0 0-1 1v3a1 1 0 0 0 1 1z" />
          <path d="M3 5v14a2 2 0 0 0 2 2h3" />
          <path d="M3 12h5" />
        </svg>
        {mounted && (
          <span
            aria-hidden
            className="absolute top-0 right-0 h-2 w-2 rounded-full bg-emerald-400 ring-2 ring-slate-900"
          />
        )}
      </button>
      {lastError ? (
        <div
          ref={popoverRef}
          role="alert"
          className="absolute top-full right-0 z-50 mt-2 w-96 space-y-1 rounded-md border border-red-700 bg-red-950/95 px-4 py-3 text-sm text-red-100 shadow-xl"
        >
          <div className="font-semibold text-red-300">Mount failed</div>
          <div className="font-mono leading-snug wrap-break-word whitespace-pre-wrap">
            {lastError.message}
          </div>
        </div>
      ) : (
        info && (
          <div
            ref={popoverRef}
            role="status"
            className="absolute top-full right-0 z-50 mt-2 w-96 rounded-md border border-sky-700 bg-sky-950/95 px-3 py-1.5 text-sm text-sky-100 shadow-xl"
          >
            {/* Inline so a selection ends at the text: WebKitGTK paints a selection reaching the
                block's end out to its edge. */}
            <span className="select-all">{info}</span>
          </div>
        )
      )}
    </div>
  );
}

function projfsMessage(outcome: ProjfsEnableOutcome): string {
  switch (outcome) {
    case "enabled":
      return "ProjFS enabled — click Mount again to mount the depot tree.";
    case "restart_needed":
      return "ProjFS enabled. Restart Windows, then click Mount again.";
    case "cancelled":
      return "ProjFS was not enabled (the prompt was dismissed).";
  }
}
