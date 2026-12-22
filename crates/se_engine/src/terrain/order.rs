//! Nearer terrain gets first use of the depth buffer. A single mesh holds
//! each grid and then its edge walls. Keeping closer neighbours in front
//! saves shading the walls and terrain behind them. All triangles remain.

use bevy::asset::UntypedAssetId;
use bevy::camera::primitives::Aabb;
use bevy::core_pipeline::core_3d::Opaque3d;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::render::render_phase::ViewBinnedRenderPhases;
use bevy::render::{Extract, ExtractSchedule, Render, RenderApp, RenderSystems};

#[derive(Resource, Default)]
struct Distances(HashMap<UntypedAssetId, u32>);

pub(super) fn build(app: &mut App) {
    if std::env::var_os("SE_GROUND_UNSORTED").is_some() {
        return;
    }
    let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
    render.init_resource::<Distances>()
        .add_systems(ExtractSchedule, extract)
        .add_systems(Render, order.in_set(RenderSystems::PhaseSort));
}

fn extract(
    nodes: Extract<Query<(&Mesh3d, &GlobalTransform, &ViewVisibility, &Aabb), With<super::NodeNoise>>>,
    mut distances: ResMut<Distances>,
) {
    distances.0.clear();
    for (mesh, transform, visible, bounds) in &nodes {
        if visible.get() {
            // Camera relative. A patch's origin lies at sea level, so use
            // the actual mesh centre to distinguish adjacent highland tiles.
            let centre = transform.transform_point(bounds.center.into());
            distances.0.insert(mesh.id().untyped(), centre.length_squared().to_bits());
        }
    }
}

fn order(mut phases: ResMut<ViewBinnedRenderPhases<Opaque3d>>, distances: Res<Distances>) {
    if distances.0.len() < 2 {
        return;
    }
    for phase in phases.values_mut() {
        // Stable sort. Leave unrelated meshes in order. The main camera uses
        // direct draws. Never touch multiview or indirect draw metadata.
        phase.batchable_meshes.sort_by_cached_key(|(_, bin), _| distances.0.get(&bin.asset_id).copied().unwrap_or(0));
        phase.unbatchable_meshes.sort_by_cached_key(|(_, bin), _| distances.0.get(&bin.asset_id).copied().unwrap_or(0));
    }
}
