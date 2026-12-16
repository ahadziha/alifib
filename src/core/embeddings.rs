//! Embeddings between oriented graded posets.
//!
//! An [`Embedding`] is an injective, structure-preserving map of ogposets: it
//! records both the forward map (`map`) and its partial inverse (`inv`), using
//! [`NO_PREIMAGE`] as a sentinel for cells that have no preimage.

use std::sync::Arc;
use super::ogposet::Ogposet;

/// Sentinel value stored in `inv` when a cell has no preimage under the embedding.
pub const NO_PREIMAGE: usize = usize::MAX;

/// An injective, structure-preserving map between two oriented graded posets.
///
/// Stores both directions so callers can look up images and preimages in O(1):
/// - `map[d][i]` — image of cell `i` at dimension `d` in the codomain
/// - `inv[d][j]` — preimage of cell `j` at dimension `d`, or [`NO_PREIMAGE`] if none
#[derive(Debug, Clone)]
pub struct Embedding {
    pub dom: Arc<Ogposet>,
    pub cod: Arc<Ogposet>,
    pub map: Vec<Vec<usize>>,
    pub inv: Vec<Vec<usize>>,
}

impl Embedding {
    /// Construct an embedding directly from precomputed `map` and `inv` tables.
    pub fn make(dom: Arc<Ogposet>, cod: Arc<Ogposet>, map: Vec<Vec<usize>>, inv: Vec<Vec<usize>>) -> Self {
        let embedding = Self { dom, cod, map, inv };
        debug_assert!(embedding.mapping_well_formed(), "constructed a malformed embedding");
        embedding
    }

    /// Check the endpoints, inverse tables and preservation of signed faces.
    pub(super) fn well_formed(&self) -> bool {
        self.dom.well_formed() && self.cod.well_formed() && self.mapping_well_formed()
    }

    /// Check the maps assuming the endpoint ogposets have valid incidence tables.
    fn mapping_well_formed(&self) -> bool {
        let dom_sizes = self.dom.sizes();
        let cod_sizes = self.cod.sizes();
        if dom_sizes.len() > cod_sizes.len()
            || self.map.len() != dom_sizes.len()
            || self.inv.len() != cod_sizes.len()
            || self.map.iter().zip(&dom_sizes).any(|(row, &size)| row.len() != size)
            || self.inv.iter().zip(&cod_sizes).any(|(row, &size)| row.len() != size)
        {
            return false;
        }

        for (dim, row) in self.map.iter().enumerate() {
            for (cell, &image) in row.iter().enumerate() {
                if self.inv[dim].get(image) != Some(&cell) {
                    return false;
                }
            }
        }
        for (dim, row) in self.inv.iter().enumerate() {
            for (image, &cell) in row.iter().enumerate() {
                if cell != NO_PREIMAGE
                    && self.map.get(dim).and_then(|row| row.get(cell)) != Some(&image)
                {
                    return false;
                }
            }
        }

        for (dom_faces, cod_faces) in [
            (&self.dom.faces_in, &self.cod.faces_in),
            (&self.dom.faces_out, &self.cod.faces_out),
        ] {
            for (dim, row) in self.map.iter().enumerate().skip(1) {
                for (cell, &image) in row.iter().enumerate() {
                    let faces = &dom_faces[dim][cell];
                    let image_faces = &cod_faces[dim][image];
                    if faces.len() != image_faces.len()
                        || faces.iter().any(|&face| {
                            image_faces.binary_search(&self.map[dim - 1][face]).is_err()
                        })
                    {
                        return false;
                    }
                }
            }
        }
        true
    }

    /// The identity embedding of `x` into itself.
    pub fn id(x: Arc<Ogposet>) -> Self {
        let sizes = x.sizes();
        let map: Vec<Vec<usize>> = sizes.iter().map(|&n| (0..n).collect()).collect();
        let inv = map.clone();
        Self::make(Arc::clone(&x), x, map, inv)
    }

    /// The unique embedding from the empty ogposet into `cod`.
    pub fn empty(cod: Arc<Ogposet>) -> Self {
        let sizes = cod.sizes();
        let inv: Vec<Vec<usize>> = sizes.iter().map(|&n| vec![NO_PREIMAGE; n]).collect();
        Self::make(Arc::new(Ogposet::empty()), cod, vec![], inv)
    }

    /// Compose `self: A → B` with `next: B → C` to obtain `A → C`.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn then(&self, next: &Self) -> Self {
        debug_assert!(self.mapping_well_formed());
        debug_assert!(next.mapping_well_formed());
        debug_assert!(
            Ogposet::equal(&self.cod, &next.dom),
            "composed embeddings must have equal middle objects"
        );

        let mut inv: Vec<Vec<usize>> = next.inv.iter().map(|row| vec![NO_PREIMAGE; row.len()]).collect();
        let map = self.map.iter().enumerate().map(|(dim, row)| {
            row.iter().enumerate().map(|(cell, &middle)| {
                let image = next.map[dim][middle];
                inv[dim][image] = cell;
                image
            }).collect()
        }).collect();

        Self::make(Arc::clone(&self.dom), Arc::clone(&next.cod), map, inv)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composition_computes_the_partial_inverse_in_each_rank() {
        let point = Arc::new(Ogposet::point());
        let arrow = Arc::new(Ogposet::from_faces(
            vec![vec![vec![]; 2], vec![vec![0]]],
            vec![vec![vec![]; 2], vec![vec![1]]],
        ));
        let reversed = Arc::new(Ogposet::from_faces(
            vec![vec![vec![]; 2], vec![vec![1]]],
            vec![vec![vec![]; 2], vec![vec![0]]],
        ));
        let source = Embedding::make(
            point, Arc::clone(&arrow), vec![vec![0]], vec![vec![0, NO_PREIMAGE], vec![NO_PREIMAGE]],
        );
        let swap = Embedding::make(
            arrow, reversed, vec![vec![1, 0], vec![0]], vec![vec![1, 0], vec![0]],
        );
        let composed = source.then(&swap);
        assert!(composed.well_formed());
        assert_eq!(composed.map, vec![vec![1]]);
        assert_eq!(composed.inv, vec![vec![NO_PREIMAGE, 0], vec![NO_PREIMAGE]]);
        assert!(Arc::ptr_eq(&composed.dom, &source.dom));
        assert!(Arc::ptr_eq(&composed.cod, &swap.cod));
        assert!(Embedding::empty(source.dom.clone()).then(&composed).well_formed());
    }

    #[test]
    fn well_formed_checks_inverse_and_signed_faces() {
        let arrow = Arc::new(Ogposet::from_faces(
            vec![vec![vec![]; 2], vec![vec![0]]],
            vec![vec![vec![]; 2], vec![vec![1]]],
        ));
        let identity = Embedding::id(arrow);
        assert!(identity.well_formed());
        let mut invalid = identity.clone();
        invalid.inv[0][0] = NO_PREIMAGE;
        assert!(!invalid.well_formed());
        let mut reversed = identity;
        reversed.map[0].swap(0, 1);
        reversed.inv[0].swap(0, 1);
        assert!(!reversed.well_formed());
    }

    #[test]
    fn well_formed_rejects_an_omitted_signed_face() {
        let arrow = Arc::new(Ogposet::from_faces(
            vec![vec![vec![]; 2], vec![vec![0]]],
            vec![vec![vec![]; 2], vec![vec![1]]],
        ));
        let two_inputs = Arc::new(Ogposet::from_faces(
            vec![vec![vec![]; 3], vec![vec![0, 2]]],
            vec![vec![vec![]; 3], vec![vec![1]]],
        ));
        assert!(arrow.well_formed());
        assert!(two_inputs.well_formed());

        let incomplete = Embedding {
            dom: arrow,
            cod: two_inputs,
            map: vec![vec![0, 1], vec![0]],
            inv: vec![vec![0, 1, NO_PREIMAGE], vec![0]],
        };
        assert!(!incomplete.well_formed());
    }
}
