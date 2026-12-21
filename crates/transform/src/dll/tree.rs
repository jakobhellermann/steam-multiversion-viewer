// TODO(ai-review): review for style and correctness
//! [`StructuredTree`] of a .NET assembly: namespaces, their types, and nested types below their
//! outer type. Type ids are `type:<name>` as [`crate::dll::decompile_type`] takes it.

use std::collections::{BTreeMap, HashSet};

use camino::Utf8Path;

use super::EntityEntry;
#[cfg(test)]
use super::EntityKind;
use crate::TransformError;
use crate::structured::{Node, StructuredTree};

/// Build the tree for `dll_bytes`; falls back to [`super::native`] if it isn't managed.
pub async fn build_tree(
    store_root: &Utf8Path,
    dll_sha: &[u8; 20],
    dll_bytes: &[u8],
    file_label: &str,
) -> Result<StructuredTree, TransformError> {
    if !super::is_managed_pe(dll_bytes) {
        return super::native::build_tree(dll_bytes, file_label);
    }
    let entities = super::list_entities(store_root, dll_sha, dll_bytes).await?;
    Ok(StructuredTree {
        root: build_root(file_label, &entities),
    })
}

pub fn build_root(file_label: &str, entities: &[EntityEntry]) -> Node {
    // A `.` separates a nested type iff the part before it is an entity.
    let entity_names: HashSet<&str> = entities.iter().map(|e| e.name.as_str()).collect();

    // Outer types before their nested types.
    let mut sorted: Vec<&EntityEntry> = entities.iter().collect();
    sorted.sort_by_key(|e| (e.name.len(), e.name.as_str()));

    let mut root = NsBuilder::new("");
    for entity in sorted {
        root.insert(entity, &entity_names);
    }
    // Types without a namespace go under a synthetic "-" namespace, as in ILSpy.
    let mut leaves: Vec<LeafBuilder> = root.leaves.into_values().collect();
    leaves.sort_by(|a, b| a.entity.name.cmp(&b.entity.name));
    let mut children: Vec<Node> = Vec::new();
    if !leaves.is_empty() {
        let count = leaves.len();
        let global_children: Vec<Node> = leaves.into_iter().map(LeafBuilder::into_node).collect();
        children.push(Node {
            id: "ns:-".to_string(),
            label: "-".to_string(),
            kind: "namespace".to_string(),
            badge: Some(format!("{count}")),
            default_collapsed: true,
            children: global_children,
            ..Default::default()
        });
    }
    for (segment, child) in root.children {
        children.push(child.into_namespace_node(segment));
    }
    Node {
        id: format!("file:{file_label}"),
        label: file_label.to_string(),
        kind: "file".to_string(),
        badge: Some(format!("{} entities", entities.len())),
        default_collapsed: false,
        children,
        ..Default::default()
    }
}

struct NsBuilder {
    /// `UnityEngine.UI`; empty at the root.
    path: String,
    /// By next segment.
    children: BTreeMap<String, NsBuilder>,
    /// By fully qualified name.
    leaves: BTreeMap<String, LeafBuilder>,
}

struct LeafBuilder {
    entity: EntityEntry,
    nested: BTreeMap<String, LeafBuilder>,
}

impl LeafBuilder {
    fn new(entity: EntityEntry) -> Self {
        Self {
            entity,
            nested: BTreeMap::new(),
        }
    }

    fn into_node(self) -> Node {
        let mut node = leaf_node(&self.entity);
        // Nested types show only on a search match.
        node.children = self
            .nested
            .into_values()
            .map(|c| {
                let mut sub = c.into_node();
                mark_hidden(&mut sub);
                sub
            })
            .collect();
        node
    }
}

fn mark_hidden(node: &mut Node) {
    node.hide_unless_matched = true;
    for c in &mut node.children {
        mark_hidden(c);
    }
}

impl LeafBuilder {
    fn count(&self) -> usize {
        1 + self.nested.values().map(LeafBuilder::count).sum::<usize>()
    }
}

impl NsBuilder {
    fn new(path: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            children: BTreeMap::new(),
            leaves: BTreeMap::new(),
        }
    }

    fn insert(&mut self, entity: &EntityEntry, entity_names: &HashSet<&str>) {
        let (ns_prefix, type_chain) = split_at_first_entity_prefix(&entity.name, entity_names);
        let mut cur_ns = self;
        for segment in ns_prefix.split('.').filter(|s| !s.is_empty()) {
            let parent_path = cur_ns.path.clone();
            cur_ns = cur_ns
                .children
                .entry(segment.to_string())
                .or_insert_with(|| {
                    let path = if parent_path.is_empty() {
                        segment.to_string()
                    } else {
                        format!("{parent_path}.{segment}")
                    };
                    NsBuilder::new(path)
                });
        }
        let mut chain = type_chain.split('.').filter(|s| !s.is_empty()).peekable();
        let mut cursor_leaves = &mut cur_ns.leaves;
        let mut acc_name = ns_prefix.to_string();
        while let Some(segment) = chain.next() {
            if !acc_name.is_empty() {
                acc_name.push('.');
            }
            acc_name.push_str(segment);
            let is_last = chain.peek().is_none();
            let entry = cursor_leaves
                .entry(acc_name.clone())
                .or_insert_with(|| LeafBuilder::new(placeholder_entity(&acc_name)));
            if is_last {
                entry.entity = entity.clone();
            }
            cursor_leaves = &mut entry.nested;
        }
    }

    fn entity_count(&self) -> usize {
        self.leaves.values().map(LeafBuilder::count).sum::<usize>()
            + self
                .children
                .values()
                .map(|c| c.entity_count())
                .sum::<usize>()
    }

    fn into_children(self) -> Vec<Node> {
        // Types before sub-namespaces.
        let mut globals: Vec<Node> = self
            .leaves
            .into_values()
            .map(LeafBuilder::into_node)
            .collect();
        for (segment, child) in self.children {
            globals.push(child.into_namespace_node(segment));
        }
        globals
    }

    fn into_namespace_node(self, segment: String) -> Node {
        let count = self.entity_count();
        Node {
            id: format!("ns:{}", self.path),
            label: segment,
            kind: "namespace".to_string(),
            badge: Some(format!("{count}")),
            default_collapsed: true,
            children: self.into_children(),
            ..Default::default()
        }
    }
}

/// `(namespace, outer.nested…)`: `Foo.Bar.Baz` is `("Foo", "Bar.Baz")` if `Foo.Bar` is an entity,
/// else `("Foo.Bar", "Baz")`.
fn split_at_first_entity_prefix<'a>(
    name: &'a str,
    entity_names: &HashSet<&str>,
) -> (&'a str, &'a str) {
    for (idx, _) in name.match_indices('.') {
        let prefix = &name[..idx];
        if entity_names.contains(prefix) {
            let outer_ns = name_namespace(prefix);
            let chain_start = if outer_ns.is_empty() {
                0
            } else {
                outer_ns.len() + 1
            };
            return (outer_ns, &name[chain_start..]);
        }
    }
    match name.rfind('.') {
        Some(i) => (&name[..i], &name[i + 1..]),
        None => ("", name),
    }
}

fn name_namespace(name: &str) -> &str {
    name.rfind('.').map(|i| &name[..i]).unwrap_or("")
}

/// Stands in for an outer type until its own entry is inserted.
fn placeholder_entity(name: &str) -> EntityEntry {
    EntityEntry {
        kind: super::EntityKind::Class,
        name: name.to_string(),
    }
}

fn leaf_node(entity: &EntityEntry) -> Node {
    let (_, leaf) = split_namespace(&entity.name);
    let kind = entity.kind.as_str();
    Node {
        id: format!("type:{}", entity.name),
        label: leaf.to_string(),
        kind: kind.to_string(),
        // The facet feeds the filter UI, `kind` the renderer.
        facets: [("kind".to_string(), kind.to_string())]
            .into_iter()
            .collect(),
        has_content: true,
        ..Default::default()
    }
}

fn split_namespace(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(dot) => (&name[..dot], &name[dot + 1..]),
        None => ("", name),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn class(name: &str) -> EntityEntry {
        EntityEntry {
            kind: EntityKind::Class,
            name: name.to_string(),
        }
    }

    #[test]
    fn groups_by_namespace() {
        let entities = vec![
            class("UnityEngine.UI.Image"),
            class("UnityEngine.UI.Text"),
            class("UnityEngine.Vector3"),
            class("<Module>"),
        ];
        let root = build_root("Assembly-CSharp.dll", &entities);
        assert_eq!(root.children.len(), 2);
        assert_eq!(root.children[0].label, "-");
        assert_eq!(root.children[0].kind, "namespace");
        assert_eq!(root.children[0].badge.as_deref(), Some("1"));
        assert_eq!(root.children[0].children[0].label, "<Module>");
        assert_eq!(root.children[0].children[0].kind, "class");
        assert_eq!(root.children[1].label, "UnityEngine");
        assert_eq!(root.children[1].badge.as_deref(), Some("3"));
        let ue = &root.children[1];
        assert_eq!(ue.children.len(), 2);
        // Vector3 leaf before UI namespace (leaves first).
        assert_eq!(ue.children[0].label, "Vector3");
        assert_eq!(ue.children[1].label, "UI");
        let ui = &ue.children[1];
        assert_eq!(ui.children.len(), 2);
        assert_eq!(ui.children[0].label, "Image");
        assert_eq!(ui.children[1].label, "Text");
    }

    #[test]
    fn entity_kind_propagated() {
        let entities = vec![EntityEntry {
            kind: EntityKind::Enum,
            name: "Foo.Bar".to_string(),
        }];
        let root = build_root("x", &entities);
        let ns = &root.children[0];
        assert_eq!(ns.children[0].kind, "enum");
    }

    #[test]
    fn nested_types_attach_to_outer() {
        let entities = vec![
            class("AchievementHandler"),
            EntityEntry {
                kind: EntityKind::Delegate,
                name: "AchievementHandler.AchievementAwarded".to_string(),
            },
        ];
        let root = build_root("x", &entities);
        // No namespace → both land under the synthetic "-" bucket.
        assert_eq!(root.children.len(), 1);
        let global = &root.children[0];
        assert_eq!(global.label, "-");
        assert_eq!(global.children.len(), 1);
        let outer = &global.children[0];
        assert_eq!(outer.label, "AchievementHandler");
        assert_eq!(outer.kind, "class");
        assert_eq!(outer.children.len(), 1);
        let inner = &outer.children[0];
        assert_eq!(inner.label, "AchievementAwarded");
        assert_eq!(inner.kind, "delegate");
        assert_eq!(inner.id, "type:AchievementHandler.AchievementAwarded");
    }

    #[test]
    fn nested_under_namespaced_outer() {
        let entities = vec![
            class("UnityEngine.UI.Button"),
            EntityEntry {
                kind: EntityKind::Enum,
                name: "UnityEngine.UI.Button.ButtonClickedEvent".to_string(),
            },
        ];
        let root = build_root("x", &entities);
        // Drill: UnityEngine → UI → Button → ButtonClickedEvent.
        let ue = &root.children[0];
        assert_eq!(ue.label, "UnityEngine");
        let ui = &ue.children[0];
        assert_eq!(ui.label, "UI");
        let button = &ui.children[0];
        assert_eq!(button.label, "Button");
        assert_eq!(button.children.len(), 1);
        assert_eq!(button.children[0].label, "ButtonClickedEvent");
        assert_eq!(button.children[0].kind, "enum");
    }
}
