//! A directed graph closed under transitivity.
use std::{
    borrow::Borrow,
    hash::Hash,
    sync::atomic::{AtomicU32, Ordering},
};

use itertools::Itertools;
use petgraph::{
    Direction,
    algo::{DfsSpace, has_path_connecting},
    graphmap::{DiGraphMap, NodeTrait},
    visit::{Dfs, EdgeFiltered, Reversed, Walker},
};

use crate::ast::{SeqHashMap, SeqHashSet};

/// Remove from this graph any edges that are redundant by transitivity.
///
/// This has complexity O(E * V).
fn transitive_skeleton<N: NodeTrait>(mut graph: DiGraphMap<N, ()>) -> DiGraphMap<N, ()> {
    let mut space = DfsSpace::new(&graph);
    let edges = graph
        .all_edges()
        .map(|(source, target, ())| (source, target))
        .collect_vec();
    for (source, target) in edges {
        graph.remove_edge(source, target);
        if !has_path_connecting(&graph, source, target, Some(&mut space)) {
            graph.add_edge(source, target, ());
        }
    }
    graph
}

/// Globally unique ID for an SCC.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct SccId(u32);

impl SccId {
    fn fresh() -> Self {
        static NEXT_ID: AtomicU32 = AtomicU32::new(0);
        let next = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        if next == u32::MAX {
            panic!("overflow making a fresh node id in `TransitiveGraph`")
        }
        Self(next)
    }
}

/// A value that can be used as a node in a [`TransitiveGraph`].
pub trait TransitiveNode: Clone + Ord + Hash {}

impl<T: Clone + Ord + Hash> TransitiveNode for T {}

/// A directed graph closed under transitivity.
#[derive(Clone)]
pub struct TransitiveGraph<N: TransitiveNode> {
    /// DAG of SCCs.
    graph: DiGraphMap<SccId, ()>,
    /// Map from each node to its SCC.
    node_to_scc: SeqHashMap<N, SccId>,
    /// Record the nodes in each SCC.
    sccs: SeqHashMap<SccId, SeqHashSet<N>>,
}

impl<N: TransitiveNode> TransitiveGraph<N> {
    pub fn new() -> Self {
        Self {
            graph: DiGraphMap::new(),
            node_to_scc: SeqHashMap::new(),
            sccs: SeqHashMap::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.node_to_scc.is_empty()
    }

    pub fn has_node(&self, node: impl Borrow<N>) -> bool {
        self.scc_opt(node).is_some()
    }

    pub fn nodes(&self) -> impl Iterator<Item = N> + '_ {
        self.node_to_scc.keys().cloned()
    }

    /// Make a copy of this graph with only the subgraph between the selected nodes.
    pub fn restrict_to(&self, nodes: &SeqHashSet<N>) -> Self {
        let mut subgraph = Self::new();
        // Register the nodes in the subgraph, keeping the same scc ids.
        let mut retained_sccs = SeqHashSet::new();
        for node in nodes {
            if let Some(scc) = self.scc_opt(node) {
                subgraph.graph.add_node(scc);
                subgraph.node_to_scc.insert(node.clone(), scc);
                subgraph.sccs.entry(scc).or_default().insert(node.clone());
                retained_sccs.insert(scc);
            } else {
                subgraph.add_node(node.clone());
            }
        }

        // Connect reachable sccs, trying to keep the graph sparse.
        let graph = &self.graph;
        for &source in &retained_sccs {
            // Explore the graph where we remove edges starting from other retained sccs, since
            // they will add their outgoing edges themselves.
            let pruned_graph = EdgeFiltered::from_fn(graph, |(edge_source, _, _)| {
                edge_source == source || !retained_sccs.contains(&edge_source)
            });
            // Add edges to all the retained sccs thus reachable.
            for target in Dfs::new(&pruned_graph, source)
                .iter(&pruned_graph)
                .skip(1)
                .filter(|target| retained_sccs.contains(target))
            {
                subgraph.graph.add_edge(source, target, ());
            }
        }
        subgraph
    }

    /// Add a node to the graph.
    ///
    /// Returns whether the graph was modified.
    pub fn add_node(&mut self, node: N) -> bool {
        if self.has_node(&node) {
            return false;
        }
        let scc = SccId::fresh();
        self.graph.add_node(scc);
        self.sccs.insert(scc, [node.clone()].into());
        self.node_to_scc.insert(node, scc);
        true
    }

    /// Remove a node from the graph, preserving paths between other nodes.
    ///
    /// Returns whether the graph was modified.
    pub fn forget_node(&mut self, node: N) -> bool {
        let Some(scc) = self.node_to_scc.swap_remove(&node) else {
            return false;
        };
        let nodes = self.sccs.get_mut(&scc).unwrap();
        nodes.swap_remove(&node);
        if nodes.is_empty() {
            let graph = &mut self.graph;
            let incoming = graph
                .edges_directed(scc, Direction::Incoming)
                .map(|(source, _, ())| source)
                .collect_vec();
            let outgoing = graph.edges(scc).map(|(_, target, ())| target).collect_vec();
            for (&predecessor, &successor) in incoming.iter().cartesian_product(&outgoing) {
                graph.add_edge(predecessor, successor, ());
            }
            graph.remove_node(scc);
            self.sccs.swap_remove(&scc).unwrap();
        }
        true
    }

    /// Whether `target` is reachable from `source`. Returns false if either node is absent.
    pub fn has_edge(&self, source: impl Borrow<N>, target: impl Borrow<N>) -> bool {
        let (Some(source), Some(target)) = (self.scc_opt(source), self.scc_opt(target)) else {
            return false;
        };
        self.can_reach(source, target)
    }

    /// Compute which of `targets` is reachable from `source`.
    pub fn reachables(&self, source: impl Borrow<N>, targets: impl Iterator<Item = N>) -> Vec<N> {
        let reachable_sccs: SeqHashSet<_> = Dfs::new(&self.graph, self.scc(source))
            .iter(&self.graph)
            .collect();
        targets
            .filter(|target| reachable_sccs.contains(&self.scc(target)))
            .collect()
    }

    /// Add an edge from `source` to `target`.
    ///
    /// Returns whether the graph was modified.
    pub fn add_edge(&mut self, source: N, target: N) -> bool {
        self.add_node(source.clone());
        self.add_node(target.clone());
        let source = self.scc(&source);
        let target = self.scc(&target);
        self.add_scc_edge(source, target)
    }

    /// Iterator over nodes reachable from `node`.
    pub fn successors(&self, node: impl Borrow<N>) -> impl Iterator<Item = N> {
        if let Some(scc) = self.scc_opt(node) {
            Dfs::new(&self.graph, scc)
                .iter(&self.graph)
                .flat_map(|scc| self.sccs[&scc].iter().cloned())
                .collect_vec()
        } else {
            Vec::new()
        }
        .into_iter()
    }

    /// The strongly connected components of this graph.
    pub fn sccs(&self) -> Vec<Vec<N>> {
        self.sccs
            .values()
            .map(|scc| scc.iter().cloned().collect_vec())
            .collect()
    }

    /// Add every node and edge represented by `other`.
    pub fn merge(&mut self, other: &Self) {
        for nodes in other.sccs.values() {
            self.add_node(nodes[0].clone());
            if nodes.len() > 1 {
                for (source, target) in nodes.iter().circular_tuple_windows() {
                    self.add_edge(source.clone(), target.clone());
                }
            }
        }
        for (source, target, ()) in other.graph.all_edges() {
            let source = other.representative(source);
            let target = other.representative(target);
            let (source, target) = (self.scc(&source), self.scc(&target));
            self.add_scc_edge(source, target);
        }
    }

    /// A minimal set of edges with the same transitive closure as this graph.
    pub fn edges_skeleton(&self) -> Vec<(N, N)> {
        let mut edges = Vec::new();
        for scc in self.sccs() {
            if scc.len() > 1 {
                // Emit a simple cycle for each scc.
                edges.extend(scc.into_iter().circular_tuple_windows::<(_, _)>());
            }
        }
        // Emit an edge between representatives for each necessary edge in the graph.
        let reduced = transitive_skeleton(self.graph.clone());
        edges.extend(reduced.all_edges().map(|(source, target, ())| {
            let source = self.sccs[&source].first().unwrap().clone();
            let target = self.sccs[&target].first().unwrap().clone();
            (source, target)
        }));
        edges.sort();
        edges
    }

    /// Whether the given relation induces a bijection between the SCCs of the two graphs under
    /// which they have the same reachability relation.
    pub fn equivalent_to<M: TransitiveNode>(
        &self,
        other: &TransitiveGraph<M>,
        relation: &Relation<N, M>,
    ) -> bool {
        if self.sccs.len() != other.sccs.len() {
            return false;
        }

        let mut bijection = Bijection::new();
        for (left, right) in &relation.pairs {
            let (Some(left), Some(right)) = (self.scc_opt(left), other.scc_opt(right)) else {
                return false;
            };
            if !bijection.insert(left, right) {
                return false;
            }
        }
        if bijection.len() != self.sccs.len() {
            return false;
        }

        // Check mutual subsetting.
        let left_is_subset = self.graph.all_edges().all(|(source, target, _)| {
            other.can_reach(bijection.ltor(source), bijection.ltor(target))
        });
        let right_is_subset = other.graph.all_edges().all(|(source, target, _)| {
            self.can_reach(bijection.rtol(source), bijection.rtol(target))
        });
        left_is_subset && right_is_subset
    }

    // Helpers
    fn scc(&self, n: impl Borrow<N>) -> SccId {
        self.node_to_scc[n.borrow()]
    }
    fn scc_opt(&self, n: impl Borrow<N>) -> Option<SccId> {
        self.node_to_scc.get(n.borrow()).copied()
    }
    fn representative(&self, scc: SccId) -> N {
        self.sccs[&scc][0].clone()
    }

    fn can_reach(&self, source: SccId, target: SccId) -> bool {
        let graph = &self.graph;
        if source == target || graph.contains_edge(source, target) {
            return true;
        }
        // Early exit if the node has no incoming edges.
        let target_has_incoming_edge = graph
            .edges_directed(target, Direction::Incoming)
            .next()
            .is_some();
        target_has_incoming_edge && has_path_connecting(graph, source, target, None)
    }

    fn add_scc_edge(&mut self, source: SccId, target: SccId) -> bool {
        if self.can_reach(source, target) {
            return false;
        } else if self.can_reach(target, source) {
            self.merge_sccs([target, source]);
        } else {
            self.graph.add_edge(source, target, ());
        }
        true
    }

    /// Merge a set of SCCs into one.
    fn merge_sccs(&mut self, to_merge: impl IntoIterator<Item = SccId>) -> SccId {
        let mut to_merge: SeqHashSet<_> = to_merge.into_iter().collect();
        match to_merge.len() {
            0 => {
                let scc = SccId::fresh();
                self.graph.add_node(scc);
                self.sccs.entry(scc).or_default();
                return scc;
            }
            1 => return to_merge[0],
            _ => {}
        }
        let graph = &mut self.graph;

        // Add any scc that's between two of the merged sccs to the set, as they need to be merged
        // too to avoid cycles.
        let backward = Reversed(&*graph);
        let mut forward_dfs = Dfs::empty(&*graph);
        let mut backward_dfs = Dfs::empty(&backward);
        forward_dfs.stack.extend(to_merge.iter().copied());
        backward_dfs.stack.extend(to_merge.iter().copied());
        let descendants: SeqHashSet<_> = forward_dfs.iter(&*graph).collect();
        let ancestors: SeqHashSet<_> = backward_dfs.iter(&backward).collect();
        to_merge.extend(descendants.intersection(&ancestors).copied());

        let merged_scc = SccId::fresh();
        graph.add_node(merged_scc);

        let mut incoming = SeqHashSet::new();
        let mut outgoing = SeqHashSet::new();
        for &scc in &to_merge {
            for (direction, neighbors) in [
                (Direction::Incoming, &mut incoming),
                (Direction::Outgoing, &mut outgoing),
            ] {
                for (source, target, ()) in graph.edges_directed(scc, direction) {
                    let neighbor = if direction == Direction::Incoming {
                        source
                    } else {
                        target
                    };
                    if !to_merge.contains(&neighbor) {
                        neighbors.insert(neighbor);
                    }
                }
            }
        }
        for scc in incoming {
            graph.add_edge(scc, merged_scc, ());
        }
        for scc in outgoing {
            graph.add_edge(merged_scc, scc, ());
        }

        let mut merged_nodes = SeqHashSet::new();
        for scc in to_merge {
            graph.remove_node(scc);
            let nodes = self.sccs.swap_remove(&scc).unwrap();
            for node in &nodes {
                self.node_to_scc.insert(node.clone(), merged_scc);
            }
            merged_nodes.extend(nodes);
        }
        self.sccs.insert(merged_scc, merged_nodes);
        merged_scc
    }
}

impl<N: TransitiveNode> Default for TransitiveGraph<N> {
    fn default() -> Self {
        Self::new()
    }
}

/// A relation between two sets of nodes.
#[derive(Clone, Debug)]
pub struct Relation<N, M> {
    pairs: Vec<(N, M)>,
}

impl<N: TransitiveNode, M: TransitiveNode> Relation<N, M> {
    pub fn new() -> Self {
        Self { pairs: Vec::new() }
    }

    /// Add a pair to the relation.
    pub fn insert(&mut self, left: N, right: M) {
        self.pairs.push((left, right));
    }
}

impl<N: TransitiveNode, M: TransitiveNode> Default for Relation<N, M> {
    fn default() -> Self {
        Self::new()
    }
}

/// A bijection between two sets of nodes.
#[derive(Clone, Debug)]
pub struct Bijection<N, M> {
    left_to_right: SeqHashMap<N, M>,
    right_to_left: SeqHashMap<M, N>,
}

impl<N: TransitiveNode, M: TransitiveNode> Bijection<N, M> {
    pub fn new() -> Self {
        Self {
            left_to_right: SeqHashMap::new(),
            right_to_left: SeqHashMap::new(),
        }
    }

    /// Add a pair to the bijection, or return `false` if it conflicts with an existing pair.
    pub fn insert(&mut self, left: N, right: M) -> bool {
        match (
            self.left_to_right.get(&left),
            self.right_to_left.get(&right),
        ) {
            (None, None) => {
                self.left_to_right.insert(left.clone(), right.clone());
                self.right_to_left.insert(right, left);
                true
            }
            (Some(mapped_right), Some(mapped_left)) => {
                mapped_right == &right && mapped_left == &left
            }
            _ => false,
        }
    }

    pub fn len(&self) -> usize {
        self.left_to_right.len()
    }
    pub fn is_empty(&self) -> bool {
        self.left_to_right.is_empty()
    }
    pub fn ltor(&self, node: N) -> M {
        self.left_to_right[&node].clone()
    }
    pub fn rtol(&self, node: M) -> N {
        self.right_to_left[&node].clone()
    }
    pub fn contains_left(&self, node: N) -> bool {
        self.left_to_right.contains_key(&node)
    }
}

impl<N: TransitiveNode, M: TransitiveNode> Default for Bijection<N, M> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::{Relation, TransitiveGraph};
    use crate::ast::SeqHashSet;

    #[test]
    fn edge_queries_handle_missing_nodes() {
        let mut graph = TransitiveGraph::new();
        assert!(!graph.has_edge(0, 0));
        graph.add_node(0);
        assert!(graph.has_edge(0, 0));
        assert!(!graph.has_edge(0, 1));
        assert!(!graph.has_edge(1, 0));

        graph.add_edge(0, 1);
        assert!(graph.has_edge(0, 1));
        assert!(!graph.has_edge(1, 0));
    }

    #[test]
    fn reachable_targets_include_scc_members() {
        let mut graph = TransitiveGraph::new();
        graph.add_edge(0, 1);
        graph.add_edge(1, 2);
        graph.add_edge(2, 1);
        graph.add_node(3);
        graph.add_node(4);

        assert_eq!(graph.reachables(0, [0, 2, 3].iter().copied()), [0, 2]);
        assert_eq!(graph.reachables(0, [2, 3, 0, 2, 4].into_iter()), [2, 0, 2]);
    }

    #[test]
    fn forgotten_values_can_be_recycled() {
        let mut graph = TransitiveGraph::new();
        graph.add_edge(0, 1);
        graph.add_edge(4, 1);
        graph.add_edge(1, 2);
        graph.add_edge(1, 3);

        assert!(graph.forget_node(1));
        assert!(!graph.has_node(1));
        assert_eq!(graph.graph.node_count(), 4);
        assert_eq!(graph.sccs.len(), 4);
        for source in [0, 4] {
            for target in [2, 3] {
                assert!(graph.has_edge(source, target));
            }
        }
        assert_eq!(
            graph
                .edges_skeleton()
                .into_iter()
                .collect::<SeqHashSet<_>>(),
            [(0, 2), (0, 3), (4, 2), (4, 3)].into()
        );

        assert!(graph.add_node(1));
        assert!(!graph.has_edge(0, 1));
        assert!(!graph.has_edge(1, 2));
        assert!(graph.has_edge(0, 2));
    }

    #[test]
    fn cycles_become_sccs() {
        let mut graph = TransitiveGraph::new();
        graph.add_edge(0, 1);
        graph.add_edge(1, 0);
        graph.add_edge(0, 2);
        graph.add_edge(2, 3);
        graph.add_edge(0, 3);

        assert_eq!(graph.sccs(), [vec![0, 1], vec![2], vec![3]]);
        assert_eq!(
            graph
                .edges_skeleton()
                .into_iter()
                .collect::<SeqHashSet<_>>(),
            [(0, 1), (0, 2), (1, 0), (2, 3)].into()
        );
    }

    #[test]
    fn edge_queries_do_not_cache_the_discovered_path() {
        let mut graph = TransitiveGraph::new();
        graph.add_edge(0, 1);
        graph.add_edge(1, 2);
        graph.add_edge(2, 3);

        let zero = graph.scc(0);
        let one = graph.scc(1);
        let two = graph.scc(2);
        let three = graph.scc(3);
        assert!(!graph.graph.contains_edge(zero, two));
        assert!(!graph.graph.contains_edge(one, three));

        assert!(graph.has_edge(0, 3));

        assert!(!graph.graph.contains_edge(zero, two));
        assert!(!graph.graph.contains_edge(zero, three));
        assert!(!graph.graph.contains_edge(one, three));
        assert_eq!(graph.graph.edge_count(), 3);
    }

    #[test]
    fn long_chain_queries_keep_the_graph_sparse() {
        let mut graph = TransitiveGraph::new();
        for i in 1..128 {
            graph.add_edge(i - 1, i);
            assert!(graph.has_edge(0, i));
        }
        for i in 0..128 {
            for j in 0..128 {
                assert_eq!(graph.has_edge(i, j), i <= j);
            }
        }
        assert_eq!(graph.graph.edge_count(), 127);
    }

    #[test]
    fn adding_a_cycle_merges_every_scc_on_every_path() {
        let mut graph = TransitiveGraph::new();
        graph.add_edge(0, 1);
        graph.add_edge(1, 3);
        graph.add_edge(0, 2);
        graph.add_edge(2, 3);

        graph.add_edge(3, 0);

        let sccs = graph.sccs();
        assert_eq!(sccs.len(), 1);
        assert_eq!(
            sccs[0].iter().copied().collect::<SeqHashSet<_>>(),
            [0, 1, 2, 3].into()
        );
        assert_eq!(graph.graph.node_count(), 1);
    }

    #[test]
    fn union_does_not_confuse_branch_local_scc_ids() {
        let mut left = TransitiveGraph::new();
        left.add_node(0);
        let mut right = left.clone();

        left.add_edge(0, 1);
        right.add_edge(2, 0);
        left.merge(&right);

        assert!(left.has_edge(0, 1));
        assert!(left.has_edge(2, 0));
        assert!(left.has_edge(2, 1));
        assert!(!left.has_edge(1, 2));
    }

    #[test]
    fn union_keeps_independent_sccs_distinct() {
        let mut left = TransitiveGraph::new();
        left.add_node(0);
        let mut right = TransitiveGraph::new();
        right.add_node(1);

        left.merge(&right);

        assert_eq!(left.nodes().collect::<Vec<_>>(), [0, 1]);
        assert!(!left.has_edge(0, 1));
        assert!(!left.has_edge(1, 0));
    }

    #[test]
    fn union_merges_a_cycle_created_across_branches() {
        let mut left = TransitiveGraph::new();
        left.add_node(0);
        left.add_node(1);
        let mut right = left.clone();

        left.add_edge(0, 1);
        right.add_edge(1, 0);
        left.merge(&right);

        assert_eq!(left.sccs(), [vec![0, 1]]);
    }

    #[test]
    fn union_imports_an_scc_and_absorbs_existing_paths() {
        let mut left = TransitiveGraph::new();
        left.add_edge(0, 1);
        left.add_edge(1, 2);
        let mut right = TransitiveGraph::new();
        right.add_edge(0, 2);
        right.add_edge(2, 3);
        right.add_edge(3, 0);
        right.add_edge(3, 4);

        left.merge(&right);

        // Importing {0, 2, 3} must also absorb 1 along the existing path from 0 to 2.
        for node in [1, 2, 3] {
            assert_eq!(left.scc(0), left.scc(node));
        }
        assert!(left.has_edge(0, 4));
        assert!(!left.has_edge(4, 0));
    }

    #[test]
    fn restriction_preserves_paths_through_omitted_nodes() {
        let mut graph = TransitiveGraph::new();
        graph.add_edge(0, 1);
        graph.add_edge(1, 2);
        graph.add_edge(2, 3);
        graph.add_edge(3, 2);
        graph.add_node(4);
        graph.add_edge(3, 5);
        assert!(!graph.has_edge(4, 0));

        let mut restricted = graph.restrict_to(&[0, 3, 4, 5, 6].into());
        assert_eq!(restricted.nodes().collect::<Vec<_>>(), [0, 3, 4, 5, 6]);
        assert!(restricted.has_edge(0, 3));
        assert!(restricted.has_edge(0, 5));
        assert!(!restricted.has_edge(3, 0));
        assert!(!restricted.has_edge(0, 4));
        assert!(!restricted.has_edge(0, 6));

        // The restriction stays sparse.
        let restricted_graph = &restricted.graph;
        assert_eq!(
            restricted_graph.edge_weight(restricted.scc(0), restricted.scc(5)),
            None
        );

        restricted.add_edge(3, 0);
        assert!(!graph.has_edge(3, 0));
        assert_eq!(graph.nodes().count(), 6);
    }

    #[test]
    fn equivalence_ignores_redundant_edges_and_node_names() {
        let mut left = TransitiveGraph::new();
        left.add_edge(0u8, 2);
        left.add_edge(0, 1);
        left.add_edge(1, 2);
        assert!(left.graph.contains_edge(left.scc(0), left.scc(2)));

        let mut right = TransitiveGraph::new();
        right.add_edge(10u16, 11);
        right.add_edge(11, 12);

        let mut relation = Relation::new();
        relation.insert(0, 10);
        assert!(!left.equivalent_to(&right, &relation));
        relation.insert(1, 11);
        relation.insert(2, 12);
        assert!(left.equivalent_to(&right, &relation));

        right.add_edge(12, 11);
        assert!(!left.equivalent_to(&right, &relation));
    }

    #[test]
    fn equivalence_relation_must_induce_a_bijection_between_sccs() {
        let mut left = TransitiveGraph::new();
        left.add_edge(0u8, 1);
        left.add_edge(1, 0);
        left.add_edge(1, 2);

        let mut right = TransitiveGraph::new();
        right.add_edge(10u16, 11);
        right.add_edge(11, 10);
        right.add_edge(11, 12);

        let mut relation = Relation::new();
        relation.insert(0, 10);
        relation.insert(0, 11);
        relation.insert(1, 10);
        relation.insert(1, 11);
        relation.insert(2, 12);
        assert!(left.equivalent_to(&right, &relation));

        // A single SCC cannot be related to two distinct SCCs.
        relation.insert(0, 12);
        assert!(!left.equivalent_to(&right, &relation));
    }
}
