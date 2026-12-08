// TODO(ai-review): review for style and correctness
import { useEffect, useRef, useState } from "react";
import { cancelDownloads, type DownloadStats } from "../data/api";
import { consumeShowImmediately } from "../lib/downloadsUiSignal";
import { useServerEvent } from "../data/serverEvents";
import { formatBytes } from "../lib/format";

/// Chunk download progress panel.
export function DownloadsDrawer() {
  const [stats, setStats] = useState<DownloadStats | null>(null);
  // Rate is the slope over a sliding window, which smooths bursty chunk completions.
  const samples = useRef<{ ts: number; bytes: number }[]>([]);
  const RATE_WINDOW_MS = 3000;
  const [rate, setRate] = useState(0);
  const runStart = useRef<{ ts: number; bytes: number } | null>(null);
  const [overallRate, setOverallRate] = useState(0);
  const rootRef = useRef<HTMLDivElement>(null);

  const activeNow =
    stats != null && stats.chunks_completed + stats.chunks_failed < stats.chunks_total;

  // Implicit downloads (e.g. opening a file) only show the drawer once they outlast VISIBLE_DELAY_MS.
  const VISIBLE_DELAY_MS = 2000;
  const [visible, setVisible] = useState(false);
  const activeStartedAt = useRef<number | null>(null);
  useEffect(() => {
    if (!stats || stats.chunks_total === 0) {
      activeStartedAt.current = null;
      setVisible(false);
      return;
    }
    if (!visible && consumeShowImmediately()) {
      setVisible(true);
      return;
    }
    if (activeNow && activeStartedAt.current == null) {
      activeStartedAt.current = performance.now();
    }
    if (visible || !activeNow) return;
    const startedAt = activeStartedAt.current ?? performance.now();
    const remaining = startedAt + VISIBLE_DELAY_MS - performance.now();
    if (remaining <= 0) {
      setVisible(true);
      return;
    }
    const t = window.setTimeout(() => setVisible(true), remaining);
    return () => window.clearTimeout(t);
  }, [stats, activeNow, visible]);

  // idleSince is a timestamp so the countdown bar can animate without a ticker.
  const IDLE_TIMEOUT_MS = 2000;
  const EXIT_DURATION_MS = 250;
  const [idleSince, setIdleSince] = useState<number | null>(null);
  const [exiting, setExiting] = useState(false);
  useEffect(() => {
    if (!stats || stats.chunks_total === 0) {
      setIdleSince(null);
      setExiting(false);
      return;
    }
    if (activeNow) {
      setIdleSince(null);
      setExiting(false);
      return;
    }
    setIdleSince((prev) => prev ?? performance.now());
  }, [stats, activeNow]);
  useEffect(() => {
    if (idleSince == null) return;
    const remaining = idleSince + IDLE_TIMEOUT_MS - performance.now();
    const t = window.setTimeout(() => setExiting(true), Math.max(0, remaining));
    return () => window.clearTimeout(t);
  }, [idleSince]);
  useEffect(() => {
    if (!exiting) return;
    const t = window.setTimeout(() => {
      cancelDownloads().catch(() => {
        /* SSE will redeliver state regardless */
      });
    }, EXIT_DURATION_MS);
    return () => window.clearTimeout(t);
  }, [exiting]);
  // Dismissing means resetting the backend stats, so only a settled panel closes on click outside.
  useEffect(() => {
    const onDown = (e: MouseEvent) => {
      if (activeNow) return;
      if (rootRef.current && !rootRef.current.contains(e.target as Node)) {
        cancelDownloads().catch(() => {
          /* SSE will redeliver state regardless */
        });
      }
    };
    document.addEventListener("mousedown", onDown);
    return () => document.removeEventListener("mousedown", onDown);
  }, [activeNow]);

  useServerEvent("stats", (data) => {
    const s = data as DownloadStats;
    setStats(s);
    const now = performance.now();
    // Cancel zeroes bytes_completed; a shrinking value would give a negative slope.
    if (
      samples.current.length > 0 &&
      s.bytes_completed < samples.current[samples.current.length - 1].bytes
    ) {
      samples.current = [];
      runStart.current = null;
      setOverallRate(0);
    }
    samples.current.push({ ts: now, bytes: s.bytes_completed });
    const cutoff = now - RATE_WINDOW_MS;
    while (samples.current.length > 2 && samples.current[0].ts < cutoff) {
      samples.current.shift();
    }
    if (samples.current.length >= 2) {
      const first = samples.current[0];
      const last = samples.current[samples.current.length - 1];
      const dt = (last.ts - first.ts) / 1000;
      if (dt > 0.1) {
        setRate(Math.max(0, (last.bytes - first.bytes) / dt));
      }
    }
    if (runStart.current == null && s.bytes_total > 0) {
      runStart.current = { ts: now, bytes: s.bytes_completed };
    }
    if (runStart.current != null) {
      const dt = (now - runStart.current.ts) / 1000;
      const delivered = s.bytes_completed - runStart.current.bytes;
      if (dt > 0.05 && delivered > 0) {
        setOverallRate(delivered / dt);
      }
    }
    // Downloads finishing within one SSE frame have dt≈0; clamp it.
    const finished = s.chunks_completed + s.chunks_failed === s.chunks_total;
    if (finished && runStart.current != null) {
      const dt = (now - runStart.current.ts) / 1000;
      if (dt < 0.1 && s.bytes_completed > 0) {
        setOverallRate(s.bytes_completed / Math.max(dt, 0.1));
      }
    }
    // Don't invalidate page queries here: a manifest the CDN refuses would refetch and fail in a loop.
  });

  if (!stats || stats.chunks_total === 0) return null;
  if (!visible) return null;

  const done = stats.chunks_completed + stats.chunks_failed;
  const pct = Math.min(100, (done / stats.chunks_total) * 100);
  const bytesPct =
    stats.bytes_total === 0 ? 0 : Math.min(100, (stats.bytes_completed / stats.bytes_total) * 100);
  const remainingBytes = Math.max(0, stats.bytes_total - stats.bytes_completed);
  const etaSecs = rate > 0 ? remainingBytes / rate : null;
  const active = done < stats.chunks_total;

  return (
    <div
      ref={rootRef}
      className={`fixed top-3 right-3 z-50 w-80 transition-opacity duration-250 motion-reduce:transition-none ${
        exiting ? "opacity-0" : "opacity-100"
      }`}
    >
      <div className="flex items-stretch gap-3 rounded-t border border-slate-700 surface-float px-3 py-2 shadow">
        <span
          className={`inline-block h-2 w-2 self-center rounded-full ${active ? "animate-pulse bg-sky-400" : stats.chunks_failed > 0 ? "bg-amber-400" : "bg-emerald-400"}`}
        />
        <span className="self-center text-sm font-medium">
          {active ? "Downloading" : stats.chunks_failed > 0 ? "Done (errors)" : "Done"}
        </span>
        <span className="ml-auto self-center text-xs text-slate-400 tabular-nums">
          {formatBytes(stats.bytes_completed)} / {formatBytes(stats.bytes_total)}
        </span>
        {!active && (
          <button
            type="button"
            onClick={() => {
              cancelDownloads().catch(() => {
                /* SSE will redeliver state regardless */
              });
            }}
            className="self-center px-1.5 text-slate-500 hover:text-slate-200"
            aria-label="Dismiss"
            title="Dismiss"
          >
            ×
          </button>
        )}
      </div>
      <div className="h-1 overflow-hidden bg-slate-800">
        <div
          className="h-full bg-sky-500 transition-[width] duration-300"
          style={{ width: `${bytesPct}%` }}
        />
      </div>
      <div className="space-y-1.5 rounded-b border-x border-b border-slate-700 surface-float px-3 py-3 text-sm shadow">
        <Row label="Chunks">
          <span className="tabular-nums">
            {stats.chunks_completed.toLocaleString()} / {stats.chunks_total.toLocaleString()}
            {stats.chunks_failed > 0 && (
              <span className="text-amber-400"> · {stats.chunks_failed} failed</span>
            )}
          </span>
        </Row>
        <Row label="Progress">
          <span className="tabular-nums">{pct.toFixed(1)}%</span>
        </Row>
        <Row label={active ? "Rate" : "Avg rate"}>
          <span className="tabular-nums">
            {active ? (
              `${formatBytes(rate)}/s`
            ) : overallRate > 0 ? (
              `${formatBytes(overallRate)}/s`
            ) : (
              <span className="text-slate-500">—</span>
            )}
          </span>
        </Row>
        <Row label="ETA">
          <span className="tabular-nums">
            {active && etaSecs != null && isFinite(etaSecs) ? (
              formatEta(etaSecs)
            ) : (
              <span className="text-slate-500">—</span>
            )}
          </span>
        </Row>
        {active && (
          <div className="pt-1.5">
            <button
              type="button"
              onClick={() => {
                cancelDownloads().catch(() => {
                  /* SSE will redeliver state regardless */
                });
              }}
              className="w-full rounded border border-red-900 bg-red-950/40 px-3 py-1 text-xs text-red-300 hover:bg-red-900/40"
            >
              Cancel
            </button>
          </div>
        )}
        {stats.last_error && (
          <p className="mt-2 text-xs wrap-break-word text-red-300">
            last error: <span className="font-mono">{stats.last_error}</span>
          </p>
        )}
      </div>
      {idleSince != null && (
        <div className="h-px overflow-hidden bg-slate-800">
          <div
            key={idleSince}
            className="h-full bg-slate-600"
            style={{ animation: `download-idle-bar ${IDLE_TIMEOUT_MS}ms linear forwards` }}
          />
        </div>
      )}
      <style>{`
        @keyframes download-idle-bar {
          from { width: 0%; }
          to   { width: 100%; }
        }
        @media (prefers-reduced-motion: reduce) {
          @keyframes download-idle-bar {
            from { width: 0%; }
            to   { width: 0%; }
          }
        }
      `}</style>
    </div>
  );
}

function Row({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <div className="flex items-baseline">
      <span className="text-slate-400">{label}</span>
      <span className="ml-auto">{children}</span>
    </div>
  );
}

function formatEta(secs: number): string {
  if (secs < 60) return `${Math.ceil(secs)}s`;
  if (secs < 3600) return `${Math.floor(secs / 60)}m ${Math.ceil(secs % 60)}s`;
  return `${Math.floor(secs / 3600)}h ${Math.floor((secs % 3600) / 60)}m`;
}
