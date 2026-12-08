// TODO(ai-review): review for style and correctness

type SelectAllEvent = {
  metaKey: boolean;
  ctrlKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
  key: string;
  preventDefault: () => void;
  currentTarget: Node;
};

/// Scopes ⌘A / Ctrl+A to the pane. Returns whether the event was handled.
export function scopeSelectAll(e: SelectAllEvent, selection: Selection | null): boolean {
  const isSelectAll =
    (e.metaKey || e.ctrlKey) && !e.altKey && !e.shiftKey && (e.key === "a" || e.key === "A");
  if (!isSelectAll) return false;
  e.preventDefault();
  selection?.selectAllChildren(e.currentTarget);
  return true;
}

/// Focuses the pane so ⌘A lands there. Skipped mid-selection: Firefox's
/// `focus()` collapses a live selection.
export function focusUnlessSelecting(target: HTMLElement, selection: Selection | null): void {
  const isSelecting =
    selection != null && !selection.isCollapsed && selection.toString().length > 0;
  if (!isSelecting) target.focus({ preventScroll: true });
}
