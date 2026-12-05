//! Entity ids and the generational arena (port guide §3.1; frag §5.0, §9.1).
//!
//! US seeds its random numbers from an entity's `Index` and `Version` (frag §5.0), so the ids exist with US's types.
//! Unity's own allocation is unknown (frag §9.1); our rule: the lowest free index is handed out, and its version is
//! bumped on reuse. Versions start at 1, so `(0, 0)` (Unity's `Entity.Null`) is never a live id. Bodies and collision
//! pairs draw their indices from one `EntityIndices`, as Unity's entities share one index space: a body and a pair
//! never seed the same random stream (impact fragmentation seeds from the pair, total and surface fragmentation from
//! the body). Everything iterates in rising index order unless a spec gives another order.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

/// A body entity: US's `Entity.Index` and `Entity.Version`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BodyId {
    pub index: i32,
    pub version: i32,
}

/// A collision-pair entity (it carries `CollisionPair`, `ImpactEvent` and `ImpactFragmentationEvent`: coll §3,
/// frag §3). Its index comes from the same `EntityIndices` as the bodies'.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PairId {
    pub index: i32,
    pub version: i32,
}

impl From<(i32, i32)> for BodyId {
    fn from((index, version): (i32, i32)) -> Self {
        BodyId { index, version }
    }
}

impl From<BodyId> for (i32, i32) {
    fn from(id: BodyId) -> Self {
        (id.index, id.version)
    }
}

impl From<(i32, i32)> for PairId {
    fn from((index, version): (i32, i32)) -> Self {
        PairId { index, version }
    }
}

impl From<PairId> for (i32, i32) {
    fn from(id: PairId) -> Self {
        (id.index, id.version)
    }
}

/// Why an entity went (`KillReason.cs`, carried by `DestroyEntity` and `PendingDestruction`: arch §5.8, expl §3.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum KillReason {
    #[default]
    None,
    Collision,
    Fragmentation,
    Explosion,
    Timeout,
    Protocol,
    Nova,
    Deletion,
    MassLoss,
    Transition,
    Replacement,
    Split,
}

/// The entity index space every arena of one world draws from: the lowest free index first, its version bumped on
/// reuse (versions start at 1).
#[derive(Default)]
pub struct EntityIndices {
    /// The current version of every index ever handed out.
    versions: Vec<i32>,
    free: BinaryHeap<Reverse<i32>>,
}

impl EntityIndices {
    /// Hands out the lowest free index with its new version.
    fn allocate(&mut self) -> (i32, i32) {
        if let Some(Reverse(index)) = self.free.pop() {
            let version = &mut self.versions[index as usize];
            *version += 1;
            return (index, *version);
        }
        let index = self.versions.len() as i32;
        self.versions.push(1);
        (index, 1)
    }

    fn release(&mut self, index: i32) {
        self.free.push(Reverse(index));
    }
}

/// A generational store of one kind of entity, its indices from a shared `EntityIndices`; iteration in rising index
/// order.
pub struct Arena<T, Id> {
    /// By index: the version and value of a live entity of this arena.
    slots: Vec<Option<(i32, T)>>,
    len: usize,
    _id: std::marker::PhantomData<fn() -> Id>,
}

impl<T, Id> Default for Arena<T, Id> {
    fn default() -> Self {
        Arena { slots: Vec::new(), len: 0, _id: std::marker::PhantomData }
    }
}

impl<T, Id> Arena<T, Id>
where
    Id: Copy + From<(i32, i32)> + Into<(i32, i32)>,
{
    /// Stores `value` at the lowest index free in `indices`.
    pub fn insert(&mut self, indices: &mut EntityIndices, value: T) -> Id {
        let (index, version) = indices.allocate();
        let i = index as usize;
        if self.slots.len() <= i {
            self.slots.resize_with(i + 1, || None);
        }
        self.slots[i] = Some((version, value));
        self.len += 1;
        Id::from((index, version))
    }

    /// Removes and returns the value if `id` is live, and frees its index in `indices`.
    pub fn remove(&mut self, indices: &mut EntityIndices, id: Id) -> Option<T> {
        let (index, version) = id.into();
        let slot = self.slots.get_mut(usize::try_from(index).ok()?)?;
        if slot.as_ref()?.0 != version {
            return None;
        }
        let (_, value) = slot.take()?;
        indices.release(index);
        self.len -= 1;
        Some(value)
    }

    pub fn get(&self, id: Id) -> Option<&T> {
        let (index, version) = id.into();
        match self.slots.get(usize::try_from(index).ok()?)? {
            Some((v, value)) if *v == version => Some(value),
            _ => None,
        }
    }

    pub fn get_mut(&mut self, id: Id) -> Option<&mut T> {
        let (index, version) = id.into();
        match self.slots.get_mut(usize::try_from(index).ok()?)? {
            Some((v, value)) if *v == version => Some(value),
            _ => None,
        }
    }

    pub fn contains(&self, id: Id) -> bool {
        self.get(id).is_some()
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Live entries in rising index order.
    pub fn iter(&self) -> impl Iterator<Item = (Id, &T)> {
        self.slots
            .iter()
            .enumerate()
            .filter_map(|(i, s)| s.as_ref().map(|(v, value)| (Id::from((i as i32, *v)), value)))
    }

    /// Live ids in rising index order (collected, so the caller may mutate while walking them).
    pub fn ids(&self) -> Vec<Id> {
        self.iter().map(|(id, _)| id).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lowest_free_index_and_version_bump() {
        let mut e = EntityIndices::default();
        let mut a: Arena<&str, BodyId> = Arena::default();
        let x = a.insert(&mut e, "x");
        let y = a.insert(&mut e, "y");
        let z = a.insert(&mut e, "z");
        let id = |index| BodyId { index, version: 1 };
        assert_eq!((x, y, z), (id(0), id(1), id(2)));
        assert_eq!(a.remove(&mut e, z), Some("z"));
        assert_eq!(a.remove(&mut e, x), Some("x"));
        assert_eq!(a.remove(&mut e, x), None, "a stale id removes nothing");
        // The lowest free index (0) comes first, with its version bumped; then 2.
        let w = a.insert(&mut e, "w");
        assert_eq!(w, BodyId { index: 0, version: 2 });
        assert_eq!(a.get(x), None, "the old id no longer reaches the reused slot");
        let v = a.insert(&mut e, "v");
        assert_eq!(v, BodyId { index: 2, version: 2 });
        let u = a.insert(&mut e, "u");
        assert_eq!(u, BodyId { index: 3, version: 1 });
        assert_eq!(a.len(), 4);
    }

    #[test]
    fn iteration_in_rising_index_order() {
        let mut e = EntityIndices::default();
        let mut a: Arena<i32, BodyId> = Arena::default();
        let ids: Vec<BodyId> = (0..5).map(|i| a.insert(&mut e, i)).collect();
        a.remove(&mut e, ids[1]);
        a.remove(&mut e, ids[3]);
        a.insert(&mut e, 30); // takes index 1
        let order: Vec<i32> = a.iter().map(|(id, _)| id.index).collect();
        assert_eq!(order, vec![0, 1, 2, 4]);
        let values: Vec<i32> = a.iter().map(|(_, v)| *v).collect();
        assert_eq!(values, vec![0, 30, 2, 4]);
    }

    #[test]
    fn bodies_and_pairs_share_one_index_space() {
        // Unity's entities share one index space, so a pair never gets a body's (Index, Version) and the random
        // streams seeded from them (frag §5.0) differ.
        let mut e = EntityIndices::default();
        let mut bodies: Arena<&str, BodyId> = Arena::default();
        let mut pairs: Arena<&str, PairId> = Arena::default();
        let b0 = bodies.insert(&mut e, "earth");
        let p1 = pairs.insert(&mut e, "pair");
        let b2 = bodies.insert(&mut e, "moon");
        assert_eq!((b0.index, p1.index, b2.index), (0, 1, 2));
        assert_eq!(bodies.ids(), vec![b0, b2], "a body arena walks only its bodies");
        // A freed pair index goes to the next entity of either kind, with its version bumped.
        pairs.remove(&mut e, p1);
        let b1 = bodies.insert(&mut e, "fragment");
        assert_eq!(b1, BodyId { index: 1, version: 2 });
        assert_eq!(pairs.get(PairId { index: 1, version: 1 }), None);
        let p3 = pairs.insert(&mut e, "pair 2");
        assert_eq!(p3, PairId { index: 3, version: 1 });
    }
}
