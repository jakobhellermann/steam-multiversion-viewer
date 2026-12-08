// TODO(ai-review): review for style and correctness
import { useQuery } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import {
  useElementScrollRestoration,
  useNavigate,
  useRouter,
  useSearch,
} from "@tanstack/react-router";
import { useCallback, useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";

import {
  fetchFileStructured,
  fetchStructuredNodeContent,
  structuredNodeImageUrl,
  type NodeStatus,
  type StructuredNode,
  type TextLink,
} from "../../data/api";
import { Loader2 } from "lucide-react";

import { mediaKindForMime } from "../../lib/mediaKind";
import { langForMime, warmLang } from "../../lib/syntax";
import { useDelayedFlag } from "../../lib/useDelayedFlag";
import { HighlightedPre, MediaView } from "./FilePreview";
import { makeCodeLinks, makePostProcess } from "./markers";
import { parsePptrRef, pptrNodeKeys } from "./pptrRef";
import { focusUnlessSelecting, scopeSelectAll } from "./selection";
import type { FileLocator } from "./types";

/// Structured tree of a file's contents, with the selected node's content beside it.
export function StructuredView({
  locator,
  showHeader = true,
  onSelectedHistoryNodeChange,
}: {
  locator: FileLocator;
  showHeader?: boolean;
  onSelectedHistoryNodeChange?: (nodeId: string | undefined) => void;
}) {
  const isDll = locator.path.toLowerCase().endsWith(".dll");
  useEffect(() => {
    if (isDll) warmLang("csharp");
  }, [isDll]);
  const tree = useQuery({
    queryKey: [
      "file-structured",
      locator.appid,
      locator.depotId,
      locator.manifestId,
      locator.branch,
      locator.path,
    ],
    queryFn: () =>
      fetchFileStructured(
        locator.appid,
        locator.depotId,
        locator.manifestId,
        locator.branch,
        locator.path,
      ),
    // the response is immutable, so a refetch after gc is served by the browser cache
    staleTime: Infinity,
  });

  if (tree.isPending) {
    return <p className="text-sm text-slate-500">Building structured view…</p>;
  }
  if (tree.error) {
    return (
      <p className="text-sm text-red-300">
        Structured view failed:{" "}
        {tree.error instanceof Error ? tree.error.message : String(tree.error)}
      </p>
    );
  }

  // the router keeps the component mounted when only `?path=` changes; tree state is per file
  return (
    <Tree
      key={locator.path}
      root={tree.data.root}
      showHeader={showHeader}
      mountKey={locator.path}
      onSelectedNodeChange={(node) =>
        onSelectedHistoryNodeChange?.(node?.has_content === true ? node.id : undefined)
      }
      renderContent={({ node, isInTree, onHashTarget }) => (
        <>
          <NodeContentPanel
            locator={locator}
            nodeId={node.id}
            contentMime={node.content_mime}
            isInTree={isInTree}
            onHashTarget={onHashTarget}
          />
        </>
      )}
    />
  );
}

// node ids contain `:`, `.`, `<`, `>`: query the result with `CSS.escape`
function rowDomId(treeUid: string, nodeId: string) {
  return `${treeUid}-${nodeId}`;
}

export type TreeContentRenderArgs = {
  node: StructuredNode;
  isInTree: (id: string) => boolean;
  /// Reveals and focuses another row of the tree.
  onHashTarget: (id: string) => void;
};

/// Filterable, keyboard-navigable tree with a content pane for the selected row.
export function Tree({
  root,
  showHeader,
  renderContent,
  mountKey,
  onSelectedNodeChange,
}: {
  root: StructuredNode;
  showHeader: boolean;
  renderContent: (args: TreeContentRenderArgs) => React.ReactNode;
  /// Changes with the file shown, to re-focus the tree.
  mountKey: string;
  onSelectedNodeChange?: (node: StructuredNode | null) => void;
}) {
  // Format-agnostic: per-format behavior belongs in the backend, expressed through generic
  // node fields (`default_collapsed`, `facets`), never by branching on `kind` or `id` here.
  const initiallyExpanded = useMemo(() => {
    const ids = new Set<string>();
    walk(root, (n) => {
      if (!n.default_collapsed) ids.add(n.id);
    });
    return ids;
  }, [root]);

  const [expandedIds, setExpandedIds] = useState<Set<string>>(initiallyExpanded);
  // Collapses made while filtering; they win over the filter's auto-expansion of match parents.
  const [collapseOverride, setCollapseOverride] = useState<Set<string>>(new Set());
  // Deep-link target, kept visible even if the filter would hide it.
  const [hashTarget, setHashTarget] = useState<string | null>(() =>
    typeof window === "undefined"
      ? null
      : decodeURIComponent(window.location.hash.replace(/^#/, "")) || null,
  );
  const [focusedId, setFocusedId] = useState<string>(root.id);
  const selectedId: string | null = focusedId;
  const nodeById = useMemo(() => {
    const map = new Map<string, StructuredNode>();
    walk(root, (n) => map.set(n.id, n));
    return map;
  }, [root]);
  const selectedNode = selectedId ? (nodeById.get(selectedId) ?? null) : null;
  useEffect(() => onSelectedNodeChange?.(selectedNode), [onSelectedNodeChange, selectedNode]);

  // Resolves pptr refs to diff nodes, whose ids carry a `base:`/`target:`/`mod:` prefix. Per side
  // because base and target may reuse a path id for different objects.
  const refIndex = useMemo(() => {
    const base = new Map<string, string>();
    const target = new Map<string, string>();
    walk(root, (n) => {
      for (const { side, key } of pptrNodeKeys(n.id)) {
        const map = side === "base" ? base : target;
        if (!map.has(key)) map.set(key, n.id);
      }
    });
    return { base, target };
  }, [root]);
  const resolveRef = useCallback(
    (ref: string): string | null => {
      if (nodeById.has(ref)) return ref;
      const parsed = parsePptrRef(ref);
      if (!parsed) return null;
      if (parsed.side === "base") return refIndex.base.get(parsed.key) ?? null;
      if (parsed.side === "target") return refIndex.target.get(parsed.key) ?? null;
      return refIndex.base.get(parsed.key) ?? refIndex.target.get(parsed.key) ?? null;
    },
    [nodeById, refIndex],
  );

  // mounted from both the file and the diff route
  const search = useSearch({ strict: false }) as Record<string, string | undefined>;
  const navigate = useNavigate();
  const query = search.q ?? "";
  const facetWhitelist = useMemo(() => {
    const out = new Map<string, Set<string>>();
    for (const [k, v] of Object.entries(search)) {
      if (!k.startsWith("f.") || typeof v !== "string" || !v) continue;
      out.set(k.slice(2), new Set(v.split(",").filter(Boolean)));
    }
    return out;
  }, [search]);
  // search reducer types collapse to `never` without a concrete route, hence the casts
  const setQuery = useCallback(
    (next: string) => {
      navigate({
        to: ".",
        search: ((prev: Record<string, string | undefined>) => ({
          ...prev,
          q: next.trim() === "" ? undefined : next,
        })) as never,
        replace: true,
      });
    },
    [navigate],
  );
  const setFacet = useCallback(
    (key: string, values: Set<string>) => {
      const param = `f.${key}` as const;
      navigate({
        to: ".",
        search: ((prev: Record<string, string | undefined>) => ({
          ...prev,
          [param]: values.size === 0 ? undefined : [...values].sort().join(","),
        })) as never,
        replace: true,
      });
    },
    [navigate],
  );

  const facetSummary = useMemo(() => {
    return computeFacetSummary(root, query, facetWhitelist);
  }, [root, query, facetWhitelist]);

  const filterActive = query.trim() !== "" || facetWhitelist.size > 0;

  const directMatches = useMemo(() => {
    if (!filterActive) return null;
    const tokens = query.toLowerCase().split(/\s+/).filter(Boolean);
    const set = new Set<string>();
    walk(root, (n) => {
      if (nodeMatches(n, tokens, facetWhitelist)) set.add(n.id);
    });
    return set;
  }, [filterActive, root, query, facetWhitelist]);

  const parentByIdEarly = useMemo(() => {
    const map = new Map<string, string>();
    walk(root, (n) => {
      for (const c of n.children) map.set(c.id, n.id);
    });
    return map;
  }, [root]);

  const visibleSet = useMemo(() => {
    const out = new Set<string>();
    if (directMatches != null) {
      collectVisible(root, directMatches, out);
    } else {
      collectDefaultVisible(root, false, out);
    }
    // a filtered-out deep-link target would lose focus to the first row
    if (hashTarget) {
      let cur: string | undefined = hashTarget;
      while (cur && !out.has(cur)) {
        out.add(cur);
        cur = parentByIdEarly.get(cur);
      }
    }
    return out;
  }, [root, directMatches, hashTarget, parentByIdEarly]);

  useEffect(() => {
    if (!filterActive && collapseOverride.size > 0) {
      setCollapseOverride(new Set());
    }
  }, [filterActive, collapseOverride.size]);

  const effectiveExpanded = useMemo(() => {
    if (!filterActive) return expandedIds;
    const out = new Set(expandedIds);
    walk(root, (n) => {
      if (visibleSet.has(n.id) && n.children.length > 0 && !collapseOverride.has(n.id)) {
        out.add(n.id);
      }
    });
    for (const id of collapseOverride) out.delete(id);
    return out;
  }, [filterActive, expandedIds, visibleSet, root, collapseOverride]);

  const visibleRows = useMemo(() => {
    const rows: VisibleRow[] = [];
    walkVisible(root, effectiveExpanded, visibleSet, 0, rows);
    return rows;
  }, [root, effectiveExpanded, visibleSet]);

  useEffect(() => {
    if (!visibleRows.some((r) => r.node.id === focusedId)) {
      setFocusedId(visibleRows[0]?.node.id ?? root.id);
    }
  }, [visibleRows, focusedId, root.id]);

  // Focus the first match when the filter changes. Only keyed on `directMatches` so other
  // focus changes don't re-trigger the jump.
  useEffect(() => {
    if (directMatches == null) return;
    if (hashTarget) return;
    const firstMatch = visibleRows.find((r) => directMatches.has(r.node.id));
    if (firstMatch) setFocusedId(firstMatch.node.id);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [directMatches]);

  const parentById = parentByIdEarly;

  const isInTree = useCallback((id: string) => resolveRef(id) != null, [resolveRef]);

  const setExpanded = useCallback(
    (id: string, next: boolean) => {
      if (filterActive) {
        setCollapseOverride((prev) => {
          const out = new Set(prev);
          if (next) out.delete(id);
          else out.add(id);
          return out;
        });
      }
      setExpandedIds((prev) => {
        const out = new Set(prev);
        if (next) out.add(id);
        else out.delete(id);
        return out;
      });
    },
    [filterActive],
  );

  const setExpandedChain = useCallback(
    (ids: string[]) => {
      if (ids.length === 0) return;
      if (filterActive) {
        setCollapseOverride((prev) => {
          if (ids.every((id) => !prev.has(id))) return prev;
          const out = new Set(prev);
          for (const id of ids) out.delete(id);
          return out;
        });
      }
      setExpandedIds((prev) => {
        const out = new Set(prev);
        for (const id of ids) out.add(id);
        return out;
      });
    },
    [filterActive],
  );

  const treeRef = useRef<HTMLDivElement | null>(null);
  const treeUid = useId();
  // per file, so back navigation to it restores the scroll position
  const treeScrollId = `tree:${mountKey}`;
  const previewScrollId = `preview:${mountKey}`;
  const treeScrollEntry = useElementScrollRestoration({ id: treeScrollId });
  const previewScrollEntry = useElementScrollRestoration({ id: previewScrollId });
  const previewRef = useRef<HTMLDivElement | null>(null);
  // expanded scenes reach ~8k rows
  const virtualizer = useVirtualizer({
    count: visibleRows.length,
    getScrollElement: () => treeRef.current,
    // `leading-6` on TreeRow
    estimateSize: () => 24,
    overscan: 12,
    initialOffset: treeScrollEntry?.scrollY,
  });

  const focusedIdx = useMemo(
    () => visibleRows.findIndex((r) => r.node.id === focusedId),
    [visibleRows, focusedId],
  );
  // Keeps the focused row in view. Skips the first run so the initial focus settling doesn't
  // clobber a restored scroll offset.
  const initialFocusSettled = useRef(false);
  useEffect(() => {
    if (focusedIdx < 0) return;
    if (!initialFocusSettled.current) {
      initialFocusSettled.current = true;
      return;
    }
    // `scrollToIndex` ignores the container padding and can land a few px short; the native
    // scrollIntoView fixes that once the row has mounted, a few frames later.
    virtualizer.scrollToIndex(focusedIdx, { align: "auto" });
    let raf = 0;
    let tries = 0;
    const settle = () => {
      const el = treeRef.current?.querySelector(`[data-index="${focusedIdx}"]`);
      if (el) {
        el.scrollIntoView({ block: "nearest" });
      } else if (tries++ < 10) {
        raf = requestAnimationFrame(settle);
      }
    };
    raf = requestAnimationFrame(settle);
    return () => cancelAnimationFrame(raf);
  }, [focusedIdx, virtualizer]);

  // The router restores element scroll before this route's DOM is mounted, so the preview
  // pane restores its own. The retry covers a height still settling after first paint.
  useLayoutEffect(() => {
    const el = previewRef.current;
    const target = previewScrollEntry?.scrollY;
    if (!el || !target) return;
    el.scrollTop = target;
    if (Math.abs(el.scrollTop - target) <= 1) return;
    const raf = requestAnimationFrame(() => {
      el.scrollTop = target;
    });
    return () => cancelAnimationFrame(raf);
  }, [previewScrollEntry, mountKey]);

  useEffect(() => {
    treeRef.current?.focus({ preventScroll: true });
  }, [mountKey]);

  // Also called directly by same-file pptr clicks: hashes set via the history API never fire
  // `hashchange`.
  const jumpToHashTarget = useCallback(
    (rawId: string) => {
      const id = resolveRef(rawId);
      if (id == null) return;
      setHashTarget(id);
      setExpandedIds((prev) => {
        const out = new Set(prev);
        let cur = parentById.get(id);
        while (cur) {
          out.add(cur);
          cur = parentById.get(cur);
        }
        return out;
      });
      setFocusedId(id);
    },
    [parentById, resolveRef],
  );

  useEffect(() => {
    // An empty hash after a non-empty one means back navigation out of a deep link.
    let everSawHash = false;
    const onHashChange = () => {
      const ref = decodeURIComponent(window.location.hash.replace(/^#/, ""));
      if (!ref) {
        if (!everSawHash) return;
        setHashTarget(null);
        setFocusedId(root.id);
        return;
      }
      everSawHash = true;
      jumpToHashTarget(ref);
    };
    onHashChange();
    window.addEventListener("hashchange", onHashChange);
    return () => window.removeEventListener("hashchange", onHashChange);
  }, [root, jumpToHashTarget]);

  const onKeyDown = useCallback(
    (e: React.KeyboardEvent<HTMLDivElement>) => {
      const action = treeKeyAction(e.key, {
        visibleRows,
        focusedIdx,
        expandedIds: effectiveExpanded,
        parentById,
      });
      if (!action) return;
      if (action.type === "focus") {
        setFocusedId(action.id);
      } else {
        setExpanded(action.id, action.open);
      }
      e.preventDefault();
    },
    [visibleRows, focusedIdx, effectiveExpanded, parentById, setExpanded],
  );

  const activateRow = useCallback(
    (id: string) => {
      const row = visibleRows.find((r) => r.node.id === id);
      const hasChildren = row != null && row.hasVisibleChildren;
      const wasSelected = id === focusedId;
      const isExpanded = effectiveExpanded.has(id);
      // replaceState: a history entry per row would flood back/forward
      if (window.location.hash !== `#${id}`) {
        history.replaceState(null, "", `#${id}`);
        setHashTarget(id);
      }
      setFocusedId(id);
      if (!hasChildren) return;
      // Collapsed: open, along with any single-child chain below. Expanded: the first click
      // selects, the second collapses.
      if (!isExpanded) {
        const chain = singleChildExpandChain(id, nodeById, (cid) => visibleSet.has(cid));
        setExpandedChain(chain);
      } else if (wasSelected) {
        setExpanded(id, false);
      }
    },
    [
      visibleRows,
      effectiveExpanded,
      focusedId,
      setExpanded,
      setExpandedChain,
      nodeById,
      visibleSet,
    ],
  );

  const matchedCount = directMatches?.size ?? null;
  const totalCount = useMemo(() => {
    let n = 0;
    walk(root, () => {
      n += 1;
    });
    return n;
  }, [root]);

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-2">
      {showHeader && (
        <div className="flex items-baseline gap-3">
          <h2 className="text-sm font-semibold text-slate-400">Preview</h2>
          <span className="text-xs text-slate-500 tabular-nums">
            {matchedCount != null ? (
              <>
                {matchedCount.toLocaleString()}
                <span className="text-slate-700"> / {totalCount.toLocaleString()}</span>
              </>
            ) : (
              totalCount.toLocaleString()
            )}
          </span>
        </div>
      )}
      <div className="flex items-center gap-2">
        <div className="relative flex-1">
          <input
            type="search"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="Filter by label…"
            spellCheck={false}
            autoCorrect="off"
            autoCapitalize="off"
            className="w-full field px-3 py-1.5 pr-8 text-sm [&::-webkit-search-cancel-button]:hidden"
          />
          {query && (
            <button
              type="button"
              onClick={() => setQuery("")}
              aria-label="Clear filter"
              className="absolute top-1/2 right-1.5 -translate-y-1/2 px-1.5 text-lg leading-none text-slate-500 hover:text-slate-200"
            >
              ×
            </button>
          )}
        </div>
        {facetSummary.map(({ key, counts }) => (
          <FacetDropdown
            key={key}
            facetKey={key}
            counts={counts}
            selected={facetWhitelist.get(key) ?? EMPTY_SET}
            onChange={(next) => setFacet(key, next)}
          />
        ))}
      </div>
      <div className="grid min-h-0 flex-1 grid-cols-1 gap-4 lg:grid-cols-[minmax(0,1fr)_minmax(0,1fr)]">
        <div
          ref={treeRef}
          data-scroll-restoration-id={treeScrollId}
          role="tree"
          aria-label="Structured file contents"
          // the container holds focus, rows are addressed via aria-activedescendant
          tabIndex={0}
          aria-activedescendant={focusedId ? rowDomId(treeUid, focusedId) : undefined}
          onKeyDown={onKeyDown}
          className="h-full overflow-auto rounded border border-slate-800 surface-well p-2 focus:ring-1 focus:ring-sky-600/40 focus:outline-none"
        >
          <div className="relative" style={{ height: virtualizer.getTotalSize() }}>
            {virtualizer.getVirtualItems().map((vi) => {
              const row = visibleRows[vi.index];
              return (
                <div
                  key={row.node.id}
                  ref={virtualizer.measureElement}
                  data-index={vi.index}
                  style={{
                    position: "absolute",
                    top: 0,
                    left: 0,
                    right: 0,
                    transform: `translateY(${vi.start}px)`,
                  }}
                >
                  <TreeRow
                    row={row}
                    expanded={effectiveExpanded.has(row.node.id)}
                    focused={row.node.id === focusedId}
                    selected={row.node.id === selectedId}
                    domId={rowDomId(treeUid, row.node.id)}
                    onActivate={activateRow}
                  />
                </div>
              );
            })}
          </div>
        </div>
        <div
          ref={previewRef}
          data-scroll-restoration-id={previewScrollId}
          className="h-full overflow-auto rounded border border-slate-800 surface-well p-3"
        >
          {selectedNode ? (
            renderContent({
              node: selectedNode,
              isInTree,
              onHashTarget: jumpToHashTarget,
            })
          ) : (
            <p className="text-sm text-slate-500">Pick a node to inspect.</p>
          )}
        </div>
      </div>
    </div>
  );
}

export type VisibleRow = {
  node: StructuredNode;
  depth: number;
  hasVisibleChildren: boolean;
};

export type TreeNavState = {
  visibleRows: VisibleRow[];
  /// < 0 if none
  focusedIdx: number;
  /// Includes the filter's auto-expansion.
  expandedIds: Set<string>;
  parentById: Map<string, string>;
};

export type TreeNavAction =
  | { type: "focus"; id: string }
  | { type: "expand"; id: string; open: boolean };

/// Keyboard navigation per the WAI-ARIA tree pattern
/// (https://www.w3.org/WAI/ARIA/apg/patterns/treeview/), except ArrowRight on a leaf moves on.
export function treeKeyAction(key: string, state: TreeNavState): TreeNavAction | null {
  const { visibleRows, focusedIdx: idx, expandedIds } = state;
  if (idx < 0 || idx >= visibleRows.length) return null;
  const row = visibleRows[idx];
  const hasChildren = row.hasVisibleChildren;
  const expanded = expandedIds.has(row.node.id);

  switch (key) {
    case "ArrowDown":
      return idx + 1 < visibleRows.length
        ? { type: "focus", id: visibleRows[idx + 1].node.id }
        : null;
    case "ArrowUp":
      return idx > 0 ? { type: "focus", id: visibleRows[idx - 1].node.id } : null;
    case "ArrowRight": {
      if (hasChildren && !expanded) return { type: "expand", id: row.node.id, open: true };
      if (hasChildren && expanded && idx + 1 < visibleRows.length) {
        return { type: "focus", id: visibleRows[idx + 1].node.id };
      }
      return idx + 1 < visibleRows.length
        ? { type: "focus", id: visibleRows[idx + 1].node.id }
        : null;
    }
    case "ArrowLeft": {
      if (hasChildren && expanded) return { type: "expand", id: row.node.id, open: false };
      const parent = state.parentById.get(row.node.id);
      return parent ? { type: "focus", id: parent } : null;
    }
    case "Home":
      return { type: "focus", id: visibleRows[0].node.id };
    case "End":
      return { type: "focus", id: visibleRows[visibleRows.length - 1].node.id };
    case "Enter":
    case " ":
      return hasChildren ? { type: "expand", id: row.node.id, open: !expanded } : null;
    default:
      return null;
  }
}

function walk(node: StructuredNode, visit: (n: StructuredNode) => void) {
  visit(node);
  for (const c of node.children) walk(c, visit);
}

/// `id` plus every node down its chain of single visible children.
export function singleChildExpandChain(
  id: string,
  nodeById: Map<string, StructuredNode>,
  isVisible: (childId: string) => boolean,
): string[] {
  const start = nodeById.get(id);
  if (!start) return [];
  const ids = [start.id];
  let cur: StructuredNode = start;
  for (;;) {
    const kids = cur.children.filter((c) => isVisible(c.id));
    if (kids.length !== 1) break;
    cur = kids[0];
    ids.push(cur.id);
  }
  return ids;
}

function walkVisible(
  node: StructuredNode,
  expanded: Set<string>,
  visibleSet: Set<string> | null,
  depth: number,
  out: VisibleRow[],
) {
  if (visibleSet != null && !visibleSet.has(node.id)) return;
  const hasVisibleChildren = node.children.some((c) => visibleSet == null || visibleSet.has(c.id));
  out.push({ node, depth, hasVisibleChildren });
  if (!expanded.has(node.id)) return;
  for (const c of node.children) walkVisible(c, expanded, visibleSet, depth + 1, out);
}

function nodeMatches(
  node: StructuredNode,
  tokens: string[],
  whitelist: Map<string, Set<string>>,
): boolean {
  if (tokens.length > 0) {
    const hay = `${node.label.toLowerCase()} ${node.badge?.toLowerCase() ?? ""}`;
    if (!tokens.every((t) => hay.includes(t))) return false;
  }
  if (whitelist.size > 0) {
    for (const [key, allowed] of whitelist) {
      const v = node.facets?.[key];
      if (v == null || !allowed.has(v)) return false;
    }
  }
  return true;
}

/// Adds matches and their ancestors to `out`; returns whether `node` was added.
function collectVisible(node: StructuredNode, direct: Set<string>, out: Set<string>): boolean {
  const selfMatched = direct.has(node.id);
  if (selfMatched && node.include_descendants_on_match) {
    walk(node, (n) => out.add(n.id));
    return true;
  }
  let anyChild = false;
  for (const c of node.children) {
    if (collectVisible(c, direct, out)) anyChild = true;
  }
  if (anyChild || selfMatched) {
    out.add(node.id);
    return true;
  }
  return false;
}

function collectDefaultVisible(node: StructuredNode, hiddenAncestor: boolean, out: Set<string>) {
  const hidden = hiddenAncestor || node.hide_unless_matched === true;
  if (!hidden) out.add(node.id);
  for (const c of node.children) collectDefaultVisible(c, hidden, out);
}

type FacetSummary = { key: string; counts: [string, number][] }[];

/// Value counts per facet key. Each key ignores its own selection, so checking a value doesn't
/// hide its siblings.
function computeFacetSummary(
  root: StructuredNode,
  query: string,
  whitelist: Map<string, Set<string>>,
): FacetSummary {
  const tokens = query.toLowerCase().split(/\s+/).filter(Boolean);
  const keys = new Set<string>();
  walk(root, (n) => {
    if (n.facets) for (const k of Object.keys(n.facets)) keys.add(k);
  });
  const out: FacetSummary = [];
  for (const key of [...keys].sort()) {
    const restricted = new Map(whitelist);
    restricted.delete(key);
    const counts = new Map<string, number>();
    walk(root, (n) => {
      const v = n.facets?.[key];
      if (v == null) return;
      if (!nodeMatches(n, tokens, restricted)) return;
      counts.set(v, (counts.get(v) ?? 0) + 1);
    });
    out.push({
      key,
      counts: [...counts.entries()].sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0])),
    });
  }
  return out;
}

function TreeRow({
  row,
  expanded,
  focused,
  selected,
  domId,
  onActivate,
}: {
  row: VisibleRow;
  expanded: boolean;
  focused: boolean;
  selected: boolean;
  domId: string;
  onActivate: (id: string) => void;
}) {
  const { node, depth, hasVisibleChildren: hasChildren } = row;
  // no color for `changed`: the diff tree contains only changes, so it would color nearly every row
  const statusLabelClass =
    node.status === "added" ? "text-emerald-300" : node.status === "removed" ? "text-rose-300" : "";
  return (
    <div
      id={domId}
      role="treeitem"
      aria-level={depth + 1}
      aria-expanded={hasChildren ? expanded : undefined}
      aria-selected={selected}
      data-node-id={node.id}
      onClick={() => onActivate(node.id)}
      title={node.id}
      className={`flex w-full cursor-default items-baseline gap-1 rounded text-sm leading-6 select-none ${
        selected ? "bg-slate-800 text-sky-200" : "hover:bg-slate-800/50"
      } ${focused ? "ring-1 ring-sky-600/60 ring-inset" : ""}`}
      style={{ paddingLeft: `${depth * 12}px` }}
    >
      <span
        aria-hidden="true"
        className={`inline-block w-3 font-glyph text-slate-500 ${hasChildren ? "" : "opacity-30"}`}
      >
        {hasChildren ? (expanded ? "▼" : "▶") : "·"}
      </span>
      <DiffStatusGlyph status={node.status} />
      <span className={`flex-1 truncate ${statusLabelClass}`}>
        <span>{node.label}</span>
        {node.badge && <span className="ml-2 text-slate-500">{node.badge}</span>}
      </span>
    </div>
  );
}

function DiffStatusGlyph({ status }: { status: NodeStatus | undefined }) {
  const glyph = status === "added" ? "+" : status === "removed" ? "−" : "";
  const cls = status === "added" ? "text-emerald-400" : status === "removed" ? "text-rose-400" : "";
  return (
    <span aria-hidden="true" className={`inline-block w-3 text-center ${cls}`}>
      {glyph}
    </span>
  );
}

const EMPTY_SET: ReadonlySet<string> = new Set();

function FacetDropdown({
  facetKey,
  counts,
  selected,
  onChange,
}: {
  facetKey: string;
  counts: [string, number][];
  selected: ReadonlySet<string>;
  onChange: (next: Set<string>) => void;
}) {
  const [open, setOpen] = useState(false);
  const rootRef = useRef<HTMLDivElement>(null);
  // restored on reopen
  const scrollTopRef = useRef(0);
  const popupRef = useCallback((el: HTMLDivElement | null) => {
    if (el) el.scrollTop = scrollTopRef.current;
  }, []);
  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      if (rootRef.current && !rootRef.current.contains(e.target as Node)) setOpen(false);
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setOpen(false);
    };
    document.addEventListener("mousedown", onDown);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onDown);
      document.removeEventListener("keydown", onKey);
    };
  }, [open]);
  const toggle = (v: string) => {
    const next = new Set(selected);
    if (next.has(v)) next.delete(v);
    else next.add(v);
    onChange(next);
  };
  const count = selected.size;
  return (
    <div ref={rootRef} className="relative">
      <button
        type="button"
        onClick={() => setOpen((o) => !o)}
        className={`dropdown-trigger capitalize ${
          count > 0
            ? "border-sky-700 bg-sky-950/40 text-sky-200 hover:bg-sky-900/40"
            : "border-slate-700 text-slate-300 hover:border-slate-600"
        }`}
        aria-haspopup="dialog"
        aria-expanded={open}
      >
        {facetKey}
        {count > 0 && <span className="ml-1.5 tabular-nums">({count})</span>}
      </button>
      {open && (
        <div
          ref={popupRef}
          onScroll={(e) => {
            scrollTopRef.current = e.currentTarget.scrollTop;
          }}
          className="dropdown-panel right-0 z-10 max-h-80 w-56 overflow-auto surface-float"
        >
          <div className="dropdown-header surface-float">
            <span className="tabular-nums">{counts.length} values</span>
            {count > 0 && (
              <button
                type="button"
                onClick={() => onChange(new Set())}
                className="text-slate-500 hover:text-slate-200"
              >
                clear
              </button>
            )}
          </div>
          <ul>
            {counts.map(([v, n]) => {
              const checked = selected.has(v);
              return (
                <li key={v}>
                  <label
                    onMouseDown={(e) => e.preventDefault()}
                    className={`flex cursor-pointer items-center gap-2 px-3 py-1 text-sm select-none hover:bg-slate-700/60 ${
                      checked ? "text-sky-200" : "text-slate-300"
                    }`}
                  >
                    <input
                      type="checkbox"
                      checked={checked}
                      onChange={() => toggle(v)}
                      className="accent-sky-500"
                    />
                    <span className="flex-1 truncate">{v}</span>
                    <span className="text-xs text-slate-500 tabular-nums">
                      {n.toLocaleString()}
                    </span>
                  </label>
                </li>
              );
            })}
          </ul>
        </div>
      )}
    </div>
  );
}

/// Long enough that a cache hit never flashes a spinner.
export const NODE_SPINNER_DELAY_MS = 100;

export function NodePanelSpinner() {
  return (
    <div className="flex justify-center p-4 text-slate-500">
      <Loader2 size={16} className="animate-spin" />
    </div>
  );
}

/// Content of one structured node: highlighted text with pptr links, or media.
export function NodeContentPanel({
  locator,
  nodeId,
  contentMime,
  isInTree,
  onHashTarget,
}: {
  locator: FileLocator;
  nodeId: string;
  contentMime?: string;
  isInTree: (id: string) => boolean;
  onHashTarget: (id: string) => void;
}) {
  const mediaKind = contentMime ? mediaKindForMime(contentMime) : null;
  // media can fail to load (e.g. a texture without pixel data), then the text body is shown
  const [mediaFailedFor, setMediaFailedFor] = useState<string | null>(null);
  const showMedia = mediaKind != null && mediaFailedFor !== nodeId;
  const content = useQuery({
    queryKey: [
      "file-structured-node",
      locator.appid,
      locator.depotId,
      locator.manifestId,
      locator.branch,
      locator.path,
      nodeId,
    ],
    queryFn: () =>
      fetchStructuredNodeContent(
        locator.appid,
        locator.depotId,
        locator.manifestId,
        locator.branch,
        locator.path,
        nodeId,
      ),
    enabled: !showMedia,
    staleTime: Infinity,
  });

  const showSpinner = useDelayedFlag(!showMedia && content.isFetching, NODE_SPINNER_DELAY_MS);

  // Shows the previous node's result while the next one loads.
  type Settled =
    | { kind: "ok"; text: string; mime: string; links: TextLink[] | undefined }
    | { kind: "err"; message: string };
  const lastSettledRef = useRef<Settled | null>(null);
  if (content.data) {
    lastSettledRef.current = {
      kind: "ok",
      text: content.data.text,
      mime: content.data.mime,
      links: content.data.links,
    };
  } else if (content.error) {
    lastSettledRef.current = {
      kind: "err",
      message: content.error instanceof Error ? content.error.message : String(content.error),
    };
  }
  const settled = lastSettledRef.current;
  const text = settled?.kind === "ok" ? settled.text : "";
  const mime = settled?.kind === "ok" ? settled.mime : "";
  const postProcess = useMemo(() => makePostProcess(locator, isInTree), [locator, isInTree]);
  const textLinks = settled?.kind === "ok" ? settled.links : undefined;
  const codeLinks = useMemo(
    () => (textLinks ? makeCodeLinks(textLinks, { base: locator }, isInTree) : undefined),
    [textLinks, locator, isInTree],
  );
  const router = useRouter();
  const onClick = useCallback(
    (e: React.MouseEvent<HTMLDivElement>) => {
      const t = e.target as HTMLElement | null;
      if (e.metaKey || e.ctrlKey || e.shiftKey || e.altKey || e.button !== 0) return;
      const a = t?.closest("a[data-pptr-ref]") as HTMLAnchorElement | null;
      if (!a) return;
      e.preventDefault();
      const ref = a.getAttribute("data-pptr-ref") ?? "";
      if (a.hasAttribute("data-pptr-file")) {
        const href = a.getAttribute("href");
        if (href) {
          // `navigate({ to })` outside a bound route falls back to a full reload
          router.history.push(href);
        }
        return;
      }
      if (!isInTree(ref)) return;
      if (window.location.hash !== `#${ref}`) {
        // pushState: a pptr jump should be undoable with back
        history.pushState(null, "", `#${ref}`);
        onHashTarget(ref);
      }
    },
    [router, isInTree, onHashTarget],
  );

  const handleKeyDown = useCallback((e: React.KeyboardEvent<HTMLDivElement>) => {
    scopeSelectAll(e, window.getSelection());
  }, []);
  const handleClick = useCallback(
    (e: React.MouseEvent<HTMLDivElement>) => {
      focusUnlessSelecting(e.currentTarget, window.getSelection());
      onClick(e);
    },
    [onClick],
  );

  if (showMedia) {
    return (
      <MediaView
        kind={mediaKind}
        src={structuredNodeImageUrl(
          locator.appid,
          locator.depotId,
          locator.manifestId,
          locator.branch,
          locator.path,
          nodeId,
        )}
        alt={nodeId}
        imgClassName="[image-rendering:pixelated]"
        onError={() => setMediaFailedFor(nodeId)}
      />
    );
  }

  if (showSpinner) return <NodePanelSpinner />;
  if (!settled) return null;
  if (settled.kind === "err") {
    return <p className="text-sm text-red-300">{settled.message}</p>;
  }
  if (settled.text.length === 0) return null;
  return (
    <div
      tabIndex={-1}
      onClick={handleClick}
      onKeyDown={handleKeyDown}
      className="w-max min-w-full outline-none"
    >
      <HighlightedPre
        code={text}
        lang={langForMime(mime)}
        bare
        postProcess={postProcess}
        links={codeLinks}
      />
    </div>
  );
}
