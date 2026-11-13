//! A directed graph closed under transitivity.
use std::{
    borrow::Borrow,
    cell::RefCell,
    collections::HashMap,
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

/// The information of how a node is constrained, and how is may freely move. See
/// [`TransitiveGraph::quotient`].
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Bound {
    UpperBounded,
    LowerBounded,
    FullBounded,
    #[default]
    Unbounded,
}

impl Bound {
    fn has_upper_bound(self) -> bool {
        matches!(self, Self::UpperBounded | Self::FullBounded)
    }

    fn has_lower_bound(self) -> bool {
        matches!(self, Self::LowerBounded | Self::FullBounded)
    }

    pub fn intersection(self, other: Self) -> Self {
        match (self, other) {
            (Self::UpperBounded, Self::UpperBounded) => Self::UpperBounded,
            (Self::LowerBounded, Self::LowerBounded) => Self::LowerBounded,
            (_, Bound::Unbounded) => self,
            (Bound::Unbounded, _) => other,
            _ => Bound::FullBounded,
        }
    }
    pub fn intersect_mut(&mut self, other: Self) {
        *self = self.intersection(other);
    }
}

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

/// We record in the graph edges that have been observed to be absent in a meaningful way. The
/// `merge_unobserved_edges` method then merges edges for which no constraint has been observed (even transitively).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Edge {
    ObservedAbsent,
    Present,
}

type SccGraph = DiGraphMap<SccId, Edge>;
type PositiveGraph<'a> = EdgeFiltered<&'a SccGraph, fn((SccId, SccId, &Edge)) -> bool>;

fn positive_graph(graph: &SccGraph) -> PositiveGraph<'_> {
    EdgeFiltered::from_fn(graph, |(_, _, edge)| *edge == Edge::Present)
}

/// A value that can be used as a node in a [`TransitiveGraph`].
pub trait TransitiveNode: Clone + Ord + Hash {}

impl<T: Clone + Ord + Hash> TransitiveNode for T {}

/// A directed graph closed under transitivity.
#[derive(Clone)]
pub struct TransitiveGraph<N: TransitiveNode> {
    /// DAG of SCCs. This is in a `RefCell` because we lazily remove redundant edges.
    ///
    /// On top of `Present` edges, which are the real edges, we also record in the graph edges that
    /// have been observed to be absent in a meaningful way. This does not influence the normal
    /// operation of the graph; it is only used by the `merge_unobserved_edges` method.
    graph: RefCell<SccGraph>,
    /// Map from each node to its SCC.
    node_to_scc: SeqHashMap<N, SccId>,
    /// Record the nodes in each SCC.
    sccs: SeqHashMap<SccId, SeqHashSet<N>>,
}

impl<N: TransitiveNode> TransitiveGraph<N> {
    pub fn new() -> Self {
        Self {
            graph: RefCell::new(DiGraphMap::new()),
            node_to_scc: SeqHashMap::new(),
            sccs: SeqHashMap::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.node_to_scc.is_empty()
    }

    pub fn node_count(&self) -> usize {
        self.node_to_scc.len()
    }

    pub fn has_node(&self, node: impl Borrow<N>) -> bool {
        self.scc_opt(node).is_some()
    }

    pub fn nodes(&self) -> impl Iterator<Item = N> + '_ {
        self.node_to_scc.keys().cloned()
    }

    /// Make a copy of this graph with only the subgraph between the selected nodes. Also discards
    /// absent edges.
    pub fn restrict_to(&self, nodes: &SeqHashSet<N>) -> Self {
        let mut subgraph = Self::new();
        // Register the nodes in the subgraph, keeping the same scc ids.
        let mut retained_sccs = SeqHashSet::new();
        for node in nodes {
            if let Some(scc) = self.scc_opt(node) {
                subgraph.graph.get_mut().add_node(scc);
                subgraph.node_to_scc.insert(node.clone(), scc);
                subgraph.sccs.entry(scc).or_default().insert(node.clone());
                retained_sccs.insert(scc);
            } else {
                subgraph.add_node(node.clone());
            }
        }

        // Connect reachable sccs, trying to keep the graph sparse.
        let graph = self.graph.borrow();
        let graph = positive_graph(&graph);
        for &source in &retained_sccs {
            // Explore the graph where we remove edges starting from other retained sccs, since
            // they will add their outgoing edges themselves.
            let pruned_graph = EdgeFiltered::from_fn(&graph, |(edge_source, _, _)| {
                edge_source == source || !retained_sccs.contains(&edge_source)
            });
            // Add edges to all the retained sccs thus reachable.
            for target in Dfs::new(&pruned_graph, source)
                .iter(&pruned_graph)
                .skip(1)
                .filter(|target| retained_sccs.contains(target))
            {
                subgraph
                    .graph
                    .get_mut()
                    .add_edge(source, target, Edge::Present);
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
        self.graph.get_mut().add_node(scc);
        self.sccs.insert(scc, [node.clone()].into());
        self.node_to_scc.insert(node, scc);
        true
    }

    /// Remove a node from the graph, preserving paths between other nodes. `ObservedAbsent` edges
    /// involving a removed SCC may be lost.
    ///
    /// Returns whether the graph was modified.
    pub fn forget_node(&mut self, node: N) -> bool {
        let Some(scc) = self.node_to_scc.swap_remove(&node) else {
            return false;
        };
        let nodes = self.sccs.get_mut(&scc).unwrap();
        nodes.swap_remove(&node);
        if nodes.is_empty() {
            let graph = self.graph.get_mut();
            let incoming = graph
                .edges_directed(scc, Direction::Incoming)
                .filter_map(|(source, _, edge)| (*edge == Edge::Present).then_some(source))
                .collect_vec();
            let outgoing = graph
                .edges(scc)
                .filter_map(|(_, target, edge)| (*edge == Edge::Present).then_some(target))
                .collect_vec();
            for (&predecessor, &successor) in incoming.iter().cartesian_product(&outgoing) {
                graph.add_edge(predecessor, successor, Edge::Present);
            }
            graph.remove_node(scc);
            self.sccs.swap_remove(&scc).unwrap();
        }
        true
    }

    /// Remove this node and any nodes reachable from it.
    pub fn remove_node_and_successors(&mut self, node: N) -> Vec<N> {
        let Some(root) = self.scc_opt(&node) else {
            return Vec::new();
        };

        let graph = self.graph.borrow();
        let positive = positive_graph(&graph);
        let reachable_sccs = Dfs::new(&positive, root).iter(&positive).collect_vec();
        drop(graph);

        let mut reachable_nodes = Vec::new();
        for scc in reachable_sccs {
            self.graph.get_mut().remove_node(scc);
            reachable_nodes.extend(self.sccs.swap_remove(&scc).unwrap());
        }
        for node in &reachable_nodes {
            self.node_to_scc.swap_remove(node);
        }
        reachable_nodes.sort();
        reachable_nodes
    }

    /// Whether `target` is reachable from `source`, recording an observation when it isn't.
    pub fn has_edge(&self, source: impl Borrow<N>, target: impl Borrow<N>) -> bool {
        let (source, target) = (self.scc(source), self.scc(target));
        let present = self.can_reach(source, target);
        if !present {
            self.graph
                .borrow_mut()
                .add_edge(source, target, Edge::ObservedAbsent);
        }
        present
    }

    /// Whether `target` is reachable from `source`, without observing absent edges.
    pub fn has_edge_dont_observe_absent(
        &self,
        source: impl Borrow<N>,
        target: impl Borrow<N>,
    ) -> bool {
        let (Some(source), Some(target)) = (self.scc_opt(source), self.scc_opt(target)) else {
            return false;
        };
        self.can_reach(source, target)
    }

    /// Compute which of `targets` is reachable from `source`, recording the same observations as
    /// calling [`Self::has_edge`] for each target individually would.
    pub fn reachables(
        &self,
        source: impl Borrow<N>,
        targets: impl Iterator<Item = N> + Clone,
    ) -> Vec<N> {
        let mut graph = self.graph.borrow_mut();
        let positive = positive_graph(&graph);
        let source_scc = self.scc(source);

        // Compute the targets that aren't reachable.
        let mut unreached_target_sccs: SeqHashSet<_> =
            targets.clone().map(|target| self.scc(&target)).collect();
        for scc in Dfs::new(&positive, source_scc).iter(&positive) {
            unreached_target_sccs.swap_remove(&scc);
        }

        // Collect the reachable targets.
        let reachable = targets
            .filter(|target| !unreached_target_sccs.contains(&self.scc(target)))
            .collect();
        // Observe the missing edges.
        for target_scc in unreached_target_sccs {
            graph.add_edge(source_scc, target_scc, Edge::ObservedAbsent);
        }
        reachable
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
            let graph = self.graph.borrow();
            let graph = positive_graph(&graph);
            Dfs::new(&graph, scc)
                .iter(&graph)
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

    /// Relabel the graph using the provided function. The function is assumed to be injective,
    /// else the graph will end up in an incorrect state.
    pub fn relabel<M: TransitiveNode>(&self, f: impl Fn(N) -> M) -> TransitiveGraph<M> {
        TransitiveGraph {
            graph: self.graph.clone(),
            node_to_scc: self
                .node_to_scc
                .iter()
                .map(|(node, scc)| (f(node.clone()), *scc))
                .collect(),
            sccs: self
                .sccs
                .iter()
                .map(|(scc, nodes)| (*scc, nodes.iter().cloned().map(&f).collect()))
                .collect(),
        }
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
        for (source, target, edge) in other.graph.borrow().all_edges() {
            let source = other.representative(source);
            let target = other.representative(target);
            let (source, target) = (self.scc(&source), self.scc(&target));
            match edge {
                Edge::Present => {
                    self.add_scc_edge(source, target);
                }
                Edge::ObservedAbsent => {
                    let graph = self.graph.get_mut();
                    // Positive edges, including equality, take precedence.
                    if source != target && !graph.contains_edge(source, target) {
                        graph.add_edge(source, target, Edge::ObservedAbsent);
                    }
                }
            }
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
        let positive = self
            .graph
            .borrow()
            .all_edges()
            .filter_map(|(source, target, edge)| {
                (*edge == Edge::Present).then_some((source, target))
            })
            .collect();
        let reduced = transitive_skeleton(positive);
        edges.extend(reduced.all_edges().map(|(source, target, ())| {
            let source = self.sccs[&source].first().unwrap().clone();
            let target = self.sccs[&target].first().unwrap().clone();
            (source, target)
        }));
        edges.sort();
        edges
    }

    /// Computes whether this graph is a subset of `other`. If not, return an edge in `self` that
    /// isn't in `other`.
    pub fn subset_of(&self, other: &Self) -> Result<(), (N, N)> {
        for (a, b) in self.edges_skeleton() {
            if !other.has_edge_dont_observe_absent(&a, &b) {
                return Err((a, b));
            }
        }
        Ok(())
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
        let left_is_subset = self
            .graph
            .borrow()
            .all_edges()
            .filter(|(_, _, edge)| **edge == Edge::Present)
            .all(|(source, target, _)| {
                other.can_reach(bijection.ltor(source), bijection.ltor(target))
            });
        let right_is_subset = other
            .graph
            .borrow()
            .all_edges()
            .filter(|(_, _, edge)| **edge == Edge::Present)
            .all(|(source, target, _)| {
                self.can_reach(bijection.rtol(source), bijection.rtol(target))
            });
        left_is_subset && right_is_subset
    }

    /// Simplify the graph when nodes are partially unconstrained.
    ///
    /// For this function, we understand the graph as representing a partial order.
    /// `constraints` qualifies for each node in which directions it is constrained,
    /// which conversely means it may freely move in directions where it is not.
    /// This function then identifies nodes that are identically-constrained.
    ///
    /// For example, a lower-bounded node may freely increase, hence it it fully determined by all
    /// the upper-bounded nodes above it. We can therefore identify two lower-bounded nodes that
    /// have the same set of dominating upper-bounded nodes, and vice-versa.
    pub fn quotient(&mut self, constraints: &HashMap<N, Bound>) {
        // By the nature of sccs, node bounds naturally map onto sccs. We compute that mapping. We
        // index it by representative nodes, because scc ids can be invalidated by `merge_sccs`.
        let mut scc_bounds: SeqHashMap<N, Bound> = SeqHashMap::new();
        for (&scc, nodes) in &self.sccs {
            let scc_bound = scc_bounds.entry(self.representative(scc)).or_default();
            for &bound in nodes.iter().filter_map(|n| constraints.get(n)) {
                scc_bound.intersect_mut(bound);
            }
        }

        // Merge sccs that have the same contraining set.
        let graph = self.graph.borrow();
        let positive = positive_graph(&graph);
        let rev_graph = petgraph::visit::Reversed(&positive);
        let mut groups: SeqHashMap<(Bound, Vec<SccId>), Vec<N>> = Default::default();
        for (representative, &bound) in &scc_bounds {
            let scc = self.scc(representative);
            let constraining_set: Vec<SccId> = match bound {
                Bound::FullBounded | Bound::Unbounded => continue,
                Bound::LowerBounded => Dfs::new(&positive, scc)
                    .iter(&positive)
                    .filter(|scc| scc_bounds[&self.representative(*scc)].has_upper_bound())
                    .sorted()
                    .collect_vec(),
                Bound::UpperBounded => Dfs::new(&rev_graph, scc)
                    .iter(&rev_graph)
                    .filter(|scc| scc_bounds[&self.representative(*scc)].has_lower_bound())
                    .sorted()
                    .collect_vec(),
            };
            groups
                .entry((bound, constraining_set))
                .or_default()
                .push(self.representative(scc));
        }
        drop(graph);
        for (_, to_merge) in groups {
            let to_merge = to_merge.into_iter().map(|n| self.scc(&n)).collect_vec();
            self.merge_sccs(to_merge);
        }

        // If an scc now has a singleton constraining set, we can merge it with its constraining set.
        // The above merges only occur between sccs with identical constraints, so `scc_bounds` is
        // still valid.
        let graph = self.graph.borrow();
        let positive = positive_graph(&graph);
        let rev_graph = petgraph::visit::Reversed(&positive);
        let mut new_edges = Vec::new();
        for &scc in self.sccs.keys() {
            let bound = scc_bounds[&self.representative(scc)];
            match bound {
                Bound::FullBounded | Bound::Unbounded => continue,
                Bound::LowerBounded => {
                    if let Ok(n) = Dfs::new(&positive, scc)
                        .iter(&positive)
                        .filter(|scc| scc_bounds[&self.representative(*scc)].has_upper_bound())
                        .exactly_one()
                    {
                        new_edges.push((self.representative(n), self.representative(scc)));
                    }
                }
                Bound::UpperBounded => {
                    if let Ok(n) = Dfs::new(&rev_graph, scc)
                        .iter(&rev_graph)
                        .filter(|scc| scc_bounds[&self.representative(*scc)].has_lower_bound())
                        .exactly_one()
                    {
                        new_edges.push((self.representative(scc), self.representative(n)));
                    }
                }
            }
        }
        drop(graph);
        for (a, b) in new_edges {
            self.add_edge(a, b);
        }
    }

    /// Whenever there's an edge that hasn't been observed to be absent (even transitively), we
    /// contract that edge.
    pub fn merge_unobserved_edges(&mut self) {
        let absents = self
            .graph
            .borrow()
            .all_edges()
            .filter(|&(_, _, edge)| *edge == Edge::ObservedAbsent)
            .map(|(a, b, _)| (a, b))
            .collect_vec();
        for (a, b) in absents {
            // Remove edges that got invalidated since we added them.
            if self.can_reach(a, b) {
                self.graph.get_mut().remove_edge(a, b);
            }
        }

        // Note: we use representatives here because adding edges can invalidate scc ids.
        let present_edges = self
            .graph
            .borrow()
            .all_edges()
            .filter(|(_, _, edge)| **edge == Edge::Present)
            .map(|(a, b, _)| (self.representative(a), self.representative(b)))
            .collect_vec();
        for (b, a) in present_edges {
            let (source, target) = (self.scc(&a), self.scc(&b));
            let graph = self.graph.borrow();
            if source == target || graph.edge_weight(source, target) == Some(&Edge::ObservedAbsent)
            {
                continue;
            }

            // Adding a -> b contradicts x !-> y exactly when x ->* a and b ->* y.
            // Follow predecessors of a, then one absent edge, and check whether b reaches
            // any of those targets.
            let positive = positive_graph(&graph);
            let reversed = petgraph::visit::Reversed(&positive);
            let forbidden_targets: SeqHashSet<_> = Dfs::new(&reversed, source)
                .iter(&reversed)
                .flat_map(|predecessor| graph.edges(predecessor))
                .filter(|&(_, _, edge)| *edge == Edge::ObservedAbsent)
                .map(|(_, next, _)| next)
                .collect();
            if !forbidden_targets.is_empty()
                && Dfs::new(&positive, target)
                    .iter(&positive)
                    .any(|successor| forbidden_targets.contains(&successor))
            {
                continue;
            }
            drop(graph);
            self.add_scc_edge(source, target);
        }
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
        let graph = self.graph.borrow();
        if source == target || graph.edge_weight(source, target) == Some(&Edge::Present) {
            return true;
        }
        // Early exit if the node has no incoming edges.
        let target_has_incoming_edge = graph
            .edges_directed(target, Direction::Incoming)
            .any(|(_, _, edge)| *edge == Edge::Present);
        target_has_incoming_edge
            && has_path_connecting(&positive_graph(&graph), source, target, None)
    }

    fn add_scc_edge(&mut self, source: SccId, target: SccId) -> bool {
        if self.can_reach(source, target) {
            return false;
        } else if self.can_reach(target, source) {
            self.merge_sccs([target, source]);
        } else {
            self.graph.get_mut().add_edge(source, target, Edge::Present);
        }
        true
    }

    /// Merge a set of SCCs into one.
    fn merge_sccs(&mut self, to_merge: impl IntoIterator<Item = SccId>) -> SccId {
        let mut to_merge: SeqHashSet<_> = to_merge.into_iter().collect();
        match to_merge.len() {
            0 => {
                let scc = SccId::fresh();
                self.graph.get_mut().add_node(scc);
                self.sccs.entry(scc).or_default();
                return scc;
            }
            1 => return to_merge[0],
            _ => {}
        }
        let graph = self.graph.get_mut();

        // Add any scc that's between two of the merged sccs to the set, as they need to be merged
        // too to avoid cycles.
        let forward = positive_graph(graph);
        let backward = Reversed(&forward);
        let mut forward_dfs = Dfs::empty(&forward);
        let mut backward_dfs = Dfs::empty(&backward);
        forward_dfs.stack.extend(to_merge.iter().copied());
        backward_dfs.stack.extend(to_merge.iter().copied());
        let descendants: SeqHashSet<_> = forward_dfs.iter(&forward).collect();
        let ancestors: SeqHashSet<_> = backward_dfs.iter(&backward).collect();
        to_merge.extend(descendants.intersection(&ancestors).copied());

        let merged_scc = SccId::fresh();
        graph.add_node(merged_scc);

        let mut incoming: SeqHashMap<SccId, Edge> = SeqHashMap::new();
        let mut outgoing: SeqHashMap<SccId, Edge> = SeqHashMap::new();
        for &scc in &to_merge {
            for (direction, neighbors) in [
                (Direction::Incoming, &mut incoming),
                (Direction::Outgoing, &mut outgoing),
            ] {
                for (source, target, &edge) in graph.edges_directed(scc, direction) {
                    let neighbor = if direction == Direction::Incoming {
                        source
                    } else {
                        target
                    };
                    if !to_merge.contains(&neighbor) {
                        neighbors
                            .entry(neighbor)
                            .and_modify(|old| *old = (*old).max(edge))
                            .or_insert(edge);
                    }
                }
            }
        }
        for (scc, edge) in incoming {
            graph.add_edge(scc, merged_scc, edge);
        }
        for (scc, edge) in outgoing {
            graph.add_edge(merged_scc, scc, edge);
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
    use std::collections::HashMap;

    use super::{Bound, Edge, Relation, TransitiveGraph};
    use crate::ast::SeqHashSet;

    #[test]
    fn edge_queries_observe_absences_unless_opted_out() {
        let mut graph = TransitiveGraph::new();
        graph.add_edge(0, 1);
        let mut observed = graph.clone();
        assert!(!observed.has_edge(1, 0));
        observed.merge_unobserved_edges();
        assert_eq!(observed.sccs().len(), 2);

        assert!(!graph.has_edge_dont_observe_absent(1, 0));
        graph.restrict_to(&[0, 1].into());
        let mut reverse = TransitiveGraph::new();
        reverse.add_edge(1, 0);
        assert_eq!(reverse.subset_of(&graph), Err((1, 0)));
        graph.merge_unobserved_edges();
        assert_eq!(graph.sccs().len(), 1);
    }

    #[test]
    fn reachable_targets_observe_each_query() {
        let mut graph = TransitiveGraph::new();
        graph.add_edge(0, 1);
        graph.add_edge(1, 2);
        graph.add_edge(2, 1);
        graph.add_node(3);
        graph.add_node(4);

        assert_eq!(graph.reachables(0, [0, 2, 3].iter().copied()), [0, 2]);
        let inner = graph.graph.borrow();
        assert_eq!(
            inner.edge_weight(graph.scc(0), graph.scc(3)),
            Some(&Edge::ObservedAbsent)
        );
        assert_eq!(inner.edge_weight(graph.scc(0), graph.scc(4)), None);
    }

    #[test]
    fn saturation_checks_absences_through_positive_paths() {
        let mut graph = TransitiveGraph::new();
        // Reversing 2 -> 1 would create 0 -> 1 -> 2 -> 3 -> 4.
        for (a, b) in [(2, 1), (0, 1), (2, 3), (3, 4)] {
            graph.add_edge(a, b);
        }
        assert!(!graph.has_edge(0, 4));

        graph.merge_unobserved_edges();

        assert!(!graph.has_edge_dont_observe_absent(0, 4));
        assert_eq!(graph.scc(0), graph.scc(1));
        assert_eq!(graph.scc(2), graph.scc(4));
        assert_eq!(graph.sccs().len(), 2);
    }

    #[test]
    fn saturation_checks_choices_against_previous_merges() {
        let mut graph = TransitiveGraph::new();
        graph.add_edge(0, 1);
        graph.add_edge(1, 2);
        assert!(!graph.has_edge(2, 0));

        // Either reversal is allowed alone, but together they would create 2 -> 0.
        graph.merge_unobserved_edges();

        assert!(!graph.has_edge_dont_observe_absent(2, 0));
        assert_eq!(graph.sccs().len(), 2);
    }

    #[test]
    fn saturation_ignores_absences_invalidated_by_inference() {
        let mut graph = TransitiveGraph::new();
        graph.add_node(0);
        graph.add_node(2);
        assert!(!graph.has_edge(0, 2));
        graph.add_edge(0, 1);
        graph.add_edge(1, 2);

        graph.merge_unobserved_edges();

        assert_eq!(graph.sccs().len(), 1);
    }

    #[test]
    fn quotient_preserves_relations_from_lower_to_upper_bounds() {
        // All directed graphs and bound assignments on three nodes, including cycles.
        let bounds = [
            Bound::Unbounded,
            Bound::LowerBounded,
            Bound::UpperBounded,
            Bound::FullBounded,
        ];
        for edges in 0..64 {
            let mut graph = TransitiveGraph::new();
            for node in 0..3 {
                graph.add_node(node);
            }
            let mut bit = 0;
            for source in 0..3 {
                for target in 0..3 {
                    if source != target {
                        if edges & (1 << bit) != 0 {
                            graph.add_edge(source, target);
                        }
                        bit += 1;
                    }
                }
            }
            let mut relations = Vec::new();
            for source in 0..3 {
                for target in 0..3 {
                    // Observe every absence, including ones the quotient is free to override.
                    relations.push((source, target, graph.has_edge(source, target)));
                }
            }
            for assignment in 0..64 {
                let constraints = (0..3)
                    .map(|node| (node, bounds[(assignment >> (2 * node)) & 3]))
                    .collect::<HashMap<_, _>>();
                let mut quotient = graph.clone();
                quotient.quotient(&constraints);
                for &(source, target, present) in &relations {
                    if constraints[&source].has_lower_bound()
                        && constraints[&target].has_upper_bound()
                    {
                        assert_eq!(
                            quotient.has_edge_dont_observe_absent(source, target),
                            present,
                            "edges={edges}, bounds={assignment}, relation={source}->{target}"
                        );
                    }
                }
            }
        }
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
        assert_eq!(graph.graph.borrow().node_count(), 4);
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
        assert!(!graph.graph.borrow().contains_edge(zero, two));
        assert!(!graph.graph.borrow().contains_edge(one, three));

        assert!(graph.has_edge(0, 3));

        assert!(!graph.graph.borrow().contains_edge(zero, two));
        assert!(!graph.graph.borrow().contains_edge(zero, three));
        assert!(!graph.graph.borrow().contains_edge(one, three));
        assert_eq!(graph.graph.borrow().edge_count(), 3);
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
                assert_eq!(graph.has_edge_dont_observe_absent(i, j), i <= j);
            }
        }
        assert_eq!(graph.graph.borrow().edge_count(), 127);
    }

    #[test]
    fn stale_absences_are_removed_without_caching_shortcuts() {
        let mut graph = TransitiveGraph::new();
        graph.add_node(0);
        graph.add_node(2);
        assert!(!graph.has_edge(0, 2));
        graph.add_edge(0, 1);
        graph.add_edge(1, 2);
        // Prevent contraction so we can check the individual edges afterwards.
        assert!(!graph.has_edge(1, 0));
        assert!(!graph.has_edge(2, 1));

        graph.merge_unobserved_edges();

        assert!(graph.has_edge(0, 2));
        assert_eq!(graph.sccs().len(), 3);
        assert!(
            !graph
                .graph
                .borrow()
                .contains_edge(graph.scc(0), graph.scc(2))
        );
    }

    #[test]
    fn quotient_absorbs_paths_between_identified_nodes() {
        let mut graph = TransitiveGraph::new();
        graph.add_edge(0, 1);
        graph.add_edge(1, 2);
        graph.quotient(&HashMap::from([
            (0, Bound::LowerBounded),
            (2, Bound::LowerBounded),
        ]));
        assert_eq!(graph.scc(0), graph.scc(1));
        assert_eq!(graph.scc(1), graph.scc(2));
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
        assert_eq!(graph.graph.borrow().node_count(), 1);
    }

    #[test]
    fn removing_a_node_removes_its_successors() {
        let mut graph = TransitiveGraph::new();
        graph.add_edge(0, 1);
        graph.add_edge(1, 2);
        graph.add_edge(1, 3);
        graph.add_edge(3, 1);
        graph.add_edge(4, 1);

        assert_eq!(graph.remove_node_and_successors(1), [1, 2, 3]);
        assert_eq!(graph.nodes().collect::<Vec<_>>(), [0, 4]);
        assert_eq!(graph.edges_skeleton(), []);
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
        assert!(left.has_edge_dont_observe_absent(0, 4));
        assert!(!left.has_edge_dont_observe_absent(4, 0));
    }

    #[test]
    fn union_preserves_positive_edges_over_absence_observations() {
        let mut present = TransitiveGraph::new();
        present.add_edge(0, 1);
        let mut absent = TransitiveGraph::new();
        absent.add_node(0);
        absent.add_node(1);
        assert!(!absent.has_edge(0, 1));
        assert!(!absent.has_edge(1, 0));

        for (mut left, right) in [(present.clone(), absent.clone()), (absent, present)] {
            left.merge(&right);
            assert!(left.has_edge_dont_observe_absent(0, 1));
            // Preserve the still-valid observation in the opposite direction.
            left.merge_unobserved_edges();
            assert!(!left.has_edge_dont_observe_absent(1, 0));
        }
    }

    #[test]
    fn quotient_equates_upper_bounded_nodes_with_the_same_constraints() {
        let mut graph = TransitiveGraph::new();
        graph.add_edge(0, 1);
        graph.add_edge(0, 2);
        let constraints = HashMap::from([
            (0, Bound::LowerBounded),
            (1, Bound::UpperBounded),
            (2, Bound::UpperBounded),
        ]);

        graph.quotient(&constraints);

        assert_eq!(graph.scc(1), graph.scc(2));
    }

    #[test]
    fn quotient_equates_lower_bounded_nodes_with_the_same_constraints() {
        let mut graph = TransitiveGraph::new();
        graph.add_edge(1, 0);
        graph.add_edge(2, 0);
        let constraints = HashMap::from([
            (0, Bound::UpperBounded),
            (1, Bound::LowerBounded),
            (2, Bound::LowerBounded),
        ]);

        graph.quotient(&constraints);

        assert_eq!(graph.scc(1), graph.scc(2));
    }

    #[test]
    fn quotient_combines_bounds_within_an_scc() {
        let mut graph = TransitiveGraph::new();
        graph.add_edge(0, 1);
        graph.add_edge(1, 0);
        graph.add_edge(0, 2);
        graph.add_node(3);
        graph.add_edge(4, 0);
        graph.add_node(5);
        let constraints = HashMap::from([
            (0, Bound::UpperBounded),
            (1, Bound::LowerBounded),
            (2, Bound::UpperBounded),
            (3, Bound::UpperBounded),
            (4, Bound::LowerBounded),
            (5, Bound::LowerBounded),
        ]);

        graph.quotient(&constraints);

        assert_ne!(graph.scc(2), graph.scc(3));
        assert_ne!(graph.scc(4), graph.scc(5));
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

        // The restriction stays sparse and drops observations of absent edges.
        let restricted_graph = restricted.graph.borrow();
        assert_eq!(
            restricted_graph.edge_weight(restricted.scc(0), restricted.scc(5)),
            None
        );
        assert_eq!(
            restricted_graph.edge_weight(restricted.scc(4), restricted.scc(0)),
            None
        );
        drop(restricted_graph);

        restricted.add_edge(3, 0);
        assert!(!graph.has_edge(3, 0));
        assert_eq!(graph.node_count(), 6);
    }

    #[test]
    fn equivalence_ignores_redundant_edges_and_node_names() {
        let mut left = TransitiveGraph::new();
        left.add_edge(0u8, 2);
        left.add_edge(0, 1);
        left.add_edge(1, 2);
        assert!(left.graph.borrow().contains_edge(left.scc(0), left.scc(2)));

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
