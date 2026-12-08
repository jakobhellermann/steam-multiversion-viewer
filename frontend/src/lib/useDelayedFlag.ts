import { useEffect, useState } from "react";

/// True once `active` has held for `delayMs`, so a fast fetch never flashes a spinner.
export function useDelayedFlag(active: boolean, delayMs: number): boolean {
  const [elapsed, setElapsed] = useState(false);
  useEffect(() => {
    if (!active) return;
    const t = setTimeout(() => setElapsed(true), delayMs);
    return () => {
      clearTimeout(t);
      setElapsed(false);
    };
  }, [active, delayMs]);
  return active && elapsed;
}
