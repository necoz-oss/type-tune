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

impl DependencyKind {
    /// Merges evidence conservatively: any ambiguous source keeps the aggregate ambiguous.
    #[must_use]
    pub const fn merge(self, other: Self) -> Self {
        match (self, other) {
            (Self::Ambiguous, _) | (_, Self::Ambiguous) => Self::Ambiguous,
            (Self::TypeOnly, Self::TypeOnly) => Self::TypeOnly,
        }
    }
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

/// How the after-graph cycle differs from the before graph.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CycleChangeKind {
    /// The after graph contains a component with no previously cyclic module.
    New,
    /// The after component contains modules from a smaller existing cycle component.
    ExpandedExisting,
    /// The same existing component gained a structural edge that participates in a cycle.
    AddedEdgeWithinExisting,
}

/// A cycle or cycle expansion found in the after graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CycleChange {
    /// Structural change classification.
    pub kind: CycleChangeKind,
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
    let before_graph = ModuleGraph::new(before);
    let after_graph = ModuleGraph::new(after);
    let removed_cycles = before_graph
        .cyclic_components
        .iter()
        .filter(|component| !after_graph.preserves_cycle_component(component))
        .cloned()
        .collect();
    let mut result = CycleComparison {
        removed_cycles,
        introduced: Vec::new(),
    };

    let new_edges = after_graph
        .topology
        .difference(&before_graph.topology)
        .cloned()
        .collect::<Vec<_>>();
    let evidence = aggregate_edge_evidence(after);
    let mut new_edges_by_component = BTreeMap::<usize, Vec<StructuralEdge>>::new();
    for edge in new_edges {
        if let Some(component_index) = after_graph.component_index_for_edge(&edge) {
            new_edges_by_component
                .entry(component_index)
                .or_default()
                .push(edge);
        }
    }

    for (component_index, component) in after_graph.cyclic_components.iter().enumerate() {
        let Some(component_edges) = new_edges_by_component.remove(&component_index) else {
            continue;
        };
        let same_existing_component = before_graph.has_same_cycle_component(component);
        let overlaps_existing_cycle = component
            .iter()
            .any(|module| before_graph.cyclic_component_by_module.contains_key(module));
        let kind = if same_existing_component {
            CycleChangeKind::AddedEdgeWithinExisting
        } else if overlaps_existing_cycle {
            CycleChangeKind::ExpandedExisting
        } else {
            CycleChangeKind::New
        };
        let introduced_edge = component_edges
            .first()
            .expect("a changed cycle component has a new structural edge");
        result.introduced.push(CycleChange {
            kind,
            modules: component.clone(),
            path: representative_cycle(component, &after_graph.adjacency, introduced_edge),
            new_edges: component_edges
                .iter()
                .filter_map(|edge| evidence.get(edge).cloned())
                .collect(),
        });
    }
    result.removed_cycles.sort();
    result
        .introduced
        .sort_by(|left, right| left.modules.cmp(&right.modules));
    result
}

type StructuralEdge = (String, String);

struct ModuleGraph {
    topology: BTreeSet<StructuralEdge>,
    adjacency: BTreeMap<String, BTreeSet<String>>,
    cyclic_components: Vec<Vec<String>>,
    cyclic_component_by_module: BTreeMap<String, usize>,
}

impl ModuleGraph {
    fn new(edges: &[DependencyEdge]) -> Self {
        let topology = topology(edges);
        let adjacency = adjacency(&topology);
        let cyclic_components = cyclic_sccs(&adjacency);
        let cyclic_component_by_module = cyclic_components
            .iter()
            .enumerate()
            .flat_map(|(index, component)| {
                component.iter().cloned().map(move |module| (module, index))
            })
            .collect();
        Self {
            topology,
            adjacency,
            cyclic_components,
            cyclic_component_by_module,
        }
    }

    fn component_index_for_edge(&self, (from, to): &StructuralEdge) -> Option<usize> {
        let component_index = *self.cyclic_component_by_module.get(from)?;
        (self.cyclic_component_by_module.get(to) == Some(&component_index))
            .then_some(component_index)
    }

    fn preserves_cycle_component(&self, before: &[String]) -> bool {
        let Some(first) = before.first() else {
            return false;
        };
        let Some(component_index) = self.cyclic_component_by_module.get(first) else {
            return false;
        };
        let after = &self.cyclic_components[*component_index];
        before
            .iter()
            .all(|module| after.binary_search(module).is_ok())
    }

    fn has_same_cycle_component(&self, component: &[String]) -> bool {
        let Some(first) = component.first() else {
            return false;
        };
        let Some(component_index) = self.cyclic_component_by_module.get(first) else {
            return false;
        };
        self.cyclic_components[*component_index] == component
    }
}

#[derive(Default)]
struct EdgeEvidence {
    specifiers: BTreeSet<String>,
    kind: Option<DependencyKind>,
}

fn aggregate_edge_evidence(edges: &[DependencyEdge]) -> BTreeMap<StructuralEdge, DependencyEdge> {
    let mut evidence = BTreeMap::<StructuralEdge, EdgeEvidence>::new();
    for edge in edges {
        let aggregate = evidence
            .entry((edge.from.clone(), edge.to.clone()))
            .or_default();
        aggregate.specifiers.insert(edge.specifier.clone());
        aggregate.kind = Some(
            aggregate
                .kind
                .map_or(edge.kind, |kind| kind.merge(edge.kind)),
        );
    }
    evidence
        .into_iter()
        .map(|((from, to), aggregate)| {
            let edge = DependencyEdge {
                from: from.clone(),
                to: to.clone(),
                specifier: aggregate
                    .specifiers
                    .into_iter()
                    .next()
                    .expect("each edge has a source specifier"),
                kind: aggregate.kind.expect("each edge has a dependency kind"),
            };
            ((from, to), edge)
        })
        .collect()
}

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

fn cyclic_sccs(adjacency: &BTreeMap<String, BTreeSet<String>>) -> Vec<Vec<String>> {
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
    let mut queue = VecDeque::from([to.clone()]);
    let mut parent = BTreeMap::<String, String>::new();
    let mut seen = BTreeSet::from([to.clone()]);
    while let Some(node) = queue.pop_front() {
        for target in adjacency[&node]
            .iter()
            .filter(|target| members.contains(target))
        {
            if target == from {
                parent.insert(from.clone(), node.clone());
                let mut return_path = vec![from.clone()];
                let mut cursor = from;
                while cursor != to {
                    cursor = parent
                        .get(cursor)
                        .expect("BFS parent exists for every visited path node");
                    return_path.push(cursor.clone());
                }
                return_path.reverse();
                return std::iter::once(from.clone()).chain(return_path).collect();
            }
            if seen.insert(target.clone()) {
                parent.insert(target.clone(), node.clone());
                queue.push_back(target.clone());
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
        assert_eq!(changes.introduced[0].kind, CycleChangeKind::New);
        assert_eq!(changes.introduced[0].path, vec!["a", "b", "a"]);
    }

    #[test]
    fn leaves_existing_unrelated_cycles_unchanged() {
        let before = vec![edge("a", "b"), edge("b", "a")];
        let after = [before.clone(), vec![edge("x", "y"), edge("y", "x")]].concat();
        let changes = compare_cycles(&before, &after);
        assert_eq!(changes.introduced.len(), 1);
        assert_eq!(changes.introduced[0].modules, vec!["x", "y"]);
        assert_eq!(changes.introduced[0].kind, CycleChangeKind::New);
    }

    #[test]
    fn reports_scc_expansion_and_path_through_a_new_edge() {
        let before = vec![edge("a", "b"), edge("b", "a")];
        let after = [before.clone(), vec![edge("b", "c"), edge("c", "b")]].concat();
        let changes = compare_cycles(&before, &after);
        assert_eq!(changes.introduced.len(), 1);
        assert_eq!(
            changes.introduced[0].kind,
            CycleChangeKind::ExpandedExisting
        );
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
        assert_eq!(
            changes.introduced[0].kind,
            CycleChangeKind::AddedEdgeWithinExisting
        );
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
        assert_eq!(changes.introduced[0].path, vec!["a", "b", "a"]);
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

        const MODULE_COUNT: usize = 1_000;
        let before = (0..MODULE_COUNT - 1)
            .map(|index| {
                edge(
                    &format!("src/module-{index}.ts"),
                    &format!("src/module-{}.ts", index + 1),
                )
            })
            .collect::<Vec<_>>();
        let mut after = before.clone();
        let last_module = MODULE_COUNT - 1;
        after.push(edge(
            &format!("src/module-{last_module}.ts"),
            "src/module-0.ts",
        ));
        let started = Instant::now();
        let changes = compare_cycles(&before, &after);
        let elapsed = started.elapsed();
        assert_eq!(changes.introduced.len(), 1);
        println!(
            "cycle comparison: {MODULE_COUNT} modules, {} before edges, {} after edges, {:.3} ms",
            before.len(),
            after.len(),
            elapsed.as_secs_f64() * 1_000.0
        );
    }
}
