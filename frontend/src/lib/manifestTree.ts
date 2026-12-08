// TODO(ai-review): review for style and correctness
import type { ManifestDiffEntry, ManifestFile } from "../data/api";

/// Directory tree of a manifest's files. `file` is null for directories.
export type TreeNode = {
  name: string;
  path: string;
  children: Map<string, TreeNode>;
  file: ManifestFile | null;
  /// Only in the compare target; `file` is taken from there.
  removed: boolean;
  size: number;
  fileCount: number;
};

// Non-empty so it survives the URL's `split(",").filter(Boolean)`.
export const NO_EXT = "__none__";

export function fileExtension(path: string): string {
  const slash = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\"));
  const name = slash >= 0 ? path.slice(slash + 1) : path;
  // Unity scenes (`level0`, `level42`) have no extension.
  if (/^level\d+$/.test(name)) return "level";
  // libfoo.so.1.2 → "so"
  const stripped = name.replace(/(?:\.\d+)+$/, "");
  const dot = stripped.lastIndexOf(".");
  if (dot <= 0) return NO_EXT;
  return stripped.slice(dot + 1);
}

export function buildTree(files: ManifestFile[]): TreeNode {
  const root: TreeNode = {
    name: "",
    path: "",
    children: new Map(),
    file: null,
    removed: false,
    size: 0,
    fileCount: 0,
  };
  for (const f of files) {
    const parts = f.path.split("/");
    let node = root;
    for (let i = 0; i < parts.length; i++) {
      const name = parts[i];
      const isLeaf = i === parts.length - 1;
      let child = node.children.get(name);
      if (!child) {
        child = {
          name,
          path: parts.slice(0, i + 1).join("/"),
          children: new Map(),
          file: null,
          removed: false,
          size: 0,
          fileCount: 0,
        };
        node.children.set(name, child);
      }
      if (isLeaf) child.file = f;
      node = child;
    }
  }
  const visit = (n: TreeNode) => {
    if (n.file) {
      n.size = n.file.size;
      n.fileCount = 1;
      return;
    }
    for (const c of n.children.values()) {
      visit(c);
      n.size += c.size;
      n.fileCount += c.fileCount;
    }
  };
  visit(root);
  return root;
}

/// Adds files that only exist in the compare target as `removed` leaves.
export function mergeRemovedFiles(root: TreeNode, removed: ManifestDiffEntry[]): void {
  for (const entry of removed) {
    const parts = entry.path.split("/");
    const chain: TreeNode[] = [];
    let node = root;
    for (let i = 0; i < parts.length; i++) {
      const name = parts[i];
      let child = node.children.get(name);
      if (!child) {
        child = {
          name,
          path: parts.slice(0, i + 1).join("/"),
          children: new Map(),
          file: null,
          removed: false,
          size: 0,
          fileCount: 0,
        };
        node.children.set(name, child);
      }
      chain.push(child);
      node = child;
    }
    const size = entry.size ?? 0;
    node.file = {
      path: entry.path,
      size,
      kind: "file",
      chunk_count: 0,
      linktarget: null,
    };
    node.removed = true;
    node.size = size;
    node.fileCount = 1;
    for (const n of chain.slice(0, -1)) {
      n.size += size;
      n.fileCount += 1;
    }
  }
}

export type FlatRow = {
  node: TreeNode;
  depth: number;
  expanded: boolean;
  hasChildren: boolean;
};

/// Visible rows of the tree. While searching, only paths to `matches` are
/// shown and expanded unless in `collapsed`.
export function flattenTree(
  root: TreeNode,
  expanded: Set<string>,
  collapsed: Set<string>,
  matches: Set<string> | null,
): FlatRow[] {
  const out: FlatRow[] = [];
  // A directory whose only entry is a directory opens it too.
  const walk = (node: TreeNode, depth: number, autoExpand: boolean) => {
    const isRoot = depth < 0;
    const hasChildren = node.children.size > 0;
    const sorted = [...node.children.values()].sort((a, b) => {
      const ad = a.file == null;
      const bd = b.file == null;
      if (ad !== bd) return ad ? -1 : 1;
      // `level24` before `level231`
      return a.name.localeCompare(b.name, undefined, { numeric: true });
    });

    if (!isRoot) {
      if (matches && !nodeContainsMatch(node, matches)) return;
      const userCollapsed = collapsed.has(node.path);
      const isExpanded = matches
        ? !userCollapsed
        : userCollapsed
          ? false
          : autoExpand || expanded.has(node.path);
      out.push({ node, depth, expanded: isExpanded, hasChildren });
      if (!hasChildren) return;
      if (!isExpanded) return;
    }

    const onlyChildAutoOpens = sorted.length === 1 && sorted[0].file == null;
    for (const c of sorted) walk(c, depth + 1, onlyChildAutoOpens);
  };
  walk(root, -1, false);
  return out;
}

export function nodeContainsMatch(node: TreeNode, matches: Set<string>): boolean {
  if (node.file && matches.has(node.path)) return true;
  for (const c of node.children.values()) {
    if (nodeContainsMatch(c, matches)) return true;
  }
  return false;
}
