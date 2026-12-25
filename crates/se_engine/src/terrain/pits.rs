//! Pits: holes a few metres across that something small and hard punched in the ground (the Viltrumite mod's impacts), as part of the
//! ground itself: every height the terrain answers has them (walking, props, the camera's floor), the vertices are drawn in them
//! (`planet.wesl` `pit_dent`) and so are the plants' (`scatter.wesl` `drawn_vertex`). (Throw's collisions, thousands of times bigger, have
//! maps of their own: `GroundDent`.)
//!
//! A pit is a bowl with a raised lip that fades into the ground at `REACH` radii. The CPU's copy is by direction on the body's sphere
//! (`Terrain::set_pits`), the shaders' from the camera, written every frame while there is one (`PitTable`). With none, the shaders read a
//! count of 0 and move nothing.
//!
//! The same table carries the blows that go through the air over the ground (`GustGpu`), which bend the trees (`scatter_draw.wesl`).

use std::sync::Arc;

use bevy::math::DVec3;
use bevy::prelude::*;
use bevy::render::render_resource::ShaderType;
use bevy::render::storage::ShaderBuffer;

/// How many the shaders take (`pits.wesl` `PITS`).
pub const PITS: usize = 16;
/// How far out it reaches, in radii.
pub const REACH: f64 = 1.75;
/// The lip's height as a share of the depth.
const LIP: f64 = 0.24;

/// The buffer the ground's material and the scatter's compute read.
pub const PIT_BUFFER: Handle<ShaderBuffer> = bevy::asset::uuid_handle!("8b0f6d5e-7c14-4f6b-9a33-52d1c7e0a4d9");

/// How far the ground stands under (or over: the lip) where it was, as a share of the depth, `x` radii from the middle. `pits.wesl`
/// `pit_shape` is the same.
pub fn shape(x: f64) -> f64 {
    if x >= REACH {
        return 0.0;
    }
    let bowl = if x < 1.0 { (1.0 - x * x).powi(2) } else { 0.0 };
    let (inner, outer) = ((x - 1.02) / 0.20, (x - 1.02) / 0.34);
    let lip = if x < 1.02 { (-inner * inner).exp() } else { (-outer * outer).exp() };
    // (Gone at `REACH`, with no step.)
    let edge = ((REACH - x) / 0.35).clamp(0.0, 1.0);
    LIP * lip * edge * edge * (3.0 - 2.0 * edge) - bowl
}

/// One on the CPU: its middle's direction on the terrain's sphere, the radius and depth in metres there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pit {
    pub dir: DVec3,
    pub radius_m: f64,
    pub depth_m: f64,
}

/// What all of them do at `dir` (m, up), on a body of radius `r` m. (Two that overlap: the deeper one, or a crater hit again would go
/// down for ever.)
pub fn dent(pits: &[Pit], r: f64, dir: DVec3) -> f64 {
    let (mut down, mut up) = (0.0f64, 0.0f64);
    for p in pits {
        let x = (dir - p.dir).length() * r / p.radius_m;
        if x < REACH {
            let d = shape(x) * p.depth_m;
            down = down.min(d);
            up = up.max(d);
        }
    }
    if down < 0.0 { down } else { up }
}

/// A pit for the shaders: `at` xyz its middle on the ground as it was, from the camera (m), w its radius; `up` xyz the ground's up
/// there, w its depth; both in the render frame's axes, then the same in the body's (the scatter works in those).
#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType)]
pub struct PitGpu {
    pub at: Vec4,
    pub up: Vec4,
    pub at_body: Vec4,
    pub up_body: Vec4,
}

/// A blow through the air, for what stands on the ground (`pits.wesl` `gust_push`): `at` xyz where from, from the camera (m, render axes),
/// w how far its front has got (m); `way` xyz the way it was thrown, w the cosine of how far round that it reaches (under -1: all round);
/// `look` x how far it throws a treetop near it (share of the tree's height), y how fast it goes (m/s), z where it has halved (m).
#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType)]
pub struct GustGpu {
    pub at: Vec4,
    pub way: Vec4,
    pub look: Vec4,
}

/// How many gusts the shaders take.
pub const GUSTS: usize = 8;

/// `pits.wesl` `PitTable`: `head` x how many pits, y how many gusts.
#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType)]
pub struct PitTableGpu {
    pub head: Vec4,
    pub pits: [PitGpu; PITS],
    pub gusts: [GustGpu; GUSTS],
}

/// This frame's pits for the shaders, set by whoever digs them.
#[derive(Resource, Default)]
pub struct PitTable {
    pub now: PitTableGpu,
    written: PitTableGpu,
}

pub(super) fn build(app: &mut App) {
    app.init_resource::<PitTable>().add_systems(Startup, make_buffer).add_systems(Last, write_buffer);
}

fn make_buffer(mut buffers: ResMut<Assets<ShaderBuffer>>) {
    let bytes = crate::stars::gpu_bytes(&PitTableGpu::default());
    let _ = buffers.insert(&PIT_BUFFER, ShaderBuffer::new(bytes, bevy::asset::RenderAssetUsages::default()));
}

/// In place, and only when they changed: with none, never.
fn write_buffer(mut table: ResMut<PitTable>, mut buffers: ResMut<Assets<ShaderBuffer>>) {
    if table.now != table.written {
        table.written = table.now;
        crate::stars::write_in_place(&mut buffers, &PIT_BUFFER, &table.now);
    }
}

pub type Pits = Arc<[Pit]>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pit_is_a_bowl_with_a_lip_and_ends_level() {
        assert!((shape(0.0) + 1.0).abs() < 0.01, "{}", shape(0.0));
        assert!(shape(1.05) > 0.15, "{}", shape(1.05));
        assert_eq!(shape(REACH), 0.0);
        // No step anywhere, and never steeper than he can walk (50 degrees) at the depth craters have.
        let mut last = shape(0.0);
        for i in 1..=2000 {
            let x = i as f64 * REACH / 2000.0;
            let slope = (shape(x) - last) / (REACH / 2000.0) * crate::viltrumite::tune::PIT_DEPTH;
            assert!(slope.abs() < 50f64.to_radians().tan(), "{x}: {slope}");
            last = shape(x);
        }
    }

    #[test]
    fn two_in_one_place_are_no_deeper_than_the_deeper() {
        let r = 6.371e6;
        let one = Pit { dir: DVec3::X, radius_m: 8.0, depth_m: 2.0 };
        let two = Pit { dir: (DVec3::X * r + DVec3::Y * 1.0).normalize(), radius_m: 6.0, depth_m: 1.5 };
        assert!((dent(&[one, two], r, DVec3::X) + 2.0).abs() < 0.05);
        let far = (DVec3::X * r + DVec3::Y * 40.0).normalize();
        assert_eq!(dent(&[one, two], r, far), 0.0);
        // The lip of one is no wall in the bowl of the other.
        let edge = (DVec3::X * r + DVec3::Y * 6.5).normalize();
        assert!(dent(&[one, two], r, edge) < 0.0);
    }

    /// On a hillside the hole drawn is the hole walked in: `pits.wesl` `pit_one`, step for step, against `dent`.
    #[test]
    fn a_pit_on_a_slope_is_the_same_on_both_sides() {
        let (r, pit) = (6.371e6, Pit { dir: DVec3::Y, radius_m: 10.0, depth_m: 3.0 });
        let up = pit.dir;
        for deg in [0.0f64, 20.0, 35.0] {
            for i in -30..=30 {
                let across = i as f64 * 0.6;
                // The ground there from the pit's middle, up a hill of `deg`.
                let q = DVec3::X * across + up * across * deg.to_radians().tan();
                let drawn = shape((q - up * q.dot(up)).length() / pit.radius_m) * pit.depth_m;
                let walked = dent(&[pit], r, (up * r + q).normalize());
                assert!((drawn - walked).abs() < 0.01, "{deg} degrees, {across} m: {drawn} drawn, {walked} walked");
            }
        }
    }

    #[test]
    fn the_shaders_have_the_same_table_and_shape() {
        use crate::shader_text::{assert_same_record, const_value, shader, source};
        let (rust, wgsl) = (source("terrain/pits.rs"), shader("pits.wesl"));
        let structs = [("PitGpu", "Pit"), ("GustGpu", "Gust")];
        assert_same_record(&rust, "GustGpu", &wgsl, "Gust", &[], &structs);
        assert_same_record(&rust, "PitGpu", &wgsl, "Pit", &[], &structs);
        assert_same_record(&rust, "PitTableGpu", &wgsl, "PitTable", &[("PITS", PITS), ("GUSTS", GUSTS)], &structs);
        assert_eq!(const_value(&wgsl, "PITS"), PITS.to_string());
        assert_eq!(const_value(&wgsl, "REACH"), "1.75");
        assert_eq!(const_value(&wgsl, "LIP"), "0.24");
    }
}
