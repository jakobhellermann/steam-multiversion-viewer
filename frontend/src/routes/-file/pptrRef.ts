// TODO(ai-review): review for style and correctness
//
// Diff node id grammar: `base:<inner>`, `target:<inner>`,
// `mod:<base>,<target>` or bare `<inner>` (same id on both sides),
// optionally under an `archive:<entry>/` prefix.

/// A structured-tree node id, also used as the URL hash.
export type NodeId = string;

function splitArchivePrefix(id: NodeId): [string, NodeId] {
  if (id.startsWith("archive:")) {
    const slash = id.indexOf("/");
    if (slash >= 0) return [id.slice(0, slash + 1), id.slice(slash + 1)];
  }
  return ["", id];
}

/// Per-side index keys of an object node. Pptr refs only carry a side and
/// a path id, which is unique within one side but not across both.
export function pptrNodeKeys(id: NodeId): Array<{ side: "base" | "target"; key: NodeId }> {
  const [prefix, inner] = splitArchivePrefix(id);
  let m: RegExpExecArray | null;
  if ((m = /^(obj:-?\d+)$/.exec(inner))) {
    const key = prefix + m[1];
    return [
      { side: "base", key },
      { side: "target", key },
    ];
  }
  if ((m = /^base:(obj:-?\d+)$/.exec(inner))) return [{ side: "base", key: prefix + m[1] }];
  if ((m = /^target:(obj:-?\d+)$/.exec(inner))) return [{ side: "target", key: prefix + m[1] }];
  if ((m = /^mod:(obj:-?\d+),(obj:-?\d+)$/.exec(inner))) {
    return [
      { side: "base", key: prefix + m[1] },
      { side: "target", key: prefix + m[2] },
    ];
  }
  return [];
}

/// `"either"`: a bare `obj:N` without side, e.g. from the single-file view.
export function parsePptrRef(
  ref: NodeId,
): { side: "base" | "target" | "either"; key: NodeId } | null {
  const [prefix, inner] = splitArchivePrefix(ref);
  let m: RegExpExecArray | null;
  if ((m = /^base:(obj:-?\d+)$/.exec(inner))) return { side: "base", key: prefix + m[1] };
  if ((m = /^target:(obj:-?\d+)$/.exec(inner))) return { side: "target", key: prefix + m[1] };
  if ((m = /^(obj:-?\d+)$/.exec(inner))) return { side: "either", key: prefix + m[1] };
  return null;
}

/// Mirrors the backend's `split_diff_id`. A `mod:` pair splits at the first
/// comma, so inner ids must not contain one.
export function splitDiffId(id: NodeId): {
  prefix: NodeId;
  base?: NodeId;
  target?: NodeId;
} {
  const [prefix, inner] = splitArchivePrefix(id);
  if (inner.startsWith("base:")) return { prefix, base: inner.slice(5) };
  if (inner.startsWith("target:")) return { prefix, target: inner.slice(7) };
  if (inner.startsWith("mod:")) {
    const rest = inner.slice(4);
    const comma = rest.indexOf(",");
    if (comma >= 0) {
      return {
        prefix,
        base: rest.slice(0, comma),
        target: rest.slice(comma + 1),
      };
    }
  }
  return { prefix, base: inner, target: inner };
}

/// The node id in that side's single-file view, if the node exists there.
export function projectRefToSide(nodeId: NodeId, side: "base" | "target"): NodeId | undefined {
  const { prefix, ...sides } = splitDiffId(nodeId);
  const inner = sides[side];
  return inner === undefined ? undefined : prefix + inner;
}

/// Side-tagged ref for use in another diff: path ids collide across
/// manifests, so a bare `obj:N` could resolve to the other side's object.
export function qualifyRefForSide(nodeId: NodeId, side: "base" | "target"): NodeId | undefined {
  const { prefix, ...sides } = splitDiffId(nodeId);
  const inner = sides[side];
  return inner === undefined ? undefined : `${prefix}${side}:${inner}`;
}
