//! Partial maps between diagrams.
//!
//! A [`PartialMap`] is a structure-preserving assignment of image diagrams to a
//! finite set of generating cells.  The two primary operations are:
//! - [`PartialMap::extend`] — add one generator to the domain, checking that its
//!   image's boundaries are compatible with the images of its boundary generators;
//! - [`PartialMap::apply`] — compute the image of an arbitrary diagram by
//!   following its paste-tree structure.
//!
//! When every image is itself a single generating cell (`cellular == true`),
//! `apply` uses a fast label-remapping path instead of reconstructing the
//! diagram by pasting.

use std::collections::HashMap;
use std::sync::Arc;
use crate::aux::{Error, Tag};
use super::diagram::{BoundaryHistory, CellData, Diagram, Sign};
use super::paste_tree::PasteTree;

/// A single entry in a partial map: the source cell's boundary data and its image.
#[derive(Debug, Clone)]
struct Entry {
    cell_data: CellData,
    image: Diagram,
}

/// A partial map: a structure-preserving assignment of diagrams to generating cells.
///
/// All entries must satisfy the cellular map condition: if a cell is in the
/// domain, then every cell in its boundary is too, and images are compatible
/// with the boundary maps.
#[derive(Debug, Clone)]
pub struct PartialMap {
    /// Primary index: tag -> (cell data, image diagram).
    table: HashMap<Tag, Entry>,
    /// Dimension index: dim -> tags in that dimension, in insertion order.
    by_dim: HashMap<usize, Vec<Tag>>,
    /// True when every image is a single generating cell (not a composite diagram).
    /// Enables a fast in-place label-remapping path in `apply` instead of
    /// reconstructing the diagram by pasting.
    cellular: bool,
}

// ---- Public interface ----

impl PartialMap {
    /// Create an empty partial map.
    pub fn empty() -> PartialMap {
        PartialMap {
            table: HashMap::new(),
            by_dim: HashMap::new(),
            cellular: true,
        }
    }

    /// Build a partial map from a list of (tag, dim, cell_data, image) entries.
    pub fn of_entries(entries: Vec<(Tag, usize, CellData, Diagram)>, cellular: bool) -> PartialMap {
        let mut table = HashMap::with_capacity(entries.len());
        let mut by_dim: HashMap<usize, Vec<Tag>> = HashMap::new();
        for (tag, dim, cell_data, image) in entries {
            table.insert(tag.clone(), Entry { cell_data, image });
            by_dim.entry(dim).or_default().push(tag);
        }
        PartialMap { table, by_dim, cellular }
    }

    /// True if `tag` is in the domain of this partial map.
    pub fn is_defined_at(&self, tag: &Tag) -> bool {
        self.table.contains_key(tag)
    }

    /// Return the image diagram of `tag`, or an error if it is not in the domain.
    pub fn image(&self, tag: &Tag) -> Result<&Diagram, Error> {
        self.table.get(tag)
            .map(|e| &e.image)
            .ok_or_else(|| Error::new("not in the domain of definition"))
    }

    /// Return the cell data for `tag`, if it is in the domain of this partial map.
    pub fn cell_data(&self, tag: &Tag) -> Option<&CellData> {
        self.table.get(tag).map(|e| &e.cell_data)
    }

    /// Return all (dim, tags) pairs sorted by dimension, tags in insertion order.
    pub fn domain_by_dim(&self) -> Vec<(usize, Vec<Tag>)> {
        let mut result: Vec<(usize, Vec<Tag>)> = self.by_dim.iter()
            .map(|(&d, tags)| (d, tags.clone()))
            .collect();
        result.sort_by_key(|(d, _)| *d);
        result
    }

    /// Return the number of generators in the domain.
    pub fn domain_size(&self) -> usize {
        self.table.len()
    }

    /// True if any image diagram in this map carries a local (non-global) tag.
    pub fn has_local_labels(&self) -> bool {
        self.table.values().any(|e| e.image.has_local_labels())
    }

    /// Insert an entry directly without boundary validation. Used for incremental
    /// construction where boundaries have already been verified by other means.
    pub fn insert_raw(&mut self, tag: Tag, dim: usize, cell_data: CellData, image: Diagram) {
        self.cellular = self.cellular && image.is_cell() && image.dim() == dim as isize;
        self.by_dim.entry(dim).or_default().push(tag.clone());
        self.table.insert(tag, Entry { cell_data, image });
    }

    /// Extend the partial map with a new entry, checking boundary compatibility.
    /// Consumes `f` to avoid an unnecessary clone.
    pub fn extend(
        f: PartialMap,
        tag: Tag,
        dim: usize,
        cell_data: CellData,
        image: Diagram,
    ) -> Result<PartialMap, Error> {
        if f.is_defined_at(&tag) {
            return Err(Error::new("already defined"));
        }
        if image.dim() > dim as isize {
            return Err(Error::new("image dimension exceeds source dimension"));
        }

        let cellular = match (dim, &cell_data) {
            (0, CellData::Zero) => f.cellular,
            (0, CellData::Boundary { .. }) => {
                return Err(Error::new("0-cell cannot have boundary data"))
            }
            (_, CellData::Zero) => {
                return Err(Error::new("higher-dimensional cell has no boundary data"))
            }
            (_, CellData::Boundary { boundary_in, boundary_out }) => {
                let k = dim - 1;
                check_boundary_match(&f, boundary_in, Sign::Input, k, &image)?;
                check_boundary_match(&f, boundary_out, Sign::Output, k, &image)?;
                f.cellular && image.is_cell() && image.dim() == dim as isize
            }
        };

        let mut new_m = f;
        new_m.cellular = cellular;
        new_m.table.insert(tag.clone(), Entry { cell_data, image });
        new_m.by_dim.entry(dim).or_default().push(tag);
        Ok(new_m)
    }

    /// Apply partial map f to a diagram by following its paste tree structure.
    pub fn apply(f: &PartialMap, diagram: &Diagram) -> Result<Diagram, Error> {
        let n = diagram.top_dim();
        let Some(root_tree) = diagram.tree(Sign::Input, n) else {
            return Err(Error::new("diagram has no tree"));
        };

        if let Some(missing) = find_undefined(f, root_tree) {
            return Err(Error::new("diagram value outside of domain of definition")
                .with_note(format!("tag: {}", missing)));
        }

        if f.cellular {
            let mut cache: HashMap<Tag, Tag> = HashMap::new();
            let new_labels: Vec<Vec<Tag>> = diagram.labels.iter().map(|level| {
                level.iter().map(|tag| remap_tag(tag, &f.table, &mut cache)).collect()
            }).collect();

            let new_trees: Vec<BoundaryHistory> = diagram.paste_history.iter().map(|h| {
                BoundaryHistory::from_pair(
                    map_tree(&h.input, &cache),
                    map_tree(&h.output, &cache),
                )
            }).collect();

            Ok(Diagram::make(diagram.shape.clone(), new_labels, new_trees))
        } else {
            apply_tree(f, root_tree)
        }
    }

    /// Compose two committed maps: `g ∘ f`, on the generators of `f`.
    ///
    /// The ordinary partial-function composite — an entry `a ↦ f(a)` of `f` is
    /// kept as `a ↦ g(f(a))` exactly when `f(a)` lies wholly in `g`'s domain
    /// (`apply(g, ·)` succeeds); entries whose image escapes are dropped, so the
    /// result is again partial. `cellular` is recomputed from the composed images.
    ///
    /// This is the **hole-less** composite over committed entries only — it knows
    /// nothing of pending [`crate::core::map_hole::MapHole`]s, and is kept here so
    /// `core` is a self-contained map algebra for callers that use these data
    /// structures independently of the interpreter (it may therefore have no
    /// in-crate call site). alifib's own dotted `F.G` form needs holes to
    /// *propagate*, which is a re-elaboration that needs the global store for
    /// cell-data lookup; that hole-aware version is the interpreter's
    /// `compose_with_holes`, not this.
    pub fn compose(g: &PartialMap, f: &PartialMap) -> PartialMap {
        let mut table = HashMap::with_capacity(f.table.len());
        let mut by_dim: HashMap<usize, Vec<Tag>> = HashMap::new();
        let mut cellular = true;

        for (dim, tags) in f.domain_by_dim() {
            for tag in tags {
                let Some(f_entry) = f.table.get(&tag) else { continue };
                let Ok(image_gf) = PartialMap::apply(g, &f_entry.image) else { continue };
                cellular = cellular && image_gf.is_cell() && image_gf.dim() == dim as isize;
                table.insert(tag.clone(), Entry {
                    cell_data: f_entry.cell_data.clone(),
                    image: image_gf,
                });
                by_dim.entry(dim).or_default().push(tag);
            }
        }

        PartialMap { table, by_dim, cellular }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A map of 0-cells `src ↦ tgt`, the simplest standalone `PartialMap`.
    fn zero_cell_map(pairs: &[(&str, &str)]) -> PartialMap {
        let entries = pairs
            .iter()
            .map(|(src, tgt)| {
                let image = Diagram::cell(Tag::Local((*tgt).into()), &CellData::Zero).unwrap();
                (Tag::Local((*src).into()), 0usize, CellData::Zero, image)
            })
            .collect();
        PartialMap::of_entries(entries, true)
    }

    #[test]
    fn compose_chains_committed_images() {
        let f = zero_cell_map(&[("a", "b")]); // a ↦ b
        let g = zero_cell_map(&[("b", "c")]); // b ↦ c
        let gf = PartialMap::compose(&g, &f); // a ↦ c
        let got = gf.image(&Tag::Local("a".into())).unwrap();
        let want = Diagram::cell(Tag::Local("c".into()), &CellData::Zero).unwrap();
        assert!(Diagram::equal(got, &want));
    }

    #[test]
    fn compose_drops_entry_whose_image_escapes_domain() {
        let f = zero_cell_map(&[("a", "b")]); // a ↦ b
        let g = zero_cell_map(&[("x", "c")]); // g undefined at b
        let gf = PartialMap::compose(&g, &f);
        assert!(!gf.is_defined_at(&Tag::Local("a".into())));
    }
}


// ---- Internal helpers ----

/// Apply `f` to `boundary_diag` and verify the result equals the `sign`-boundary
/// of `image` at dimension `k` (after normalisation).
fn check_boundary_match(
    f: &PartialMap,
    boundary_diag: &Diagram,
    sign: Sign,
    k: usize,
    image: &Diagram,
) -> Result<(), Error> {
    let mapped = PartialMap::apply(f, boundary_diag)?;
    let expected = Diagram::boundary_normal(sign, k, image)?;
    if Diagram::equal(&Diagram::try_normal(&mapped)?, &expected) {
        Ok(())
    } else {
        Err(Error::new(match sign {
            Sign::Input => "input boundaries do not match",
            Sign::Output => "output boundaries do not match",
        }))
    }
}

/// Look up the top label of a tag's image in the map, using `cache` to avoid
/// repeated lookups. Panics if `tag` is not in `table` — callers must ensure
/// all tags are in the domain (verified by `find_undefined` before this runs).
fn remap_tag(tag: &Tag, table: &HashMap<Tag, Entry>, cache: &mut HashMap<Tag, Tag>) -> Tag {
    if let Some(hit) = cache.get(tag) {
        return hit.clone();
    }
    let entry = table.get(tag).expect("tag in domain (verified by find_undefined)");
    let mapped = entry.image.top_label()
        .expect("image must have a top label")
        .clone();
    cache.insert(tag.clone(), mapped.clone());
    mapped
}

/// Find the first leaf in `tree` whose tag is not in `f`'s domain, or `None`
/// if all leaves are defined.  Used to surface a helpful error before `apply_tree`.
fn find_undefined<'a>(f: &PartialMap, tree: &'a PasteTree) -> Option<&'a Tag> {
    match tree {
        PasteTree::Leaf(tag) => {
            if f.is_defined_at(tag) { None } else { Some(tag) }
        }
        PasteTree::Node { left, right, .. } => {
            find_undefined(f, left).or_else(|| find_undefined(f, right))
        }
    }
}

/// Rewrite every `Leaf` tag in `tree` using the `cache` built by `remap_tag`.
/// Used in the cellular fast path where every image is a single cell.
fn map_tree(tree: &PasteTree, cache: &HashMap<Tag, Tag>) -> PasteTree {
    match tree {
        PasteTree::Leaf(tag) => {
            PasteTree::Leaf(cache.get(tag).cloned().unwrap_or_else(|| tag.clone()))
        }
        PasteTree::Node { dim, left, right } => PasteTree::Node {
            dim: *dim,
            left: Arc::new(map_tree(left, cache)),
            right: Arc::new(map_tree(right, cache)),
        },
    }
}

/// Recursively apply `f` to a paste tree: leaf images are looked up directly,
/// and node images are recomposed via [`Diagram::paste`].
fn apply_tree(f: &PartialMap, tree: &PasteTree) -> Result<Diagram, Error> {
    match tree {
        PasteTree::Leaf(tag) => {
            f.image(tag).cloned()
        }
        PasteTree::Node { dim, left, right } => {
            let d1 = apply_tree(f, left)?;
            let d2 = apply_tree(f, right)?;
            Diagram::paste(*dim, &d1, &d2)
        }
    }
}
