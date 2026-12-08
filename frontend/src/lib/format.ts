// TODO(ai-review): review for style and correctness
const BYTE_UNITS = ["B", "KiB", "MiB", "GiB", "TiB", "PiB"];

/** Byte count in IEC units, one decimal place. */
export function formatBytes(n: number): string {
  let v = n;
  let i = 0;
  // promote at 1000, not 1024, so 1021.4 MiB shows as 1.0 GiB instead of four digits
  while (v >= 1000 && i < BYTE_UNITS.length - 1) {
    v /= 1024;
    i++;
  }
  return i === 0 ? `${n} ${BYTE_UNITS[0]}` : `${v.toFixed(1)} ${BYTE_UNITS[i]}`;
}

/** Byte count in IEC units, three decimal places. */
export function formatBytesPrecise(n: number): string {
  let v = n;
  let i = 0;
  while (v >= 1000 && i < BYTE_UNITS.length - 1) {
    v /= 1024;
    i++;
  }
  return i === 0 ? `${n} ${BYTE_UNITS[0]}` : `${v.toFixed(3)} ${BYTE_UNITS[i]}`;
}

const dateFormatter = new Intl.DateTimeFormat(undefined, { dateStyle: "medium" });

/// Locale-aware short date for a unix-second timestamp.
export function formatDate(unix: number): string {
  if (!unix) return "—";
  return dateFormatter.format(new Date(unix * 1000));
}
