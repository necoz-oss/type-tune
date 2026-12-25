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
    let before_topology = topology(before);
    let after_topology = topology(after);
    let before_adjacency = adjacency(&before_topology);
    let after_adjacency = adjacency(&after_topology);
    let before_sccs = cyclic_sccs_from_adjacency(&before_adjacency);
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
        let new_internal_edges = after_topology
            .difference(&before_topology)
            .filter(|(from, to)| component.contains(from) && component.contains(to))
            .cloned()
            .collect::<Vec<_>>();
        let unchanged = before_sccs.contains(&component) && new_internal_edges.is_empty();
        if unchanged {
            continue;
        }
        let expanded_existing = before_sccs
            .iter()
            .any(|old| old != &component && old.iter().any(|node| component.contains(node)));
        let new_edges = diagnostic_edges(after, &new_internal_edges);
        let path = new_internal_edges.first().map_or_else(Vec::new, |edge| {
            representative_cycle(&component, &after_adjacency, edge)
        });
        result.introduced.push(CycleChange {
            expanded_existing,
            added_edge_within_existing: before_sccs.contains(&component)
                && !new_internal_edges.is_empty(),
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

type StructuralEdge = (String, String);

fn topology(edges: &[DependencyEdge]) -> BTreeSet<StructuralEdge> {
    edges
        .iter()
        .map(|edge| (edge.from.clone(), edge.to.clone()))
        .collect()
}

fn adjacency(edges: &BTreeSet<StructuralEdge>) -> BTreeMap<String, BTreeSet<String>> {
    let mut adjacency: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (from, to) in edges {
        adjacency
            .entry(from.clone())
            .or_default()
            .insert(to.clone());
        adjacency.entry(to.clone()).or_default();
    }
    adjacency
}

fn diagnostic_edges(after: &[DependencyEdge], new_edges: &[StructuralEdge]) -> Vec<DependencyEdge> {
    new_edges
        .iter()
        .filter_map(|(from, to)| {
            let mut matching = after
                .iter()
                .filter(|edge| edge.from == *from && edge.to == *to)
                .cloned()
                .collect::<Vec<_>>();
            matching.sort();
            let mut representative = matching.first()?.clone();
            if matching
                .iter()
                .any(|edge| edge.kind == DependencyKind::Ambiguous)
            {
                representative.kind = DependencyKind::Ambiguous;
            }
            Some(representative)
        })
        .collect()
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
    introduced_edge: &StructuralEdge,
) -> Vec<String> {
    let members = component.iter().collect::<BTreeSet<_>>();
    let (from, to) = introduced_edge;
    if from == to {
        return vec![from.clone(), from.clone()];
    }
    let mut queue = VecDeque::from([(to.clone(), vec![from.clone(), to.clone()])]);
    let mut seen = BTreeSet::from([to.clone()]);
    while let Some((node, path)) = queue.pop_front() {
        for target in adjacency[&node]
            .iter()
            .filter(|target| members.contains(target))
        {
            if target == from {
                let mut found = path;
                found.push(from.clone());
                return found;
            }
            if seen.insert(target.clone()) {
                let mut extended = path.clone();
                extended.push(target.clone());
                queue.push_back((target.clone(), extended));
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
    fn reports_new_cycle_between_acyclic_modules() {
        let changes = compare_cycles(&[], &[edge("a", "b"), edge("b", "a")]);
        assert_eq!(changes.introduced.len(), 1);
        assert!(!changes.introduced[0].expanded_existing);
        assert_eq!(changes.introduced[0].path, vec!["a", "b", "a"]);
    }

    #[test]
    fn leaves_existing_unrelated_cycles_unchanged() {
        let before = vec![edge("a", "b"), edge("b", "a")];
        let after = [before.clone(), vec![edge("x", "y"), edge("y", "x")]].concat();
        let changes = compare_cycles(&before, &after);
        assert_eq!(changes.introduced.len(), 1);
        assert_eq!(changes.introduced[0].modules, vec!["x", "y"]);
        assert!(!changes.introduced[0].expanded_existing);
    }

    #[test]
    fn reports_scc_expansion_and_path_through_a_new_edge() {
        let before = vec![edge("a", "b"), edge("b", "a")];
        let after = [before.clone(), vec![edge("b", "c"), edge("c", "b")]].concat();
        let changes = compare_cycles(&before, &after);
        assert_eq!(changes.introduced.len(), 1);
        assert!(changes.introduced[0].expanded_existing);
        assert_eq!(changes.introduced[0].modules, vec!["a", "b", "c"]);
        assert_eq!(changes.introduced[0].path, vec!["b", "c", "b"]);
        assert!(changes.introduced[0].new_edges.iter().any(|edge| {
            changes.introduced[0]
                .path
                .windows(2)
                .any(|pair| pair[0] == edge.from && pair[1] == edge.to)
        }));
    }

    #[test]
    fn reports_new_edges_inside_an_existing_scc() {
        let before = vec![edge("a", "b"), edge("b", "a")];
        let after = vec![edge("a", "b"), edge("b", "a"), edge("a", "a")];
        let changes = compare_cycles(&before, &after);
        assert_eq!(changes.introduced.len(), 1);
        assert!(!changes.introduced[0].expanded_existing);
        assert!(changes.introduced[0].added_edge_within_existing);
        assert_eq!(changes.introduced[0].path, vec!["a", "a"]);
        assert_eq!(changes.introduced[0].new_edges, vec![edge("a", "a")]);
    }

    #[test]
    fn specifier_and_classification_changes_do_not_change_topology() {
        let before = vec![edge("a", "b"), edge("b", "a")];
        let mut after = before.clone();
        after[0].specifier = "@/b".into();
        after[0].kind = DependencyKind::Ambiguous;
        let changes = compare_cycles(&before, &after);
        assert!(changes.introduced.is_empty());
        assert!(changes.removed_cycles.is_empty());
    }

    #[test]
    fn aggregates_duplicate_structural_edges_conservatively_for_diagnostics() {
        let mut explicit = edge("a", "b");
        explicit.specifier = "./b".into();
        let mut ambiguous = edge("a", "b");
        ambiguous.specifier = "@/b".into();
        ambiguous.kind = DependencyKind::Ambiguous;
        let after = vec![explicit, ambiguous, edge("b", "a")];
        let changes = compare_cycles(&[], &after);
        let ab = changes.introduced[0]
            .new_edges
            .iter()
            .find(|edge| edge.from == "a" && edge.to == "b")
            .expect("aggregated a -> b edge");
        assert_eq!(ab.specifier, "./b");
        assert_eq!(ab.kind, DependencyKind::Ambiguous);
        assert_eq!(changes.introduced[0].new_edges.len(), 2);
    }

    #[test]
    fn reports_cycles_removed_by_the_rewrite() {
        let before = vec![edge("a", "b"), edge("b", "a")];
        let changes = compare_cycles(&before, &[edge("a", "b")]);
        assert_eq!(changes.removed_cycles, vec![vec!["a", "b"]]);
        assert!(changes.introduced.is_empty());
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
