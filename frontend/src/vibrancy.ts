// Windows backdrop wiring: Rust owns the window transparency + DWM effect; the
// frontend applies the darkening tint and requests the effect over ipc.

import type { Config } from "./data/api";

declare global {
  // eslint-disable-next-line @typescript-eslint/consistent-type-definitions -- augmentation needs interface merging
  interface Window {
    // Injected by the native Windows window.
    __vibrancy?: { active: boolean };
    ipc?: { postMessage: (msg: string) => void };
  }
}

/** Whether this runs in the native Windows window. */
export function vibrancySupported(): boolean {
  return typeof window !== "undefined" && window.__vibrancy !== undefined;
}

/** Whether the transparent backdrop is live this session (set at window creation). */
export function vibrancyActive(): boolean {
  return typeof window !== "undefined" && window.__vibrancy?.active === true;
}

type VibrancySettings = Pick<Config, "vibrancy_effect" | "vibrancy_tint">;

/** Applies the tint and requests the backdrop effect from Rust. */
export function applyVibrancy(cfg: VibrancySettings): void {
  if (!vibrancyActive()) return;
  const root = document.documentElement;
  const on = cfg.vibrancy_effect !== "none";
  root.classList.toggle("vibrancy-active", on);
  const tint = Math.min(100, Math.max(0, cfg.vibrancy_tint)) / 100;
  root.style.setProperty("--vibrancy-tint", on ? `rgba(15, 23, 42, ${tint})` : "transparent");
  window.ipc?.postMessage(cfg.vibrancy_effect);
}
