//! Deterministic before/after comparison for resolved module dependency graphs.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// Source-level evidence attached to a resolved module edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DependencyKind {
    /// The source syntax guarantees that this dependency is type-only.
    TypeOnly,
    /// Runtime behavior cannot be confirmed from available source/compiler evidence.
    Ambiguous,
}

/// One resolved dependency between project module identities.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct DependencyEdge {
    /// Importing module, project-relative and POSIX-normalized.
    pub from: String,
    /// Imported module, project-relative and POSIX-normalized.
    pub to: String,
    /// Stable source-level label for diagnostics.
    pub specifier: String,
    /// Conservative classification of the dependency.
    pub kind: DependencyKind,
}

/// A cycle or cycle expansion found in the after graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CycleChange {
    /// `true` when the after SCC contains nodes from a previously cyclic SCC.
    pub expanded_existing: bool,
    /// `true` when SCC membership is unchanged but it gained a new internal edge.
    pub added_edge_within_existing: bool,
    /// Sorted modules in the after SCC.
    pub modules: Vec<String>,
    /// Deterministic representative cycle, including its repeated start module.
    pub path: Vec<String>,
    /// Edges participating in the after SCC that were not present before.
    pub new_edges: Vec<DependencyEdge>,
}

/// Before/after cycle comparison.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CycleComparison {
    /// Cycles that disappeared completely.
    pub removed_cycles: Vec<Vec<String>>,
    /// New cycles and expansions; unchanged cycles are omitted.
    pub introduced: Vec<CycleChange>,
}

/// Compares strongly connected components without enumerating all simple cycles.
#[must_use]
pub fn compare_cycles(before: &[DependencyEdge], after: &[DependencyEdge]) -> CycleComparison {
    let before_edges = before.iter().cloned().collect::<BTreeSet<_>>();
    let after_edges = after.iter().cloned().collect::<BTreeSet<_>>();
    let before_sccs = cyclic_sccs(before);
    let after_adjacency = adjacency(after);
    let after_sccs = cyclic_sccs_from_adjacency(&after_adjacency);
    let mut result = CycleComparison::default();

    for old in &before_sccs {
        if !after_sccs
            .iter()
            .any(|new| old.iter().all(|node| new.contains(node)))
        {
            result.removed_cycles.push(old.clone());
        }
    }
    for component in after_sccs {
        let unchanged = before_sccs.contains(&component)
            && !after_edges.iter().any(|edge| {
                component.contains(&edge.from)
                    && component.contains(&edge.to)
                    && !before_edges.contains(edge)
            });
        if unchanged {
            continue;
        }
        let expanded_existing = before_sccs
            .iter()
            .any(|old| old != &component && old.iter().any(|node| component.contains(node)));
        let new_edges = after_edges
            .difference(&before_edges)
            .filter(|edge| component.contains(&edge.from) && component.contains(&edge.to))
            .cloned()
            .collect::<Vec<_>>();
        let path = representative_cycle(&component, &after_adjacency);
        result.introduced.push(CycleChange {
            expanded_existing,
            added_edge_within_existing: before_sccs.contains(&component),
            modules: component,
            path,
            new_edges,
        });
    }
    result.removed_cycles.sort();
    result
        .introduced
        .sort_by(|left, right| left.modules.cmp(&right.modules));
    result
}

fn cyclic_sccs(edges: &[DependencyEdge]) -> Vec<Vec<String>> {
    cyclic_sccs_from_adjacency(&adjacency(edges))
}

fn adjacency(edges: &[DependencyEdge]) -> BTreeMap<String, BTreeSet<String>> {
    let mut adjacency: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for edge in edges {
        adjacency
            .entry(edge.from.clone())
            .or_default()
            .insert(edge.to.clone());
        adjacency.entry(edge.to.clone()).or_default();
    }
    adjacency
}

fn cyclic_sccs_from_adjacency(adjacency: &BTreeMap<String, BTreeSet<String>>) -> Vec<Vec<String>> {
    let mut state = Tarjan::default();
    for node in adjacency.keys() {
        if !state.indices.contains_key(node) {
            state.visit(node, adjacency);
        }
    }
    let mut components = state
        .components
        .into_iter()
        .filter(|component| component.len() > 1 || adjacency[&component[0]].contains(&component[0]))
        .collect::<Vec<_>>();
    components.sort();
    components
}

#[derive(Default)]
struct Tarjan {
    next: usize,
    indices: BTreeMap<String, usize>,
    low: BTreeMap<String, usize>,
    stack: Vec<String>,
    on_stack: BTreeSet<String>,
    components: Vec<Vec<String>>,
}

impl Tarjan {
    fn visit(&mut self, node: &str, adjacency: &BTreeMap<String, BTreeSet<String>>) {
        let index = self.next;
        self.next += 1;
        self.indices.insert(node.into(), index);
        self.low.insert(node.into(), index);
        self.stack.push(node.into());
        self.on_stack.insert(node.into());
        for target in &adjacency[node] {
            if !self.indices.contains_key(target) {
                self.visit(target, adjacency);
                let target_low = self.low[target];
                self.low
                    .entry(node.into())
                    .and_modify(|low| *low = (*low).min(target_low));
            } else if self.on_stack.contains(target) {
                let target_index = self.indices[target];
                self.low
                    .entry(node.into())
                    .and_modify(|low| *low = (*low).min(target_index));
            }
        }
        if self.low[node] == self.indices[node] {
            let mut component = Vec::new();
            loop {
                let member = self.stack.pop().expect("Tarjan root is on the stack");
                self.on_stack.remove(&member);
                component.push(member.clone());
                if member == node {
                    break;
                }
            }
            component.sort();
            self.components.push(component);
        }
    }
}

fn representative_cycle(
    component: &[String],
    adjacency: &BTreeMap<String, BTreeSet<String>>,
) -> Vec<String> {
    let members = component.iter().collect::<BTreeSet<_>>();
    for start in component {
        let mut outgoing = adjacency[start]
            .iter()
            .filter(|to| members.contains(to))
            .cloned()
            .collect::<Vec<_>>();
        outgoing.sort();
        for next in outgoing {
            if next == *start {
                return vec![start.clone(), start.clone()];
            }
            let mut queue = VecDeque::from([(next.clone(), vec![start.clone(), next.clone()])]);
            let mut seen = BTreeSet::from([next]);
            while let Some((node, path)) = queue.pop_front() {
                let mut targets = adjacency[&node]
                    .iter()
                    .filter(|to| members.contains(to))
                    .cloned()
                    .collect::<Vec<_>>();
                targets.sort();
                for target in targets {
                    if target == *start {
                        let mut found = path;
                        found.push(start.clone());
                        return found;
                    }
                    if seen.insert(target.clone()) {
                        let mut extended = path.clone();
                        extended.push(target.clone());
                        queue.push_back((target, extended));
                    }
                }
            }
        }
    }
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edge(from: &str, to: &str) -> DependencyEdge {
        DependencyEdge {
            from: from.into(),
            to: to.into(),
            specifier: format!("./{to}"),
            kind: DependencyKind::TypeOnly,
        }
    }

    #[test]
    fn identifies_new_cycles_expansions_added_internal_edges_and_removals() {
        let before = vec![
            edge("a", "b"),
            edge("b", "a"),
            edge("x", "y"),
            edge("y", "z"),
            edge("z", "y"),
        ];
        let after = vec![
            edge("a", "b"),
            edge("b", "a"),
            edge("b", "c"),
            edge("c", "b"),
            edge("x", "y"),
        ];
        let changes = compare_cycles(&before, &after);
        assert_eq!(
            changes.removed_cycles,
            vec![vec![String::from("y"), String::from("z")]]
        );
        assert_eq!(changes.introduced.len(), 1);
        assert!(changes.introduced[0].expanded_existing);
        assert_eq!(changes.introduced[0].modules, vec!["a", "b", "c"]);
        assert_eq!(changes.introduced[0].path, vec!["a", "b", "a"]);
    }

    #[test]
    fn unchanged_cycles_are_ignored_and_new_edge_inside_old_scc_is_reported() {
        let before = vec![edge("a", "b"), edge("b", "a")];
        let after = vec![edge("a", "b"), edge("b", "a"), edge("a", "a")];
        let changes = compare_cycles(&before, &after);
        assert_eq!(changes.introduced.len(), 1);
        assert!(!changes.introduced[0].expanded_existing);
        assert!(changes.introduced[0].added_edge_within_existing);
        assert_eq!(changes.introduced[0].new_edges, vec![edge("a", "a")]);
    }

    #[test]
    #[ignore = "manual dependency graph comparison performance measurement"]
    fn measures_large_graph_comparison() {
        use std::time::Instant;

        let count = 1_000;
        let before = (0..count - 1)
            .map(|index| {
                edge(
                    &format!("src/{index:04}.ts"),
                    &format!("src/{:04}.ts", index + 1),
                )
            })
            .collect::<Vec<_>>();
        let mut after = before.clone();
        after.push(edge("src/0999.ts", "src/0000.ts"));
        let started = Instant::now();
        let changes = compare_cycles(&before, &after);
        let elapsed = started.elapsed();
        assert_eq!(changes.introduced.len(), 1);
        println!(
            "cycle comparison: {count} modules, {} before edges, {} after edges, {:.3} ms",
            before.len(),
            after.len(),
            elapsed.as_secs_f64() * 1_000.0
        );
    }
}
