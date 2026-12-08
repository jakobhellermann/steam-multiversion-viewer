// TODO(ai-review): review for style and correctness
import { useQuery } from "@tanstack/react-query";
import { useRouter } from "@tanstack/react-router";
import { useCallback, useRef, useState } from "react";

import {
  fetchStructuredDiff,
  fetchStructuredDiffNode,
  structuredNodeImageUrl,
  type StructuredNode,
  type TextLink,
} from "../../data/api";
import { mediaKindForMime } from "../../lib/mediaKind";
import { type Lang, langForMime } from "../../lib/syntax";
import { useDelayedFlag } from "../../lib/useDelayedFlag";
import { HighlightedPre, MediaView } from "./FilePreview";
import { makeCodeLinks, makeDiffPostProcess, makePostProcess } from "./markers";
import { focusUnlessSelecting, scopeSelectAll } from "./selection";
import { NODE_SPINNER_DELAY_MS, NodePanelSpinner, Tree } from "./StructuredView";
import type { FileLocator } from "./types";

/// Object-tree diff of a structured file between two manifests.
export function StructuredDiffView({
  appid,
  base,
  target,
  path,
}: {
  appid: number;
  base: { depotId: number; manifestId: string; branch: string };
  target: FileLocator;
  path: string;
}) {
  const tree = useQuery({
    queryKey: [
      "structured-diff",
      appid,
      base.depotId,
      base.manifestId,
      base.branch,
      target.depotId,
      target.manifestId,
      target.branch,
      path,
    ],
    queryFn: () =>
      fetchStructuredDiff(
        appid,
        base.depotId,
        base.manifestId,
        base.branch,
        { depot_id: target.depotId, manifest_id: target.manifestId, branch: target.branch },
        path,
      ),
    staleTime: Infinity,
    gcTime: Infinity,
  });

  if (tree.isPending) {
    return <p className="text-sm text-slate-500">Computing structured diff…</p>;
  }
  if (tree.error) {
    return (
      <p className="text-sm text-red-300">
        Diff failed: {tree.error instanceof Error ? tree.error.message : String(tree.error)}
      </p>
    );
  }
  if (tree.data == null) {
    return (
      <p className="text-sm text-slate-500">
        No structured diff available for this file. Falling back to text diff.
      </p>
    );
  }
  if (tree.data.root.status === "unchanged" && tree.data.root.children.length === 0) {
    return <p className="text-sm text-slate-500">No structured differences.</p>;
  }
  const mountKey = `${base.depotId}/${base.manifestId}|${target.depotId}/${target.manifestId}|${path}`;
  return (
    <Tree
      root={tree.data.root}
      showHeader={false}
      mountKey={mountKey}
      renderContent={({ node, isInTree }) => (
        <DiffNodeBody
          appid={appid}
          base={base}
          target={target}
          path={path}
          node={node}
          isInTree={isInTree}
        />
      )}
    />
  );
}

function DiffNodeBody({
  appid,
  base,
  target,
  path,
  node,
  isInTree,
}: {
  appid: number;
  base: { depotId: number; manifestId: string; branch: string };
  target: FileLocator;
  path: string;
  node: StructuredNode;
  /// Whether a pptr ref resolves to a row in this diff tree; other refs render unlinked.
  isInTree: (id: string) => boolean;
}) {
  // The backend reads the side(s) to dump from the id prefix.
  const enabled = !!node.has_content;
  const mediaKind = node.content_mime ? mediaKindForMime(node.content_mime) : null;
  const mediaSide = mediaKind ? imageSideOf(node.id) : null;
  const [mediaFailedFor, setMediaFailedFor] = useState<string | null>(null);
  const showMedia = mediaKind != null && mediaSide != null && mediaFailedFor !== node.id;
  const content = useQuery({
    queryKey: [
      "structured-diff-node",
      appid,
      base.depotId,
      base.manifestId,
      base.branch,
      target.depotId,
      target.manifestId,
      target.branch,
      path,
      node.id,
    ],
    queryFn: () =>
      fetchStructuredDiffNode(
        appid,
        base.depotId,
        base.manifestId,
        base.branch,
        { depot_id: target.depotId, manifest_id: target.manifestId, branch: target.branch },
        path,
        node.id,
      ),
    enabled: enabled && !showMedia,
    staleTime: Infinity,
    gcTime: Infinity,
    retry: false,
  });

  const showSpinner = useDelayedFlag(enabled && content.isFetching, NODE_SPINNER_DELAY_MS);

  // Keeps the previous node's body visible while the next one loads; query data is per key.
  type Settled =
    | { kind: "ok"; lang: Lang | null; text: string; links: TextLink[] }
    | { kind: "err"; message: string };
  const lastSettledRef = useRef<Settled | null>(null);
  if (!enabled) {
    lastSettledRef.current = null;
    return null;
  }
  if (showMedia && mediaSide && mediaKind) {
    const m = mediaSide.side === "base" ? base : target;
    return (
      <MediaView
        kind={mediaKind}
        src={structuredNodeImageUrl(appid, m.depotId, m.manifestId, m.branch, path, mediaSide.id)}
        alt={node.id}
        imgClassName="[image-rendering:pixelated]"
        onError={() => setMediaFailedFor(node.id)}
      />
    );
  }
  if (content.data) {
    lastSettledRef.current = {
      kind: "ok",
      lang: langForMime(content.data.mime),
      text: content.data.text,
      links: content.data.links ?? [],
    };
  } else if (content.error) {
    lastSettledRef.current = {
      kind: "err",
      message: content.error instanceof Error ? content.error.message : String(content.error),
    };
  }
  const settled = lastSettledRef.current;
  if (showSpinner) return <NodePanelSpinner />;
  if (!settled) {
    return null;
  }
  if (settled.kind === "err") {
    return <p className="text-sm text-red-300">{settled.message}</p>;
  }
  if (settled.text.length === 0) {
    return <p className="text-sm text-slate-500">No content.</p>;
  }
  const baseLocator: FileLocator = {
    appid,
    depotId: base.depotId,
    manifestId: base.manifestId,
    branch: base.branch,
    path,
  };
  const targetLocator: FileLocator = {
    appid,
    depotId: target.depotId,
    manifestId: target.manifestId,
    branch: target.branch,
    path,
  };
  // A one-sided body (added/removed node) has no `+`/`-` gutter; a removed node is target-only.
  const postProcess =
    settled.lang === "diff"
      ? makeDiffPostProcess(baseLocator, targetLocator, isInTree)
      : node.status === "removed"
        ? makePostProcess(targetLocator, isInTree, "target")
        : makePostProcess(baseLocator, isInTree, "base");
  const links = makeCodeLinks(
    settled.links,
    { base: baseLocator, target: targetLocator },
    isInTree,
  );
  return (
    <DiffContentPane>
      <HighlightedPre
        code={settled.text}
        lang={settled.lang}
        bare
        postProcess={postProcess}
        links={links}
      />
    </DiffContentPane>
  );
}

// Routes clicks on links in the raw HTML through the router instead of a full page load.
function DiffContentPane({ children }: { children: React.ReactNode }) {
  const router = useRouter();
  const onClick = useCallback(
    (e: React.MouseEvent<HTMLDivElement>) => {
      // Focus the pane so a following ⌘A is scoped to it, not the page.
      focusUnlessSelecting(e.currentTarget, window.getSelection());
      if (e.metaKey || e.ctrlKey || e.shiftKey || e.altKey || e.button !== 0) return;
      const a = (e.target as HTMLElement | null)?.closest(
        "a[data-pptr-file]",
      ) as HTMLAnchorElement | null;
      if (!a) return;
      const href = a.getAttribute("href");
      if (!href) return;
      e.preventDefault();
      router.history.push(href);
    },
    [router],
  );
  const onKeyDown = useCallback((e: React.KeyboardEvent<HTMLDivElement>) => {
    scopeSelectAll(e, window.getSelection());
  }, []);
  return (
    <div
      tabIndex={-1}
      onClick={onClick}
      onKeyDown={onKeyDown}
      className="w-max min-w-full outline-none"
    >
      {children}
    </div>
  );
}

/// Splits a one-sided diff id (`…/base:obj:3`) into side and plain id; `null` for matched pairs.
function imageSideOf(nodeId: string): { side: "base" | "target"; id: string } | null {
  const slash = nodeId.lastIndexOf("/");
  const dir = nodeId.slice(0, slash + 1);
  const leaf = nodeId.slice(slash + 1);
  if (leaf.startsWith("base:")) return { side: "base", id: dir + leaf.slice("base:".length) };
  if (leaf.startsWith("target:")) {
    return { side: "target", id: dir + leaf.slice("target:".length) };
  }
  return null;
}
