//! Pushout of embeddings between oriented graded posets.
//!
//! The core operation is [`multi_pushout`], which computes the colimit of a base
//! ogposet with any number of extensions attached along shared subobjects.
//! [`pushout`] is a convenience wrapper for the single-extension case.

use std::sync::Arc;
use super::embeddings::{Embedding, NO_PREIMAGE};
use crate::aux::intset::{self, IntSet};
use super::ogposet::Ogposet;

/// The result of a binary pushout: the colimit ogposet and the two
/// canonical injections into it.
///
/// Given embeddings `f: A → B` and `g: A → C` with common domain, the pushout
/// is an ogposet `tip = B +_A C` together with:
/// - `inl: B → tip` — the left injection
/// - `inr: C → tip` — the right injection
///
/// such that `inl ∘ f = inr ∘ g`.
pub(super) struct Pushout {
    pub(super) tip: Arc<Ogposet>,
    pub(super) inl: Embedding,
    pub(super) inr: Embedding,
}

/// A span for multi-attachment: two embeddings sharing a common domain.
///
/// Given `into_base: A → B` and `into_ext: A → C`, the span identifies the
/// image of A in B with the image of A in C.
pub(super) struct Span<'a> {
    pub(super) into_base: &'a Embedding,
    pub(super) into_ext: &'a Embedding,
}

/// The result of a multi-pushout: the colimit ogposet, the base injection, and
/// one injection per extension.
pub(super) struct MultiPushout {
    pub(super) tip: Arc<Ogposet>,
    pub(super) inl: Embedding,
    pub(super) inrs: Vec<Embedding>,
}

impl Span<'_> {
    /// Check the inclusions, their common domain and the base endpoint.
    pub(super) fn well_formed(&self, base: &Arc<Ogposet>) -> bool {
        self.has_expected_endpoints(base)
            && self.into_base.well_formed()
            && self.into_ext.well_formed()
    }

    fn has_expected_endpoints(&self, base: &Arc<Ogposet>) -> bool {
        Arc::ptr_eq(&self.into_base.cod, base)
            && Ogposet::equal(&self.into_base.dom, &self.into_ext.dom)
    }
}

impl Pushout {
    /// Check that the result identifies exactly the images of the common domain.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn well_formed(&self, f: &Embedding, g: &Embedding) -> bool {
        let spans = [Span { into_base: f, into_ext: g }];
        spans[0].well_formed(&f.cod) && self.inl.well_formed() && self.inr.well_formed()
            && cell_pushout_well_formed(&f.cod, &spans, &self.tip, &self.inl, std::slice::from_ref(&self.inr))
    }
}

impl MultiPushout {
    /// Check that the result attaches each extension along its specified span.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn well_formed(&self, base: &Arc<Ogposet>, spans: &[Span]) -> bool {
        spans.iter().all(|span| span.well_formed(base))
            && self.inl.well_formed()
            && self.inrs.iter().all(Embedding::well_formed)
            && cell_pushout_well_formed(base, spans, &self.tip, &self.inl, &self.inrs)
    }
}

/// Check the gluing equations and coverage, assuming the embeddings are valid.
fn cell_pushout_well_formed(
    base: &Arc<Ogposet>, spans: &[Span], tip: &Arc<Ogposet>, inl: &Embedding, inrs: &[Embedding],
) -> bool {
    if !Arc::ptr_eq(&inl.dom, base) || !Arc::ptr_eq(&inl.cod, tip) || inrs.len() != spans.len() {
        return false;
    }
    for (span, inr) in spans.iter().zip(inrs) {
        if !Arc::ptr_eq(&inr.dom, &span.into_ext.cod) || !Arc::ptr_eq(&inr.cod, tip) {
            return false;
        }
        for (dim, (base_row, ext_row)) in span.into_base.map.iter().zip(&span.into_ext.map).enumerate() {
            for (&base_cell, &ext_cell) in base_row.iter().zip(ext_row) {
                if inl.map[dim][base_cell] != inr.map[dim][ext_cell] {
                    return false;
                }
            }
        }
    }

    for (dim, size) in tip.sizes().into_iter().enumerate() {
        for cell in 0..size {
            let base_cell = inl.inv[dim][cell];
            let mut covered = base_cell != NO_PREIMAGE;
            for (span, inr) in spans.iter().zip(inrs) {
                let ext_cell = inr.inv[dim][cell];
                if ext_cell == NO_PREIMAGE { continue; }
                if base_cell == NO_PREIMAGE {
                    if covered { return false; }
                } else {
                    let common_cell = span.into_base.inv[dim][base_cell];
                    if common_cell == NO_PREIMAGE || common_cell != span.into_ext.inv[dim][ext_cell] {
                        return false;
                    }
                }
                covered = true;
            }
            if !covered { return false; }
        }
    }
    true
}

/// Compute the pushout of `f: A → B` and `g: A → C` along their common domain.
///
/// Uses the larger codomain as the base to minimise the number of new cells.
pub(super) fn pushout(f: &Embedding, g: &Embedding) -> Pushout {
    let size_sum = |x: &Ogposet| x.sizes().iter().sum::<usize>();
    let (base_emb, ext_emb, swapped) = if size_sum(&f.cod) >= size_sum(&g.cod) {
        (f, g, false)
    } else {
        (g, f, true)
    };
    let mp = multi_pushout(
        &base_emb.cod,
        &[Span { into_base: base_emb, into_ext: ext_emb }],
    );
    let inr = mp.inrs.into_iter().next().unwrap();
    if swapped {
        Pushout { tip: mp.tip, inl: inr, inr: mp.inl }
    } else {
        Pushout { tip: mp.tip, inl: mp.inl, inr }
    }
}

/// Compute the colimit of a base ogposet with multiple extensions attached
/// along shared subobjects.
///
/// Each [`Span`] contributes an extension `C_i` glued to the base `B` along
/// their common subobject `A_i`.  Returns the tip together with injections
/// `inl: B → tip` and `inr_i: C_i → tip`.
pub(super) fn multi_pushout(base: &Arc<Ogposet>, spans: &[Span]) -> MultiPushout {
    // The embeddings were checked at construction. Check how they are connected here.
    debug_assert!(spans.iter().all(|span| span.has_expected_endpoints(base)), "malformed multi-pushout span");
    let b_sizes = base.sizes();

    let tip_dim_isize = spans.iter()
        .map(|s| s.into_ext.cod.dim)
        .fold(base.dim, |a, b| a.max(b));
    let levels = usize::try_from(tip_dim_isize).map_or(0, |dim| dim + 1);

    let base_sizes: Vec<usize> = (0..levels).map(|d| {
        b_sizes.get(d).copied().unwrap_or(0)
    }).collect();

    let mut extra_counts: Vec<usize> = vec![0; levels];
    for span in spans {
        let c = &span.into_ext.cod;
        let c_sizes = c.sizes();
        let g_inv = &span.into_ext.inv;
        for d in 0..c.faces_in.len().min(levels) {
            let len = c_sizes.get(d).copied().unwrap_or(0);
            let g_inv_d = g_inv.get(d).map(|v| v.as_slice()).unwrap_or(&[]);
            for p in 0..len {
                if g_inv_d.get(p).copied().unwrap_or(NO_PREIMAGE) == NO_PREIMAGE {
                    extra_counts[d] += 1;
                }
            }
        }
    }

    let total_sizes: Vec<usize> = (0..levels).map(|d| base_sizes[d] + extra_counts[d]).collect();

    let mut tip_faces_in    = alloc_face_arrays(&base.faces_in,    &total_sizes);
    let mut tip_faces_out   = alloc_face_arrays(&base.faces_out,   &total_sizes);
    let mut tip_cofaces_in  = alloc_face_arrays(&base.cofaces_in,  &total_sizes);
    let mut tip_cofaces_out = alloc_face_arrays(&base.cofaces_out, &total_sizes);

    let mut counters = base_sizes.clone();

    let mut all_inr_data: Vec<(Vec<Vec<usize>>, Vec<Vec<usize>>)> =
        Vec::with_capacity(spans.len());

    for span in spans {
        let c = &span.into_ext.cod;
        let c_sizes = c.sizes();
        let c_levels = c.faces_in.len();
        let f_map = &span.into_base.map;
        let g_inv = &span.into_ext.inv;

        let mut inr_map: Vec<Vec<usize>> = (0..c_levels).map(|d| {
            vec![0usize; c_sizes.get(d).copied().unwrap_or(0)]
        }).collect();
        let mut inr_inv: Vec<Vec<usize>> = (0..levels).map(|d| {
            vec![NO_PREIMAGE; total_sizes[d]]
        }).collect();

        for d in 0..c_levels.min(levels) {
            let len = c_sizes.get(d).copied().unwrap_or(0);
            let g_inv_d = g_inv.get(d).map(|v| v.as_slice()).unwrap_or(&[]);

            for p in 0..len {
                let preimage = g_inv_d.get(p).copied().unwrap_or(NO_PREIMAGE);
                if preimage != NO_PREIMAGE {
                    let target_idx = f_map[d][preimage];
                    inr_map[d][p] = target_idx;
                    inr_inv[d][target_idx] = p;
                } else {
                    let idx = counters[d];
                    inr_map[d][p] = idx;
                    inr_inv[d][idx] = p;

                    if d > 0 {
                        let fi = intset::collect_sorted(
                            c.faces_in[d][p].iter().map(|&q| inr_map[d - 1][q]));
                        let fo = intset::collect_sorted(
                            c.faces_out[d][p].iter().map(|&q| inr_map[d - 1][q]));
                        for &q in &fi { intset::insert(&mut tip_cofaces_in[d - 1][q], idx); }
                        for &q in &fo { intset::insert(&mut tip_cofaces_out[d - 1][q], idx); }
                        tip_faces_in[d][idx] = fi;
                        tip_faces_out[d][idx] = fo;
                    }

                    counters[d] += 1;
                }
            }
        }

        all_inr_data.push((inr_map, inr_inv));
    }

    let tip = Arc::new(if levels == 0 {
        Ogposet::empty()
    } else {
        Ogposet::make(tip_dim_isize, tip_faces_in, tip_faces_out, tip_cofaces_in, tip_cofaces_out)
    });

    let inl_map: Vec<Vec<usize>> = b_sizes.iter().map(|&size| (0..size).collect()).collect();
    let inl_inv: Vec<Vec<usize>> = (0..levels).map(|d| {
        let mut arr = vec![NO_PREIMAGE; total_sizes[d]];
        for i in 0..base_sizes[d].min(total_sizes[d]) {
            arr[i] = i;
        }
        arr
    }).collect();
    let inl = Embedding::make(Arc::clone(base), Arc::clone(&tip), inl_map, inl_inv);

    let inrs: Vec<Embedding> = spans.iter().zip(all_inr_data)
        .map(|(span, (inr_map, inr_inv))| {
            Embedding::make(Arc::clone(&span.into_ext.cod), Arc::clone(&tip), inr_map, inr_inv)
        })
        .collect();

    debug_assert!(
        cell_pushout_well_formed(base, spans, &tip, &inl, &inrs),
        "constructed a malformed multi-pushout",
    );
    MultiPushout { tip, inl, inrs }
}

/// Allocate a face/coface array with `total_sizes[d]` slots per dimension,
/// pre-filled with the corresponding rows from `base` (B's existing data).
fn alloc_face_arrays(base: &[Vec<IntSet>], total_sizes: &[usize]) -> Vec<Vec<IntSet>> {
    (0..total_sizes.len()).map(|d| {
        let mut arr = vec![vec![]; total_sizes[d]];
        if d < base.len() {
            for (i, s) in base[d].iter().enumerate() {
                arr[i] = s.clone();
            }
        }
        arr
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arrow() -> Arc<Ogposet> {
        Arc::new(Ogposet::from_faces(
            vec![vec![vec![]; 2], vec![vec![0]]],
            vec![vec![vec![]; 2], vec![vec![1]]],
        ))
    }

    #[test]
    fn pushout_handles_empty_bases_and_extensions() {
        let empty = Arc::new(Ogposet::empty());
        let id = Embedding::id(Arc::clone(&empty));
        let empty_result = pushout(&id, &id);
        assert!(empty_result.well_formed(&id, &id));
        assert!(empty_result.tip.is_normal());
        assert_eq!(empty_result.tip.dim, -1);

        let point = Arc::new(Ogposet::point());
        let inclusion = Embedding::empty(Arc::clone(&point));
        let result = pushout(&id, &inclusion);
        assert!(result.well_formed(&id, &inclusion));
        assert!(Ogposet::equal(&result.tip, &point));
        assert!(result.inl.map.is_empty());
        assert_eq!(result.inl.inv, vec![vec![NO_PREIMAGE]]);
    }

    #[test]
    fn pushout_preserves_leg_order_when_the_right_side_is_larger() {
        let left = Arc::new(Ogposet::point());
        let right = arrow();
        let f = Embedding::id(Arc::clone(&left));
        let g = Embedding::make(
            Arc::clone(&left), Arc::clone(&right), vec![vec![1]],
            vec![vec![NO_PREIMAGE, 0], vec![NO_PREIMAGE]],
        );

        let result = pushout(&f, &g);

        assert!(result.well_formed(&f, &g));
        assert!(Ogposet::equal(&result.tip, &right));
        assert!(Arc::ptr_eq(&result.inl.dom, &left));
        assert!(Arc::ptr_eq(&result.inr.dom, &right));
        assert_eq!(result.inl.map, g.map);
        assert_eq!(result.inl.inv, g.inv);
        assert_eq!(result.inr.map, vec![vec![0, 1], vec![0]]);
        assert_eq!(result.inr.inv, result.inr.map);
    }

    #[test]
    fn pushout_rejects_an_uncovered_tip_cell() {
        let left = Arc::new(Ogposet::point());
        let right = Arc::new(Ogposet::point());
        let f = Embedding::empty(Arc::clone(&left));
        let g = Embedding::empty(Arc::clone(&right));
        let tip = Arc::new(Ogposet::from_faces(vec![vec![vec![]; 3]], vec![vec![vec![]; 3]]));
        let inl = Embedding::make(
            left, Arc::clone(&tip), vec![vec![0]], vec![vec![0, NO_PREIMAGE, NO_PREIMAGE]],
        );
        let inr = Embedding::make(
            right, Arc::clone(&tip), vec![vec![1]], vec![vec![NO_PREIMAGE, 0, NO_PREIMAGE]],
        );

        assert!(inl.well_formed());
        assert!(inr.well_formed());
        assert!(!Pushout { tip, inl, inr }.well_formed(&f, &g));
    }

    #[test]
    fn multi_pushout_rejects_extra_identifications() {
        let base = Arc::new(Ogposet::point());
        let extension = arrow();
        let into_base = Embedding::id(Arc::clone(&base));
        let into_ext = Embedding::make(
            Arc::clone(&base), Arc::clone(&extension), vec![vec![0]],
            vec![vec![0, NO_PREIMAGE], vec![NO_PREIMAGE]],
        );
        let spans = [
            Span { into_base: &into_base, into_ext: &into_ext },
            Span { into_base: &into_base, into_ext: &into_ext },
        ];
        let result = multi_pushout(&base, &spans);
        assert!(result.well_formed(&base, &spans));
        assert_eq!(result.tip.sizes(), vec![3, 2]);

        // Both span equations still hold when the extensions are collapsed onto each other.
        let overidentified = MultiPushout {
            tip: Arc::clone(&extension),
            inl: into_ext.clone(),
            inrs: vec![Embedding::id(extension); 2],
        };
        assert!(!overidentified.well_formed(&base, &spans));
    }
}
