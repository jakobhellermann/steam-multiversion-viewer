// TODO(ai-review): review for style and correctness
import { formatBytes, formatBytesPrecise } from "../lib/format";

/// Byte count with the precise value as tooltip.
export function Bytes({ value }: { value: number }) {
  return <span title={formatBytesPrecise(value)}>{formatBytes(value)}</span>;
}
