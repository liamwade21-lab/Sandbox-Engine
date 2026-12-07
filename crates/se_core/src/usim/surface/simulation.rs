//! The first systems of `SurfaceSimulationGroup` (SI §5.1, §5.2): configuration, eligibility, the atlas layout and
//! the atlas-index pool.

use super::records::{records_bytes, GpuInt};
use super::{
    Access, Constants, GpuJob, GridConstants, Kernel, Map, ReorderConstants, Surface, SurfaceCleanup, MAP_NAMES,
};
use crate::usim::body::{Body, Tags};
use crate::usim::ids::BodyId;
use crate::usim::materials::{determine_celestial_type, CelestialType};
use crate::usim::world::{Command, CommandBuffer, UsWorld};

/// SI §2: `SurfaceSimulationConfigurationSystem.OnUpdate` only builds the material-index lookup once (material id →
/// its index in `MaterialsByDensityDescending`); the port's table is that list (`materials::materials()`), so the
/// lookup is `tracking::material_index`. The config itself is made with the world (`SurfaceWorld::new`).
pub(crate) fn surface_simulation_configuration_system(_w: &mut UsWorld) {}

/// SI §5.1: `SurfaceEligibilitySystem.IsEligible`: a terrestrial planet, planetoid or gas giant by
/// `DetermineCelestialType(M, R, Composition.GasThickness, G)`.
fn is_eligible(b: &Body, g: f64) -> bool {
    matches!(
        determine_celestial_type(b.mass.value, b.radius.value, b.composition.gas_thickness, g),
        CelestialType::TerrestrialPlanet | CelestialType::Planetoid | CelestialType::GasGiant
    )
}

/// SI §5.1: a body US would give a surface tile: a candidate of `GrantSurfaceJob` (`Textures`, a material bucket, no
/// `Expansivity`: not a fragment or particle) that `IsEligible` passes, with or without the tile now.
pub(crate) fn would_have_tile(b: &Body, g: f64) -> bool {
    b.expansivity.is_none() && b.tags.contains(Tags::TEXTURES) && !b.material_buckets.is_empty() && is_eligible(b, g)
}

/// The port's rule for a world without the grid (`Settings::trust_untiled_surface_temperature`, B8): a body US would
/// give a tile but that has none has an untrusted surface temperature unless the setting trusts it.
pub(crate) fn untiled_surface_temperature_untrusted(b: &Body, trust: bool, g: f64) -> bool {
    !trust && b.surface.is_none() && would_have_tile(b, g)
}

/// SI §5.1: `SurfaceEligibilitySystem.OnUpdate`: `RevokeSurfaceJob`, then `GrantSurfaceJob`, both through the
/// `EndSimulationEntityCommandBufferSystem` (they apply at the end of the frame).
pub(crate) fn surface_eligibility_system(w: &mut UsWorld) {
    let g = w.config.g;
    let fix_ratio = w.quirks.t2_4_granted_elevation_range;
    // Revoke: `Surface, Mass, Radius, Composition` without `Expansivity`.
    for id in w.live_ids() {
        let Some(b) = w.live_body(id) else { continue };
        if b.surface.is_some() && b.expansivity.is_none() && !is_eligible(b, g) {
            w.queue(CommandBuffer::EndSimulation, Command::EditBody(id, Box::new(|b| b.surface = None)));
        }
    }
    // Grant: `Mass, Radius, Composition, Textures, MaterialBucket` without `Surface, Expansivity, SurfaceCleanup`.
    for id in w.live_ids() {
        let Some(b) = w.live_body(id) else { continue };
        let candidate = b.surface.is_none()
            && b.expansivity.is_none()
            && b.surface_cleanup.is_none()
            && b.tags.contains(Tags::TEXTURES)
            && !b.material_buckets.is_empty();
        if !candidate || !is_eligible(b, g) {
            continue;
        }
        let mut surface = Surface::granted();
        if fix_ratio {
            // FR T2.4 fix: the grant sets the body's elevation ratio (its `SurfaceGrid`'s when above 0, else 0.002,
            // `BodyTools.CreateBlankPlanet`'s); `SurfaceElevationRangeSystem` then fills `ElevationRange` and
            // `LastRadius` from it.
            let ratio = b.managed.as_ref().map_or(0.0, |m| m.surface_grid.elevation_to_radius_ratio);
            surface.elevation_to_radius_ratio = if ratio > 0.0 { ratio as f64 } else { 0.002 };
        }
        // quirk kept with the switch off (SI §5.1, FR T2.4): `{ AtlasIndex = −1 }` only, so the ratio is 0 and the
        // elevation range stays 1 m for good.
        w.queue(CommandBuffer::EndSimulation, Command::EditBody(id, Box::new(move |b| b.surface = Some(surface))));
    }
}

/// SI §5.2: `SurfaceAtlasLayoutSystem.OnUpdate`: the grid size follows the surface count; on a change every existing
/// tile gets a new index and its maps are resampled (`Reorder`).
pub(crate) fn surface_atlas_layout_system(w: &mut UsWorld) {
    let ids = w.live_ids();
    let current: Vec<BodyId> = ids
        .iter()
        .copied()
        .filter(|&id| w.live_body(id).is_some_and(|b| b.surface.is_some() && b.surface_cleanup.is_some()))
        .collect();
    let new = ids.iter().filter(|&&id| w.live_body(id).is_some_and(|b| b.surface.is_some() && b.surface_cleanup.is_none())).count();
    let n = current.len();
    let total = (n + new) as i32;
    let old_size = w.surface.config.grid_size;
    w.surface.pool.ensure_size(old_size * old_size);
    let mut new_size = old_size;
    for i in 1..7 {
        new_size = 2f32.powf(i as f32) as i32;
        if total <= new_size * new_size {
            break;
        }
    }
    if new_size >= old_size {
        w.surface.shrink_delay = 0;
    }
    // quirk kept (SI §5.2): `++shrinkDelay < 0` is never true, so a shrink happens at once.
    if new_size == old_size || (new_size < old_size && {
        w.surface.shrink_delay += 1;
        w.surface.shrink_delay < 0
    }) {
        return;
    }
    w.surface.shrink_delay = 0;
    w.surface.config.grid_size = new_size;
    w.surface.pool.ensure_size(new_size * new_size);
    if n == 0 {
        return;
    }
    // `CreateAtlasIndicesJob` then `ReAssignAtlasIndexJob` over `Surface + SurfaceCleanup`, in query order.
    let indices = w.surface.pool.take(n);
    let version = w.surface.pool.version;
    let mut data_array = vec![0i32; indices.iter().copied().max().unwrap_or(0).max(0) as usize + 1];
    for (&id, &index) in current.iter().zip(&indices) {
        let Some(b) = w.body_mut(id) else { continue };
        let (Some(surface), Some(cleanup)) = (b.surface.as_mut(), b.surface_cleanup.as_mut()) else { continue };
        if index >= 0 {
            data_array[index as usize] = surface.atlas_index;
        }
        surface.atlas_index = index;
        surface.scale_epoch += 1;
        *cleanup = SurfaceCleanup { atlas_index: index, pool_version: version };
        if new_size < old_size {
            // quirk kept (seeding.md §3): added now, removed by `SignalRemovalSystem` at this frame's end, after the
            // Init group: never seen.
            b.surface_requests.initialize_elevation = true;
        }
        if let Some(k) = w.surface.known_cleanups.iter_mut().find(|(k, _)| *k == id) {
            k.1 = SurfaceCleanup { atlas_index: index, pool_version: version };
        }
    }
    // `DispatchWork`: `Reorder` over the datamap (`_Displacement = 1`), the flows and every material map
    // (`_Displacement = 0`), each ping-ponging with tempSurface.
    let index_bytes = records_bytes(&indices.iter().map(|&value| GpuInt { value }).collect::<Vec<_>>());
    let data_bytes = records_bytes(&data_array.iter().map(|&value| GpuInt { value }).collect::<Vec<_>>());
    let size = w.surface.atlas_size();
    let mut maps = vec![(Map::Datamap, 1.0f32), (Map::LiquidFlow, 0.0), (Map::GasFlow, 0.0)];
    maps.extend((0..w.surface.config.material_slots).map(|s| (Map::Material(s as u8), 0.0)));
    for (map, displacement) in maps {
        let constants = Constants::Reorder(ReorderConstants {
            small_grid_size: old_size as f32,
            displacement,
            ..Default::default()
        });
        let mut job = GpuJob::new(Kernel::Reorder, constants, indices.len() as u32)
            .texture("source", map, Access::Read, size)
            .buffer("dataBuffer", data_bytes.clone())
            .buffer("indexBuffer", index_bytes.clone())
            .texture("target", Map::TempSurface, Access::ReadWrite, size);
        job.swap_after = Some((map, Map::TempSurface));
        w.surface.add(job);
    }
}

/// SI §5.2: `SurfaceAtlasIndexer.OnUpdate` (runs when a surface needs an index or a tile was let go): new surfaces
/// take the smallest free index (their `SurfaceCleanup`, `InitializeSurface` and empty `SurfaceMaterial` buffer come
/// at the end of the frame); a surface removed (or its body destroyed) gives its index back; `ClearData` zeroes both
/// kinds of tile.
pub(crate) fn surface_atlas_indexer(w: &mut UsWorld) {
    // `stripQuery` (`Surface + RadiationSource`): P7 gives stars `RadiationSource`; none before.
    let assign: Vec<BodyId> = w
        .live_ids()
        .into_iter()
        .filter(|&id| w.live_body(id).is_some_and(|b| b.surface.is_some() && b.surface_cleanup.is_none()))
        .collect();
    w.surface.known_cleanups.sort_by_key(|(id, _)| *id);
    let released = |w: &UsWorld| -> Vec<(BodyId, SurfaceCleanup)> {
        w.surface
            .known_cleanups
            .iter()
            .copied()
            .filter(|(id, _)| w.live_body(*id).is_none_or(|b| b.surface.is_none()))
            .collect()
    };
    if assign.is_empty() && released(w).is_empty() {
        return;
    }
    let size = w.surface.config.grid_size * w.surface.config.grid_size;
    if w.surface.pool_needs_reset {
        w.surface.pool_needs_reset = false;
        w.surface.pool.reset(size);
        // `EntityManager.RemoveComponent<SurfaceCleanup>(releaseQuery)`: those tiles are not freed one by one.
        for (id, _) in released(w) {
            if let Some(b) = w.body_mut(id) {
                b.surface_cleanup = None;
                b.surface_materials = None;
            }
            w.surface.known_cleanups.retain(|(k, _)| *k != id);
        }
    }
    let new_indices = w.surface.pool.take(assign.len());
    let version = w.surface.pool.version;
    for (&id, &index) in assign.iter().zip(&new_indices) {
        let Some(b) = w.body_mut(id) else { continue };
        let restored = b.surface_requests.restore_atlas_index.is_some();
        if let Some(s) = b.surface.as_mut() {
            s.atlas_index = index;
        }
        let cleanup = SurfaceCleanup { atlas_index: index, pool_version: version };
        w.queue(
            CommandBuffer::EndSimulation,
            Command::EditBody(
                id,
                Box::new(move |b| {
                    b.surface_cleanup = Some(cleanup);
                    if !restored {
                        b.surface_requests.initialize_surface = true;
                    }
                    b.surface_materials = Some(Vec::new());
                }),
            ),
        );
        w.surface.known_cleanups.push((id, cleanup));
    }
    // `CleanupAtlasIndexJob` and `ReleaseAtlasIndicesJob`.
    let mut free_indices = Vec::new();
    for (id, cleanup) in released(w) {
        if w.live_body(id).is_some() {
            w.queue(
                CommandBuffer::EndSimulation,
                Command::EditBody(
                    id,
                    Box::new(|b| {
                        b.surface_materials = None;
                        b.surface_cleanup = None;
                    }),
                ),
            );
        }
        w.surface.known_cleanups.retain(|(k, _)| *k != id);
        if cleanup.pool_version == version {
            free_indices.push(cleanup.atlas_index);
        }
    }
    w.surface.pool.release(&free_indices);
    // `DispatchWork`: `ClearData` over the freed tiles, then the new ones: datamap, flows and tempSurface, then the
    // material maps four at a time (black textures past the last slot).
    for list in [free_indices, new_indices] {
        if list.is_empty() {
            continue;
        }
        let bytes = records_bytes(&list.iter().map(|&value| GpuInt { value }).collect::<Vec<_>>());
        let config = w.surface.config;
        let mut groups = vec![[Map::Datamap, Map::LiquidFlow, Map::GasFlow, Map::TempSurface]];
        for batch in 0..config.batches() {
            groups.push([0, 1, 2, 3].map(|j| config.batch_map(batch, j)));
        }
        for maps in groups {
            let mut job = GpuJob::new(Kernel::ClearData, Constants::Grid(GridConstants::default()), list.len() as u32)
                .buffer("indexBuffer", bytes.clone());
            for (j, map) in maps.into_iter().enumerate() {
                job = job.texture(MAP_NAMES[j], map, Access::ReadWrite, w.surface.map_size(map));
            }
            w.surface.add(job);
        }
    }
}
