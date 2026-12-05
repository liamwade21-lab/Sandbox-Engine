//! The bucket maths of composition transfer between bodies (mat §5.8): merges and overlaps
//! (`TransferMaterialJobSorted`), fragments (`TransferMaterialToFragment`) and `ReplaceMaterial`. Pure functions on
//! bucket lists; the collision, fragmentation and surface systems own the pair sorting, the commands and the reports.


use super::{bucket_mass_sum, material, math_clamp, MaterialBucket};
use crate::usim::config::math_min;

/// What one merge transfer did (mat §5.8).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct MaterialTransfer {
    /// `TransferredSurfaceMaterial` entries `(MaterialID, Mass)` for the primary's surface grid, in bucket order. Only
    /// filled when the primary has a `Surface` and the material is surface-simulated.
    pub surface_material: Vec<(i32, f64)>,
    /// The secondary has no bucket left: it gets `DestroyEntity { Collision }`.
    pub secondary_emptied: bool,
}

/// mat §5.8: `IncreaseOrAddMaterial`: add to the first bucket of this id, or append one with zero phases.
fn increase_or_add_material(target: &mut Vec<MaterialBucket>, mass: f64, material_id: i32) {
    if let Some(b) = target.iter_mut().find(|b| b.material_id == material_id) {
        b.mass += mass;
        return;
    }
    target.push(MaterialBucket { material_id, mass, ..Default::default() });
}

/// mat §5.8: `TransferMaterialJobSorted`'s body for one pair whose bodies both have buckets: `min(transferredMass,
/// Σ secondary)` moves per material in proportion to each bucket's share, empty secondary buckets are removed.
/// `None`: skipped (`transferredMass <= 0` or nothing to move); the caller then leaves `transferredMass` as it is.
/// `Some`: the caller sets `transferredMass = 0` (and destroys an emptied secondary).
pub(crate) fn transfer_material(
    secondary: &mut Vec<MaterialBucket>,
    primary: &mut Vec<MaterialBucket>,
    transferred_mass: f64,
    primary_has_surface: bool,
) -> Option<MaterialTransfer> {
    if transferred_mass <= 0.0 {
        return None;
    }
    let total = bucket_mass_sum(secondary);
    let moved = math_min(transferred_mass, total);
    if moved <= 0.0 {
        return None;
    }
    let mut out = MaterialTransfer::default();
    for b in secondary.iter_mut() {
        if b.mass <= 0.0 {
            continue;
        }
        let share = b.mass / total;
        let m = math_clamp(moved * share, 0.0, b.mass);
        if m <= 0.0 {
            continue;
        }
        increase_or_add_material(primary, m, b.material_id);
        b.mass -= m;
        if primary_has_surface && material(b.material_id).is_some_and(|mat| mat.surface_simulated) {
            out.surface_material.push((b.material_id, m));
        }
    }
    // Removed in reverse order: the survivors keep their order.
    secondary.retain(|b| b.mass > 0.0);
    out.secondary_emptied = secondary.is_empty();
    Some(out)
}

/// mat §5.8: `InstantiateFragmentSystem.TransferMaterialToFragment`: each source bucket gives
/// `clamp(requested × m / total, 0, m)` to a new fragment bucket (appended, zero phases); the source loses it unless
/// `subtract_from_source` is false (`BudgetContext.VolatileFragmentation`). Returns the `(MaterialID, Mass)` taken, for
/// the managed `ParticleComponent.Materials`. A source with no mass gives nothing.
pub(crate) fn transfer_material_to_fragment(
    source: &mut [MaterialBucket],
    fragment: &mut Vec<MaterialBucket>,
    requested_mass: f64,
    subtract_from_source: bool,
) -> Vec<(i32, f64)> {
    let mut taken = Vec::new();
    if requested_mass <= 0.0 {
        return taken;
    }
    let total = bucket_mass_sum(source);
    if total <= 0.0 {
        return taken;
    }
    for b in source.iter_mut() {
        if b.mass <= 0.0 {
            continue;
        }
        let take = math_clamp(requested_mass * b.mass / total, 0.0, b.mass);
        if take <= 0.0 {
            continue;
        }
        fragment.push(MaterialBucket { material_id: b.material_id, mass: take, ..Default::default() });
        if subtract_from_source {
            b.mass -= take;
        }
        taken.push((b.material_id, take));
    }
    taken
}

/// mat §5.8: `SurfaceReplaceMaterialSystem`'s bucket part: bucket `from` is renamed `to`; an existing `to` bucket is
/// merged into it (masses added, phases and interior phases averaged) and removed.
// Called by the surface task (P5) only.
#[allow(dead_code)]
pub(crate) fn replace_material(buckets: &mut Vec<MaterialBucket>, from: i32, to: i32) {
    if from == to {
        return;
    }
    let Some(i) = buckets.iter().position(|b| b.material_id == from) else { return };
    let existing = buckets.iter().position(|b| b.material_id == to);
    buckets[i].material_id = to;
    if let Some(j) = existing {
        let other = buckets[j];
        let b = &mut buckets[i];
        b.mass += other.mass;
        b.phases = (b.phases + other.phases) / 2.0;
        b.interior_phases = (b.interior_phases + other.interior_phases) / 2.0;
        buckets.remove(j);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usim::materials::{IRON, SILICATE, WATER};
    use glam::Vec4;

    fn bucket(id: i32, mass: f64) -> MaterialBucket {
        MaterialBucket { material_id: id, mass, phases: Vec4::new(0.25, 0.5, 0.25, 0.0), ..Default::default() }
    }

    fn per_material(lists: &[&Vec<MaterialBucket>], id: i32) -> f64 {
        lists.iter().flat_map(|l| l.iter()).filter(|b| b.material_id == id).map(|b| b.mass).sum()
    }

    #[test]
    fn merge_moves_mass_per_material_and_conserves_it() {
        // mat §5.8 (no worked example in the spec): each material moves in proportion to its share of the secondary;
        // Σ mass per material is unchanged; the receiver's phases are not re-weighted; new materials are appended.
        let mut secondary = vec![bucket(IRON, 1.0e21), bucket(SILICATE, 3.0e21), bucket(WATER, 0.0)];
        let mut primary = vec![bucket(SILICATE, 4.0e24)];
        let before: Vec<f64> = [IRON, SILICATE].iter().map(|&id| per_material(&[&secondary, &primary], id)).collect();
        let out = transfer_material(&mut secondary, &mut primary, 2.0e21, true).unwrap();
        assert_eq!(secondary[0].mass, 1.0e21 - 2.0e21 * (1.0e21 / 4.0e21));
        assert_eq!(primary[1].material_id, IRON);
        assert_eq!(primary[1].phases, Vec4::ZERO, "an appended bucket has zero phases");
        assert_eq!(primary[0].phases, Vec4::new(0.25, 0.5, 0.25, 0.0));
        for (k, id) in [IRON, SILICATE].into_iter().enumerate() {
            let after = per_material(&[&secondary, &primary], id);
            assert!((after - before[k]).abs() <= before[k] * 1e-15, "material {id}");
        }
        assert_eq!(secondary.len(), 2, "the empty water bucket is removed");
        assert!(!out.secondary_emptied);
        assert!(out.surface_material.is_empty(), "iron and silicate are not surface-simulated");
        // Everything left goes when transferredMass exceeds it; the secondary is then destroyed.
        let out = transfer_material(&mut secondary, &mut primary, 1e30, true).unwrap();
        assert!(out.secondary_emptied && secondary.is_empty());
        assert!((per_material(&[&primary], IRON) - 1.0e21).abs() < 1e6);
        assert_eq!(transfer_material(&mut secondary, &mut primary, 1.0, true), None, "nothing left: skipped");
        assert_eq!(transfer_material(&mut vec![bucket(IRON, 1.0)], &mut primary, 0.0, true), None);
    }

    #[test]
    fn surface_materials_are_reported() {
        let mut secondary = vec![bucket(WATER, 1.0e18)];
        let mut primary = vec![bucket(WATER, 1.0e21)];
        let out = transfer_material(&mut secondary, &mut primary, 4.0e17, true).unwrap();
        assert_eq!(out.surface_material, vec![(WATER, 4.0e17)]);
        let out = transfer_material(&mut secondary, &mut primary, 4.0e17, false).unwrap();
        assert!(out.surface_material.is_empty(), "only a primary with a Surface");
    }

    #[test]
    fn fragment_takes_its_share() {
        // mat §5.8 fragments: clamp(req × m / total, 0, m) per bucket; volatile fragments leave the source alone.
        let mut source = vec![bucket(IRON, 1.0e20), bucket(SILICATE, 3.0e20)];
        let mut frag = Vec::new();
        let taken = transfer_material_to_fragment(&mut source, &mut frag, 4.0e19, true);
        assert_eq!(taken, vec![(IRON, 1.0e19), (SILICATE, 3.0e19)]);
        assert_eq!((source[0].mass, source[1].mass), (9.0e19, 2.7e20));
        assert_eq!(frag[0].phases, Vec4::ZERO);
        let mut frag2 = Vec::new();
        transfer_material_to_fragment(&mut source, &mut frag2, 1e30, false);
        assert_eq!((source[0].mass, frag2[0].mass), (9.0e19, 9.0e19), "capped at the bucket, source kept");
        assert!(transfer_material_to_fragment(&mut [], &mut frag2, 1.0, true).is_empty());
    }

    #[test]
    fn replace_merges_into_the_new_material() {
        let mut b = vec![bucket(WATER, 2.0), bucket(IRON, 5.0), bucket(SILICATE, 3.0)];
        b[2].phases = Vec4::new(1.0, 0.0, 0.0, 0.0);
        replace_material(&mut b, WATER, SILICATE);
        assert_eq!(b.len(), 2);
        assert_eq!((b[0].material_id, b[0].mass), (SILICATE, 5.0));
        assert_eq!(b[0].phases, Vec4::new(0.625, 0.25, 0.125, 0.0));
    }
}
