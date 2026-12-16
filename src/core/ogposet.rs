//! Oriented graded posets (ogposets): the combinatorial shapes underlying diagrams.
//!
//! An [`Ogposet`] records cells at each dimension together with their signed
//! face and coface adjacency.  The module provides the key operations used to
//! build new ogposets from old ones:
//!
//! - [`boundary`] — extract the sub-ogposet on the sign-side k-boundary
//! - [`boundary_traverse`] — normalised boundary
//! - [`normalisation`] — canonical cell ordering
//! - [`find_isomorphism`] — decide shape isomorphism via canonical forms
//! - [`traverse`] — input-first traversal

use std::sync::Arc;
use crate::aux::Error;
use crate::aux::bitset::BitSet;
use super::embeddings::{Embedding, NO_PREIMAGE};
use crate::aux::intset::{self, IntSet};

fn set_map(f: impl Fn(usize) -> usize, s: &IntSet) -> IntSet {
    intset::collect_sorted(s.iter().map(|&x| f(x)))
}

fn set_filter_map(f: impl Fn(usize) -> Option<usize>, s: &IntSet) -> IntSet {
    intset::collect_sorted(s.iter().filter_map(|&x| f(x)))
}

// ---- Sign ----

/// Face sign in an oriented graded poset.
///
/// Every face relation carries a sign indicating whether it is an input (`Input`,
/// written δ⁻) or output (`Output`, written δ⁺) face.  `Both` is a convenience
/// variant meaning "either sign".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Sign {
    Input,
    Output,
    Both,
}

// ---- Ogposet ----

/// An oriented graded poset (ogposet): the combinatorial shape of a diagram.
///
/// Cells are indexed per dimension, 0..=`dim`.  For a cell `p` at dimension `d`:
/// - `faces_in[d][p]`    — input (δ⁻) faces at dimension d-1
/// - `faces_out[d][p]`   — output (δ⁺) faces at dimension d-1
/// - `cofaces_in[d][p]`  — cells at dimension d+1 that have `p` as an input face
/// - `cofaces_out[d][p]` — cells at dimension d+1 that have `p` as an output face
///
/// `dim = -1` denotes the empty ogposet. A set `normal` flag certifies the
/// ordering obtained by traversing from the ogposet's own input extrema.
#[derive(Debug, Clone)]
pub struct Ogposet {
    pub(super) dim: isize,
    pub(super) faces_in:    Vec<Vec<IntSet>>,
    pub(super) faces_out:   Vec<Vec<IntSet>>,
    pub(super) cofaces_in:  Vec<Vec<IntSet>>,
    pub(super) cofaces_out: Vec<Vec<IntSet>>,
    pub(super) normal: bool,
}

impl Ogposet {
    pub(super) fn make(
        dim: isize,
        faces_in:   Vec<Vec<IntSet>>,
        faces_out:  Vec<Vec<IntSet>>,
        cofaces_in: Vec<Vec<IntSet>>,
        cofaces_out: Vec<Vec<IntSet>>,
    ) -> Self {
        let shape = Self { dim, faces_in, faces_out, cofaces_in, cofaces_out, normal: false };
        debug_assert!(shape.structure_is_well_formed(), "constructed a malformed ogposet");
        shape
    }

    /// Construct an ogposet from sorted signed face tables, deriving its cofaces.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn from_faces(faces_in: Vec<Vec<IntSet>>, faces_out: Vec<Vec<IntSet>>) -> Self {
        assert_eq!(faces_in.len(), faces_out.len());
        assert!(faces_in.iter().zip(&faces_out).all(|(input, output)| input.len() == output.len()));

        let mut cofaces_in: Vec<Vec<IntSet>> = faces_in.iter().map(|row| vec![vec![]; row.len()]).collect();
        let mut cofaces_out = cofaces_in.clone();
        for (faces, cofaces) in [(&faces_in, &mut cofaces_in), (&faces_out, &mut cofaces_out)] {
            for (dim, level) in faces.iter().enumerate().skip(1) {
                for (cell, row) in level.iter().enumerate() {
                    for &face in row {
                        cofaces[dim - 1][face].push(cell);
                    }
                }
            }
        }

        Self::make(faces_in.len() as isize - 1, faces_in, faces_out, cofaces_in, cofaces_out)
    }

    /// Check the incidence tables and verify the canonical order when marked normal.
    pub(super) fn well_formed(&self) -> bool {
        if !self.structure_is_well_formed() {
            return false;
        }
        if !self.normal || self.dim < 0 {
            return true;
        }

        // Traverse directly to bypass the cached normal flag.
        let shape = Arc::new(self.clone());
        traverse(&shape, build_stack_extremal(Sign::Input, self), false)
            .is_ok_and(|(normal, _)| Self::equal(self, &normal))
    }

    /// Check the ranks and signed incidences independently of traversal.
    fn structure_is_well_formed(&self) -> bool {
        if self.dim < -1 {
            return false;
        }
        let levels = usize::try_from(self.dim).map_or(0, |dim| dim + 1);
        let tables = [&self.faces_in, &self.faces_out, &self.cofaces_in, &self.cofaces_out];
        if tables.iter().any(|table| table.len() != levels) {
            return false;
        }
        if levels == 0 {
            return true;
        }
        if self.faces_in[levels - 1].is_empty() {
            return false;
        }

        for dim in 0..levels {
            let size = self.faces_in[dim].len();
            if tables.iter().any(|table| table[dim].len() != size) {
                return false;
            }
            for cell in 0..size {
                let [input, output, input_cofaces, output_cofaces] =
                    tables.map(|table| &table[dim][cell]);
                if [input, output, input_cofaces, output_cofaces]
                    .iter().any(|row| row.windows(2).any(|pair| pair[0] >= pair[1]))
                    || !intset::is_disjoint(input, output)
                    || !intset::is_disjoint(input_cofaces, output_cofaces)
                    || (input.is_empty() && output.is_empty()) != (dim == 0)
                    || (dim + 1 == levels && (!input_cofaces.is_empty() || !output_cofaces.is_empty()))
                {
                    return false;
                }
            }
        }

        // Check both directions of incidence between adjacent ranks, including index bounds.
        for (faces, cofaces) in [(&self.faces_in, &self.cofaces_in), (&self.faces_out, &self.cofaces_out)] {
            for dim in 1..levels {
                let upper = &faces[dim];
                let lower = &cofaces[dim - 1];
                if !incidences_reverse(upper, lower) || !incidences_reverse(lower, upper) {
                    return false;
                }
            }
        }
        true
    }

    /// The empty ogposet (dim = -1, no cells at any dimension).
    pub fn empty() -> Self {
        Self {
            dim: -1,
            faces_in:   vec![],
            faces_out:  vec![],
            cofaces_in: vec![],
            cofaces_out: vec![],
            normal: true,
        }
    }

    /// A single point (dim = 0, one 0-cell with no faces or cofaces).
    pub fn point() -> Self {
        Self {
            dim: 0,
            faces_in:   vec![vec![vec![]]],
            faces_out:  vec![vec![vec![]]],
            cofaces_in: vec![vec![vec![]]],
            cofaces_out: vec![vec![vec![]]],
            normal: true,
        }
    }

    pub fn is_normal(&self) -> bool { self.normal }

    /// Number of cells at each dimension, as a `Vec` of length `dim+1` (empty for dim < 0).
    pub fn sizes(&self) -> Vec<usize> {
        if self.dim < 0 { return vec![]; }
        (0..=(self.dim as usize)).map(|d| self.faces_in[d].len()).collect()
    }

    pub(crate) fn faces_of(&self, sign: Sign, dim: usize, pos: usize) -> IntSet {
        match sign {
            Sign::Input  => self.faces_in[dim][pos].clone(),
            Sign::Output => self.faces_out[dim][pos].clone(),
            Sign::Both   => intset::union(&self.faces_in[dim][pos], &self.faces_out[dim][pos]),
        }
    }

    pub(crate) fn cofaces_of(&self, sign: Sign, dim: usize, pos: usize) -> IntSet {
        match sign {
            Sign::Input  => self.cofaces_in[dim][pos].clone(),
            Sign::Output => self.cofaces_out[dim][pos].clone(),
            Sign::Both   => intset::union(&self.cofaces_in[dim][pos], &self.cofaces_out[dim][pos]),
        }
    }

    /// Structural equality: two ogposets are equal iff their face tables coincide.
    pub fn equal(a: &Ogposet, b: &Ogposet) -> bool {
        a.faces_in == b.faces_in && a.faces_out == b.faces_out
    }

    /// Cells at dimension `k` that are extremal in the given direction:
    /// - `Input` extremal: no output cofaces (input boundary of the diagram)
    /// - `Output` extremal: no input cofaces (output boundary)
    pub(super) fn extremal(&self, sign: Sign, k: usize) -> IntSet {
        if self.dim < 0 || k > self.dim as usize {
            return vec![];
        }
        let n = self.faces_in[k].len();
        (0..n).filter(|&i| self.is_extremal(sign, k, i, |cells| cells.is_empty())).collect()
    }

    fn is_extremal(
        &self, sign: Sign, k: usize, pos: usize, no_cofaces: impl Fn(&[usize]) -> bool,
    ) -> bool {
        match sign {
            Sign::Input => no_cofaces(&self.cofaces_out[k][pos]),
            Sign::Output => no_cofaces(&self.cofaces_in[k][pos]),
            Sign::Both => no_cofaces(&self.cofaces_in[k][pos]) || no_cofaces(&self.cofaces_out[k][pos]),
        }
    }

    /// Cells at dimension `k` that have no cofaces in either direction.
    pub(super) fn maximal(&self, k: usize) -> IntSet {
        if self.dim < 0 || k > self.dim as usize {
            return vec![];
        }
        let n = self.faces_in[k].len();
        (0..n).filter(|&i| self.is_maximal(k, i)).collect()
    }

    fn is_maximal(&self, dim: usize, cell: usize) -> bool {
        self.cofaces_in[dim][cell].is_empty() && self.cofaces_out[dim][cell].is_empty()
    }

    /// The smallest k >= -1 such that the ogposet has at most 1 maximal
    /// element of dimension > k+1.
    ///
    /// For molecules this is -1 exactly for atoms, and n-1 when there are
    /// multiple top-dimensional cells in dimension n.
    pub(crate) fn layering_dimension(&self) -> isize {
        if self.dim < 0 { return -1; }
        let d = self.dim as usize;
        for k in -1..=(d as isize - 1) {
            let min_dim = (k + 2) as usize; // dimensions strictly > k+1
            let count: usize = (min_dim..=d)
                .map(|dim| self.maximal(dim).len())
                .sum();
            if count <= 1 {
                return k;
            }
        }
        // k = d-1 always works: no elements at dim > d.
        (d as isize) - 1
    }

    /// True if every cell below the top dimension has at least one coface.
    pub(super) fn is_pure(&self) -> bool {
        if self.dim <= 0 { return true; }
        let n = self.dim as usize;
        (0..n).all(|k| self.maximal(k).is_empty())
    }

    /// Check that taking a lower signed boundary of either higher boundary
    /// gives the same subset as taking it directly in this ogposet.
    /// Assumes valid incidence tables.
    #[cfg(test)]
    pub(super) fn is_globular(self: &Arc<Self>) -> bool {
        if self.dim < 2 {
            return true;
        }

        let signs = [Sign::Input, Sign::Output];
        let boundaries: Vec<_> = (0..self.dim as usize)
            .map(|k| signs.map(|sign| boundary(sign, k, self).1))
            .collect();

        for (n, higher_boundaries) in boundaries.iter().enumerate().skip(1) {
            for higher in higher_boundaries {
                for (k, lower_boundaries) in boundaries[..n].iter().enumerate() {
                    for (sign, direct) in signs.into_iter().zip(lower_boundaries) {
                        let (_, nested) = boundary(sign, k, &higher.dom);
                        let composite = nested.then(higher);
                        // Compare membership in the original ogposet by rank and cell index.
                        let nested_image = composite.inv.iter().flatten().map(|&i| i != NO_PREIMAGE);
                        let direct_image = direct.inv.iter().flatten().map(|&i| i != NO_PREIMAGE);
                        if nested_image.ne(direct_image) {
                            return false;
                        }
                    }
                }
            }
        }
        true
    }

    /// Test roundness of a molecule, assuming globularity. At each dimension
    /// below the top, the input and output interiors must be disjoint.
    pub fn is_round(&self) -> bool {
        if self.dim <= 0 { return true; }
        if !self.is_pure() { return false; }
        let n = self.dim as usize;
        if self.faces_in[n].len() == 1 { return true; }
        let mut accum_in:  Vec<IntSet> = vec![vec![]; n];
        let mut accum_out: Vec<IntSet> = vec![vec![]; n];

        for j in 0..n {
            let layer_in  = self.build_layer(j, Sign::Input,  &accum_in, &accum_out);
            let layer_out = self.build_layer(j, Sign::Output, &accum_in, &accum_out);

            for i in 0..=j {
                if !intset::is_disjoint(&layer_in[i], &layer_out[i]) {
                    return false;
                }
            }
            for i in 0..=j {
                accum_in[i]  = intset::union(&accum_in[i],  &layer_in[i]);
                accum_out[i] = intset::union(&accum_out[i], &layer_out[i]);
            }
        }
        true
    }

    fn build_layer(
        &self, j: usize, sign: Sign,
        accum_in: &[IntSet], accum_out: &[IntSet],
    ) -> Vec<IntSet> {
        let mut layer: Vec<IntSet> = vec![vec![]; j + 1];
        layer[j] = self.extremal(sign, j);
        for i in (0..j).rev() {
            let upper: Vec<usize> = layer[i + 1].clone();
            layer[i] = intset::collect_sorted(
                upper.iter().flat_map(|&p| self.faces_of(Sign::Both, i + 1, p))
            );
            let prev = intset::union(&accum_in[i], &accum_out[i]);
            layer[i] = intset::difference(&layer[i], &prev);
        }
        layer
    }
}

fn incidences_reverse(rows: &[IntSet], reverse: &[IntSet]) -> bool {
    rows.iter().enumerate().all(|(cell, row)| {
        row.iter().all(|&other| {
            reverse.get(other).is_some_and(|back| back.binary_search(&cell).is_ok())
        })
    })
}

// ---- Operations ----

/// Remap a face/coface adjacency table onto a subset of cells given by an embedding.
///
/// `forward[d][i]` is the old index of new cell `i` at dimension `d`.
/// `inv_dom[d][old]` maps an old index to its new index, or [`NO_PREIMAGE`].
/// `shift = -1` remaps faces (neighbours at dimension d-1); `shift = +1` remaps
/// cofaces (neighbours at dimension d+1).  With shift -1 every neighbour is
/// guaranteed to have a preimage; with shift +1 neighbours outside the subset
/// are silently dropped.
fn remap_adjacency(
    levels:   usize,
    forward:  &[Vec<usize>],
    inv_dom:  &[Vec<usize>],
    shift:    isize,
    adj:      &[Vec<IntSet>],
) -> Vec<Vec<IntSet>> {
    (0..levels).map(|j| {
        let nj = forward[j].len();
        let boundary = (shift == -1 && j == 0) || (shift == 1 && j + 1 == levels);
        if boundary {
            vec![vec![]; nj]
        } else {
            (0..nj).map(|i| {
                let old = forward[j][i];
                let target_dim = (j as isize + shift) as usize;
                if shift == -1 {
                    set_map(|x| inv_dom[target_dim][x], &adj[j][old])
                } else {
                    set_filter_map(|x| {
                        let y = inv_dom[target_dim][x];
                        (y != NO_PREIMAGE).then_some(y)
                    }, &adj[j][old])
                }
            }).collect()
        }
    }).collect()
}

/// Extract the sub-ogposet on the sign-side boundary of `g` up to dimension `k`.
///
/// Returns the boundary sub-ogposet together with its embedding into `g`.
/// The boundary may have dimension less than `k` or be empty.
/// If `k >= g.dim` the result is `g` itself with an identity embedding.
pub(super) fn boundary(sign: Sign, k: usize, g: &Arc<Ogposet>) -> (Arc<Ogposet>, Embedding) {
    if g.dim < 0 || k >= g.dim as usize {
        return (Arc::clone(g), Embedding::id(Arc::clone(g)));
    }

    let dims_b = k + 1;
    let sizes_g = g.sizes();
    let mut forward:  Vec<Vec<usize>> = vec![vec![]; dims_b];
    let mut inv_dom:  Vec<Vec<usize>> = (0..dims_b).map(|d| vec![NO_PREIMAGE; sizes_g[d]]).collect();
    let mut next_idx: Vec<usize>      = vec![0; dims_b];

    let insert_f = |j: usize, old: usize,
                        forward: &mut Vec<Vec<usize>>,
                        inv_dom: &mut Vec<Vec<usize>>,
                        next_idx: &mut Vec<usize>| {
        let i = next_idx[j];
        inv_dom[j][old] = i;
        forward[j].push(old);
        next_idx[j] += 1;
    };

    for i in g.extremal(sign, k) {
        insert_f(k, i, &mut forward, &mut inv_dom, &mut next_idx);
    }

    for j in (0..k).rev() {
        let parents: Vec<usize> = forward[j + 1].clone();
        for parent_old in parents {
            let faces = g.faces_of(Sign::Both, j + 1, parent_old);
            for f in faces {
                if inv_dom[j][f] == NO_PREIMAGE {
                    insert_f(j, f, &mut forward, &mut inv_dom, &mut next_idx);
                }
            }
        }
        let maximal_j = g.maximal(j);
        for m in maximal_j {
            if inv_dom[j][m] == NO_PREIMAGE {
                insert_f(j, m, &mut forward, &mut inv_dom, &mut next_idx);
            }
        }
    }

    let levels = forward.iter().rposition(|row| !row.is_empty()).map_or(0, |d| d + 1);
    forward.truncate(levels);
    let sub = Arc::new(if levels == 0 {
        Ogposet::empty()
    } else {
        let faces_in    = remap_adjacency(levels, &forward, &inv_dom, -1, &g.faces_in);
        let faces_out   = remap_adjacency(levels, &forward, &inv_dom, -1, &g.faces_out);
        let cofaces_in  = remap_adjacency(levels, &forward, &inv_dom,  1, &g.cofaces_in);
        let cofaces_out = remap_adjacency(levels, &forward, &inv_dom,  1, &g.cofaces_out);
        Ogposet::make(levels as isize - 1, faces_in, faces_out, cofaces_in, cofaces_out)
    });

    inv_dom.extend(sizes_g[dims_b..].iter().map(|&size| vec![NO_PREIMAGE; size]));
    let emb = Embedding::make(Arc::clone(&sub), Arc::clone(g), forward, inv_dom);
    (sub, emb)
}

/// Traverse the downward closure of the seed cells in input-first order.
/// The last stack entry is the current focus. Cells are numbered in each
/// dimension in the order they are marked.
///
/// Traversal may return `Err` when a non-molecule gives rise to an ambiguous
/// or stalled focus.
/// Set `mark_normal` for the stack of input extrema of the traversed subset.
fn traverse(
    g: &Arc<Ogposet>, initial_stack: Vec<(usize, IntSet)>, mark_normal: bool,
) -> Result<(Arc<Ogposet>, Embedding), Error> {
    debug_assert!(g.structure_is_well_formed(), "malformed traversal input");
    if initial_stack.is_empty() || g.dim < 0 {
        let embedding = Embedding::empty(Arc::clone(g));
        return Ok((Arc::clone(&embedding.dom), embedding));
    }
    let gd = g.dim as usize;
    let sizes_g = g.sizes();

    let max_dim = initial_stack.iter().map(|(d, _)| *d).max().unwrap_or(0);

    // Build downward closure as bitvectors
    let mut dc: Vec<BitSet> = (0..=max_dim)
        .map(|d| BitSet::new(sizes_g.get(d).copied().unwrap_or(0)))
        .collect();
    for (d, cells) in &initial_stack {
        for &c in cells { dc[*d].insert(c); }
    }
    for d in (1..=max_dim).rev() {
        if d > gd { continue; }
        let (lower, upper) = dc.split_at_mut(d);
        let dc_d = &upper[0];
        let dc_d_minus_1 = &mut lower[d - 1];
        for cell in dc_d.iter() {
            for &f in &g.faces_in[d][cell]  { dc_d_minus_1.insert(f); }
            for &f in &g.faces_out[d][cell] { dc_d_minus_1.insert(f); }
        }
    }

    let map_sizes: Vec<usize> = dc.iter().map(BitSet::len).collect();
    let stack = initial_stack.into_iter().map(|(d, cells)| {
        let mut focus = BitSet::new(sizes_g.get(d).copied().unwrap_or(0));
        for cell in cells {
            focus.insert(cell);
        }
        (d, focus)
    }).collect();
    traverse_stack(g, &sizes_g, &map_sizes, stack, mark_normal)
}

/// Mark cells from the given stack and remap their incidences.
/// `map_sizes` gives the number of cells to mark in each rank.
/// Cofaces are restricted to the current focus, so the stack can use ambient indices.
fn traverse_stack(
    g: &Arc<Ogposet>, sizes_g: &[usize], map_sizes: &[usize], mut stack: Vec<(usize, BitSet)>,
    mark_normal: bool,
) -> Result<(Arc<Ogposet>, Embedding), Error> {
    let map_levels = map_sizes.len();
    if map_levels == 0 {
        let embedding = Embedding::empty(Arc::clone(g));
        return Ok((Arc::clone(&embedding.dom), embedding));
    }

    let mut map: Vec<Vec<usize>> = map_sizes.iter().map(|&n| vec![0usize; n]).collect();
    let mut next_idx = vec![0usize; map_levels];
    let mut inv: Vec<Vec<usize>> = sizes_g.iter().map(|&n| vec![NO_PREIMAGE; n]).collect();

    fn do_mark(
        dim: usize, cell: usize,
        map: &mut [Vec<usize>],
        inv: &mut [Vec<usize>],
        next_idx: &mut [usize],
    ) {
        let idx = next_idx[dim];
        map[dim][idx] = cell;
        inv[dim][cell] = idx;
        next_idx[dim] += 1;
    }

    // Reuse scratch BitSets for the set operations performed on every iteration.
    let mut scratch_in = BitSet::new(0);
    let mut scratch_out = BitSet::new(0);
    let mut scratch_input = BitSet::new(0);

    while let Some((dim, focus)) = stack.last() {
        let dim = *dim;
        if focus.is_empty() {
            return Err(Error::new("empty traversal focus"));
        }
        if dim == 0 && focus.len() != 1 {
            return Err(Error::new("expected a single point in a zero-dimensional focus"));
        }
        if focus.iter().all(|p| inv[dim][p] != NO_PREIMAGE) {
            stack.pop();
            continue;
        }
        if dim == 0 {
            let point = focus.iter().next().unwrap();
            do_mark(0, point, &mut map, &mut inv, &mut next_idx);
            stack.pop();
            continue;
        }

        let univ_lower = sizes_g[dim - 1];

        scratch_in.reset(univ_lower);
        for p in focus.iter() {
            for &f in &g.faces_in[dim][p]  { scratch_in.insert(f); }
        }
        scratch_out.reset(univ_lower);
        for p in focus.iter() {
            for &f in &g.faces_out[dim][p] { scratch_out.insert(f); }
        }

        scratch_input.copy_from(&scratch_in);
        scratch_input.difference_inplace(&scratch_out);

        if scratch_input.iter().any(|p| inv[dim - 1][p] == NO_PREIMAGE) {
            let focus_input = scratch_input.clone();
            stack.push((dim - 1, focus_input));
            continue;
        }

        if focus.len() == 1 {
            let q = focus.iter().next().unwrap();
            do_mark(dim, q, &mut map, &mut inv, &mut next_idx);
            let has_unmarked_output = scratch_out.iter().any(|p| inv[dim - 1][p] == NO_PREIMAGE);
            stack.pop();
            if has_unmarked_output {
                stack.push((dim - 1, scratch_out.clone()));
            }
            continue;
        }

        // Choose the earliest marked input face with an unmarked coface.
        // Ties are impossible in a molecule since each such face has a unique input coface.
        let mut best: Option<(usize, usize)> = None;
        for x in scratch_in.iter() {
            let order = inv[dim - 1][x];
            if order == NO_PREIMAGE { continue; }
            let mut cofaces = g.cofaces_in[dim - 1][x].iter().copied()
                .filter(|&q| focus.contains(q));
            let q = cofaces.next().ok_or_else(|| Error::new("missing input coface"))?;
            if cofaces.next().is_some() {
                return Err(Error::new("multiple input cofaces in the traversal focus"));
            }
            if inv[dim][q] != NO_PREIMAGE { continue; }
            if best.is_some_and(|(best_order, _)| order >= best_order) { continue; }
            best = Some((order, q));
        }

        if let Some((_, q)) = best {
            let mut singleton = BitSet::new(sizes_g[dim]);
            singleton.insert(q);
            stack.push((dim, singleton));
        } else {
            // A molecule always has a candidate.
            return Err(Error::new("no traversal candidate in a proper focus"));
        }
    }

    if next_idx != map_sizes {
        return Err(Error::new("traversal left cells unmarked"));
    }

    let faces_in    = remap_adjacency(map_levels, &map, &inv, -1, &g.faces_in);
    let faces_out   = remap_adjacency(map_levels, &map, &inv, -1, &g.faces_out);
    let cofaces_in  = remap_adjacency(map_levels, &map, &inv,  1, &g.cofaces_in);
    let cofaces_out = remap_adjacency(map_levels, &map, &inv,  1, &g.cofaces_out);

    let dom = Arc::new(Ogposet {
        dim: map_levels as isize - 1,
        faces_in, faces_out, cofaces_in, cofaces_out,
        normal: mark_normal,
    });
    debug_assert!(dom.structure_is_well_formed(), "traversal produced a malformed ogposet");
    let emb = Embedding::make(Arc::clone(&dom), Arc::clone(g), map, inv);
    Ok((dom, emb))
}

/// Reorder `g` by traversing from its input extrema and return the embedding
/// back into `g`. Return an error if traversal fails.
pub(super) fn normalisation(g: &Arc<Ogposet>) -> Result<(Arc<Ogposet>, Embedding), Error> {
    if g.is_normal() {
        debug_assert!(g.well_formed(), "ogposet marked normal is malformed");
        return Ok((Arc::clone(g), Embedding::id(Arc::clone(g))));
    }
    let stack = build_stack_extremal(Sign::Input, g);
    traverse(g, stack, true)
}

/// Build a traversal stack seeded with the sign-extremal cells of `g` at every
/// dimension, in descending order (highest dimension first).
fn build_stack_extremal(sign: Sign, g: &Ogposet) -> Vec<(usize, IntSet)> {
    if g.dim < 0 { return vec![]; }
    let d = g.dim as usize;
    (0..=d).map(|k| (k, g.extremal(sign, k))).rev().collect()
}

/// Traverse the input boundary first, then the output boundary.
fn build_stack_cell_n(g: &Ogposet) -> Vec<(usize, IntSet)> {
    if g.dim < 0 { return vec![]; }
    let d = g.dim as usize;
    let mut inputs: Vec<(usize, IntSet)> =
        (0..d).map(|k| (k, g.extremal(Sign::Input, k))).collect();
    if d > 0 {
        inputs.push((d - 1, g.extremal(Sign::Output, d - 1)));
    }
    inputs.reverse();
    inputs
}

/// Normalise the signed k-boundary of `g`. Return an error if traversal fails.
/// `Both` traverses the shared boundary used to form a cell from parallel diagrams.
pub(super) fn boundary_traverse(
    sign: Sign, k: usize, g: &Arc<Ogposet>,
) -> Result<(Arc<Ogposet>, Embedding), Error> {
    match sign {
        Sign::Input | Sign::Output => traverse_signed_boundary(sign, k, g),
        Sign::Both => traverse(g, build_stack_cell_n(g), false),
    }
}

fn traverse_signed_boundary(
    sign: Sign, k: usize, g: &Arc<Ogposet>,
) -> Result<(Arc<Ogposet>, Embedding), Error> {
    if g.dim < 0 || k >= g.dim as usize {
        return normalisation(g);
    }

    debug_assert!(g.structure_is_well_formed(), "malformed traversal input");
    let sizes = g.sizes();
    let mut cells = BitSet::new(sizes[k]);
    let mut faces = BitSet::new(0);
    let mut output_faces = BitSet::new(sizes[k]);
    for cell in 0..sizes[k] {
        if g.is_extremal(sign, k, cell, |cofaces| cofaces.is_empty()) {
            cells.insert(cell);
        }
    }

    let mut stack = Vec::with_capacity(k + 1);
    let mut map_sizes = Vec::with_capacity(k + 1);
    // Follow faces down from the signed k-extrema, adding lower maximal cells.
    for dim in (0..=k).rev() {
        if dim < k {
            for cell in 0..sizes[dim] {
                if g.is_maximal(dim, cell) {
                    cells.insert(cell);
                }
            }
        }
        // Seed from input extrema, starting at the highest retained rank.
        if !cells.is_empty() || !stack.is_empty() {
            let mut input_extrema = cells.clone();
            input_extrema.difference_inplace(&output_faces);
            stack.push((dim, input_extrema));
            map_sizes.push(cells.len());
        }
        if dim > 0 {
            faces.reset(sizes[dim - 1]);
            output_faces.reset(sizes[dim - 1]);
            for cell in cells.iter() {
                for &face in &g.faces_in[dim][cell] {
                    faces.insert(face);
                }
                for &face in &g.faces_out[dim][cell] {
                    faces.insert(face);
                    output_faces.insert(face);
                }
            }
            std::mem::swap(&mut cells, &mut faces);
        }
    }
    map_sizes.reverse();
    traverse_stack(g, &sizes, &map_sizes, stack, true)
}

/// Find a shape isomorphism from `u` to `v`, or return an error if none exists.
///
/// The algorithm normalises both shapes and checks that their canonical forms
/// are structurally equal.  If so, the isomorphism is recovered by composing
/// the normalisation embedding of `u` with the inverse of `v`'s.
pub(super) fn find_isomorphism(u: &Arc<Ogposet>, v: &Arc<Ogposet>) -> Result<Embedding, Error> {
    let failure = |msg: &str| Err(Error::new(msg));

    if u.dim != v.dim { return failure("dimensions do not match"); }
    let sizes_u = u.sizes();
    let sizes_v = v.sizes();
    if sizes_u != sizes_v { return failure("shapes do not match"); }
    if Ogposet::equal(u, v) {
        let map: Vec<Vec<usize>> = sizes_u.iter().map(|&n| (0..n).collect()).collect();
        let inv = map.clone();
        return Ok(Embedding::make(Arc::clone(u), Arc::clone(v), map, inv));
    }

    let (u_norm, e_u) = normalisation(u)?;
    let (v_norm, e_v) = normalisation(v)?;
    if !Ogposet::equal(&u_norm, &v_norm) {
        return failure("canonical forms do not match");
    }

    let dims_dom = e_u.inv.len();
    let dims_cod = e_v.inv.len();
    if dims_dom != e_v.map.len() || dims_cod != e_u.map.len() {
        return failure("failed to compose isomorphism data");
    }

    let produce_rows = |inv_levels: &[Vec<usize>], map_levels: &[Vec<usize>]| -> Result<Vec<Vec<usize>>, Error> {
        let dims = inv_levels.len();
        let mut result = vec![vec![]; dims];
        for dim in 0..dims {
            let inv_level = &inv_levels[dim];
            let map_level = &map_levels[dim];
            let len = inv_level.len();
            let mut row = vec![0usize; len];
            for idx in 0..len {
                let mid = inv_level[idx];
                if mid == NO_PREIMAGE || mid >= map_level.len() {
                    return Err(Error::new("failed to compose isomorphism data"));
                }
                row[idx] = map_level[mid];
            }
            result[dim] = row;
        }
        Ok(result)
    };

    let map = produce_rows(&e_u.inv, &e_v.map)?;
    let inv = produce_rows(&e_v.inv, &e_u.map)?;

    Ok(Embedding::make(Arc::clone(u), Arc::clone(v), map, inv))
}


/// Compute the downward closure of a set of seed cells as BitSets per dimension,
/// without constructing a sub-ogposet or embedding.
///
/// `seeds` is a list of `(dim, cells)` pairs.  The returned `Vec<BitSet>` is
/// indexed by dimension 0..=max_seed_dim; every face of every seed cell is
/// recursively included.  Used by the flow-graph and matching algorithms where
/// only membership queries are needed, not a full sub-ogposet.
pub(super) fn closure(g: &Ogposet, seeds: &[(usize, &[usize])]) -> Vec<BitSet> {
    if g.dim < 0 || seeds.is_empty() {
        return vec![];
    }
    let gd = g.dim as usize;
    let sizes_g = g.sizes();

    let max_dim = seeds.iter().map(|(d, _)| *d).max().unwrap_or(0);

    let mut dc: Vec<BitSet> = (0..=max_dim)
        .map(|d| BitSet::new(sizes_g.get(d).copied().unwrap_or(0)))
        .collect();

    for (d, cells) in seeds {
        for &c in *cells {
            dc[*d].insert(c);
        }
    }

    for d in (1..=max_dim).rev() {
        if d > gd { continue; }
        let (lower, upper) = dc.split_at_mut(d);
        let dc_d = &upper[0];
        let dc_d_minus_1 = &mut lower[d - 1];
        for cell in dc_d.iter() {
            for &f in &g.faces_in[d][cell]  { dc_d_minus_1.insert(f); }
            for &f in &g.faces_out[d][cell] { dc_d_minus_1.insert(f); }
        }
    }

    dc
}

/// Compute Δ^sign_k(x), the extremal k-cells in the closure of x = (dim, pos).
pub(super) fn signed_k_boundary_of_cell(
    g: &Ogposet,
    sign: Sign,
    k: usize,
    dim: usize,
    pos: usize,
) -> IntSet {
    if dim < k {
        return vec![];
    }
    if dim == k {
        return vec![pos];
    }
    if dim == k + 1 {
        return g.faces_of(sign, dim, pos);
    }
    let downset = closure(g, &[(dim, &[pos])]);
    let absent = |cofaces: &[usize]| !cofaces.iter().any(|&q| downset[k + 1].contains(q));
    downset[k].iter().filter(|&p| g.is_extremal(sign, k, p, absent)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::aux::Tag;
    use crate::core::diagram::{CellData, Diagram};

    fn graph(vertices: usize, edges: &[(usize, usize)]) -> Arc<Ogposet> {
        Arc::new(Ogposet::from_faces(
            vec![vec![vec![]; vertices], edges.iter().map(|&(s, _)| vec![s]).collect()],
            vec![vec![vec![]; vertices], edges.iter().map(|&(_, t)| vec![t]).collect()],
        ))
    }

    fn nonglobular_two_cell() -> Arc<Ogposet> {
        // A 2-cell between the consecutive arrows 0 → 1 and 1 → 2.
        Arc::new(Ogposet::from_faces(
            vec![vec![vec![]; 3], vec![vec![0], vec![1]], vec![vec![0]]],
            vec![vec![vec![]; 3], vec![vec![1], vec![2]], vec![vec![1]]],
        ))
    }

    #[test]
    fn from_faces_derives_sorted_cofaces() {
        let fork = graph(3, &[(0, 1), (0, 2)]);
        assert_eq!(fork.cofaces_in[0], vec![vec![0, 1], vec![], vec![]]);
        assert_eq!(fork.cofaces_out[0], vec![vec![], vec![0], vec![1]]);
        assert!(fork.well_formed());
    }

    #[test]
    fn well_formed_checks_incidence_tables() {
        let arrow_with_isolated_point = graph(3, &[(0, 1)]);
        for change in [
            (|g: &mut Ogposet| g.dim = 2) as fn(&mut Ogposet),
            |g| g.faces_out[0].clear(),
            |g| g.faces_in[1][0].push(0),
            |g| g.faces_in[1][0][0] = 3,
            |g| g.faces_out[1][0][0] = 0,
            |g| g.cofaces_in[0][0].clear(),
            |g| g.cofaces_in[0][2].push(0),
        ] {
            let mut malformed = (*arrow_with_isolated_point).clone();
            change(&mut malformed);
            assert!(!malformed.well_formed());
        }
    }

    #[test]
    fn well_formed_checks_the_normal_flag() {
        let reversed = graph(2, &[(1, 0)]);
        assert!(reversed.well_formed());
        let (normal, _) = normalisation(&reversed).unwrap();
        assert!(normal.well_formed());

        for shape in [reversed, graph(3, &[(0, 1), (0, 2)])] {
            let mut falsely_marked = (*shape).clone();
            falsely_marked.normal = true;
            assert!(!falsely_marked.well_formed());
        }
    }

    #[test]
    fn globularity_compares_boundaries_in_the_original_ogposet() {
        let shape = nonglobular_two_cell();
        assert!(shape.well_formed());
        assert!(!shape.is_globular());
    }

    #[test]
    fn normalisation_can_mark_a_nonglobular_ogposet_normal() {
        let (normal, embedding) = normalisation(&nonglobular_two_cell()).unwrap();

        assert!(normal.is_normal());
        assert!(embedding.well_formed());
        assert!(!normal.is_globular());
    }

    #[test]
    fn equal_table_isomorphism_has_the_requested_codomain() {
        let u = graph(2, &[(1, 0)]);
        let v = Arc::new((*u).clone());

        let iso = find_isomorphism(&u, &v).unwrap();
        assert!(Arc::ptr_eq(&iso.dom, &u));
        assert!(Arc::ptr_eq(&iso.cod, &v));
        assert_eq!(iso.map, vec![vec![0, 1], vec![0]]);
        assert_eq!(iso.inv, iso.map);
        assert!(iso.well_formed());
    }

    #[test]
    fn reject_ambiguous_match_candidates() {
        let path = graph(3, &[(0, 1), (1, 2)]);
        let two_sources = graph(3, &[(0, 2), (1, 2)]);
        let two_input_cofaces = graph(3, &[(0, 1), (0, 2)]);
        for candidate in [two_sources, two_input_cofaces] {
            assert!(candidate.is_globular());
            assert!(normalisation(&candidate).is_err());
            assert!(find_isomorphism(&path, &candidate).is_err());
        }
    }

    #[test]
    fn boundary_traversal_rejects_a_boundary_with_two_sources() {
        let two_sources = graph(3, &[(0, 2), (1, 2)]);
        let error = boundary_traverse(Sign::Input, 0, &two_sources).unwrap_err();
        assert_eq!(error.message, "expected a single point in a zero-dimensional focus");
    }

    #[test]
    fn reject_candidate_when_traversal_stalls() {
        // The isolated cycle has no marked input face after traversing 0 → 1.
        let candidate = graph(4, &[(0, 1), (2, 3), (3, 2)]);
        let error = normalisation(&candidate).unwrap_err();
        assert_eq!(error.message, "no traversal candidate in a proper focus");
        let error = boundary_traverse(Sign::Input, 1, &candidate).unwrap_err();
        assert_eq!(error.message, "no traversal candidate in a proper focus");
    }

    #[test]
    fn signed_boundaries_extract_and_normalise_the_expected_cells() {
        // Two parallel arrows from vertex 1 to vertex 0, with a 2-cell between them.
        let bigon = Arc::new(Ogposet::from_faces(
            vec![vec![vec![]; 2], vec![vec![1]; 2], vec![vec![0]]],
            vec![vec![vec![]; 2], vec![vec![0]; 2], vec![vec![1]]],
        ));
        let reversed_arrow = graph(2, &[(1, 0)]);
        let normal_arrow = graph(2, &[(0, 1)]);

        for (sign, edge, inverse_edges) in [
            (Sign::Input, 0, vec![0, NO_PREIMAGE]),
            (Sign::Output, 1, vec![NO_PREIMAGE, 0]),
        ] {
            let (raw, inclusion) = boundary(sign, 1, &bigon);
            assert!(inclusion.well_formed());
            assert!(Ogposet::equal(&raw, &reversed_arrow));
            assert_eq!(inclusion.map, vec![vec![0, 1], vec![edge]]);
            assert_eq!(inclusion.inv, vec![vec![0, 1], inverse_edges.clone(), vec![NO_PREIMAGE]]);

            let (normal, embedding) = boundary_traverse(sign, 1, &bigon).unwrap();
            assert!(embedding.well_formed());
            assert!(normal.is_normal());
            assert!(Ogposet::equal(&normal, &normal_arrow));
            assert_eq!(embedding.map, vec![vec![1, 0], vec![edge]]);
            assert_eq!(embedding.inv, vec![vec![1, 0], inverse_edges, vec![NO_PREIMAGE]]);
        }
    }

    #[test]
    fn boundary_traversal_uses_the_extrema_of_the_boundary() {
        // The 3-cell goes from a ⇒ b to b ⇒ c, where a is 0 → 1 and b and c are 1 → 2.
        let three_cell = Arc::new(Ogposet::from_faces(
            vec![
                vec![vec![]; 3],
                vec![vec![0], vec![1], vec![1]],
                vec![vec![0], vec![1]],
                vec![vec![0]],
            ],
            vec![
                vec![vec![]; 3],
                vec![vec![1], vec![2], vec![2]],
                vec![vec![1], vec![2]],
                vec![vec![1]],
            ],
        ));
        let cases = [
            (nonglobular_two_cell(), 1, vec![vec![1, 2], vec![1]]),
            (three_cell, 2, vec![vec![1, 2], vec![1, 2], vec![1]]),
        ];

        for (shape, k, expected_map) in cases {
            let (raw, inclusion) = boundary(Sign::Output, k, &shape);
            let (expected, reorder) = normalisation(&raw).unwrap();
            let expected_embedding = reorder.then(&inclusion);
            let (normal, embedding) = boundary_traverse(Sign::Output, k, &shape).unwrap();

            assert_eq!(embedding.map, expected_map);
            assert!(Ogposet::equal(&normal, &expected));
            assert_eq!(embedding.map, expected_embedding.map);
            assert_eq!(embedding.inv, expected_embedding.inv);
            assert!(normal.is_normal());
            assert!(embedding.well_formed());
        }
    }

    #[test]
    fn traversal_builds_a_closed_subposet_and_embedding() {
        let chain = graph(3, &[(0, 1), (1, 2)]);
        let (sub, embedding) = traverse(&chain, vec![(1, vec![1])], false).unwrap();

        assert!(embedding.well_formed());
        assert!(!sub.is_normal());
        assert!(Ogposet::equal(&sub, &graph(2, &[(0, 1)])));
        assert_eq!(embedding.map, vec![vec![1, 2], vec![1]]);
        assert_eq!(embedding.inv, vec![vec![NO_PREIMAGE, 0, 1], vec![NO_PREIMAGE, 0]]);
    }

    #[test]
    fn boundary_of_empty_ogposet_is_the_identity() {
        let empty = Arc::new(Ogposet::empty());
        for sign in [Sign::Input, Sign::Output, Sign::Both] {
            let (shape, emb) = boundary(sign, 0, &empty);
            assert!(Arc::ptr_eq(&shape, &empty));
            assert!(Arc::ptr_eq(&emb.dom, &empty));
            assert!(Arc::ptr_eq(&emb.cod, &empty));
            assert!(emb.well_formed());
        }
    }

    #[test]
    fn boundary_can_be_empty() {
        let cycle = graph(2, &[(0, 1), (1, 0)]);
        for sign in [Sign::Input, Sign::Output, Sign::Both] {
            let (shape, emb) = boundary(sign, 0, &cycle);
            assert!(emb.well_formed());
            assert_eq!(shape.dim, -1);
            assert!(Ogposet::equal(&shape, &Ogposet::empty()));
            assert!(emb.map.is_empty());
            assert_eq!(emb.inv, vec![vec![NO_PREIMAGE; 2]; 2]);
        }
        for sign in [Sign::Input, Sign::Output] {
            let (shape, emb) = boundary_traverse(sign, 0, &cycle).unwrap();
            assert!(Ogposet::equal(&shape, &Ogposet::empty()));
            assert!(shape.is_normal());
            assert!(emb.well_formed());
        }
    }

    #[test]
    fn boundary_keeps_lower_dimensional_maximal_cells() {
        // Two parallel arrows with a 2-cell in each direction and an isolated vertex.
        let g = Arc::new(Ogposet::from_faces(
            vec![vec![vec![]; 3], vec![vec![0]; 2], vec![vec![0], vec![1]]],
            vec![vec![vec![]; 3], vec![vec![1]; 2], vec![vec![1], vec![0]]],
        ));
        for sign in [Sign::Input, Sign::Output, Sign::Both] {
            let (shape, emb) = boundary(sign, 1, &g);
            assert!(emb.well_formed());
            assert_eq!(shape.dim, 0);
            assert!(Ogposet::equal(&shape, &Ogposet::point()));
            assert_eq!(emb.map, vec![vec![2]]);
            assert_eq!(emb.inv, vec![
                vec![NO_PREIMAGE, NO_PREIMAGE, 0],
                vec![NO_PREIMAGE; 2],
                vec![NO_PREIMAGE; 2],
            ]);
        }
        for sign in [Sign::Input, Sign::Output] {
            let (shape, emb) = boundary_traverse(sign, 1, &g).unwrap();
            assert!(Ogposet::equal(&shape, &Ogposet::point()));
            assert_eq!(emb.map, vec![vec![2]]);
            assert!(shape.is_normal());
            assert!(emb.well_formed());
        }
    }

    #[test]
    fn signed_boundaries_are_relative_to_the_cell() {
        let point = Diagram::cell(Tag::Local("p".into()), &CellData::Zero).unwrap();
        let globe = |name: &str, side: Diagram| {
            let side = Arc::new(side);
            Diagram::cell(Tag::Local(name.into()), &CellData::Boundary {
                boundary_in: Arc::clone(&side),
                boundary_out: side,
            }).unwrap()
        };
        let disk = globe("a", globe("f", point));
        let pair = Diagram::paste(0, &disk, &disk).unwrap();
        let g = &pair.shape;

        assert!(disk.shape.is_globular());
        assert!(g.is_globular());

        // The shared vertex is interior to the paste and extremal in each disk.
        assert_eq!(signed_k_boundary_of_cell(g, Sign::Output, 0, 2, 0), vec![1]);
        assert_eq!(signed_k_boundary_of_cell(g, Sign::Input, 0, 2, 1), vec![1]);
        assert_eq!(signed_k_boundary_of_cell(g, Sign::Both, 0, 2, 1), vec![1, 2]);
        for sign in [Sign::Input, Sign::Output, Sign::Both] {
            assert_eq!(signed_k_boundary_of_cell(g, sign, 2, 2, 1), vec![1]);
            assert!(signed_k_boundary_of_cell(g, sign, 3, 2, 1).is_empty());
        }
    }
}

