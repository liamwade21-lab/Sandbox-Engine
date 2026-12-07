//! `InitializeElevation` with the shipped height maps (SI §5.3, seeding.md §4.2): a body US does not know, made by US's
//! own creation path, draws two of the 16 maps (`PlanetAppearance.Randomize`); its first frames run on this GPU through
//! the executor (the maps bound as the game binds them: one view a layer of the rocks' array), and its tile is checked
//! against the kernel's arithmetic done by hand from the maps' own texels at a few places (bilinear and repeating, as
//! `samplerLinearRepeatSampler`); its elevation range must not be zero.

use bevy::render::render_resource::*;
use se_core::usim::materials::CelestialType;
use se_core::usim::surface::Kernel;
use se_core::usim::surface::records::{GpuRecord, HeightSampleData};
use se_core::usim::{self, CreationRandom, FrameInput, Settings, SubstepBudget};

use super::super::super::draw::{height_map_layer, map_array};
use super::super::atlas::Tex;
use super::us_tests::{fresh, world_at};
use super::{Check, RES, Tester, compare};

/// The made body's creation seed: its draws give two different maps.
const SEED: i32 = 7;
/// US's speed for a new simulation (as `us_tests`).
const SPEED: f64 = 86400.0;
/// The GPU's bilinear weights carry 8 bits (Vulkan's usual sub-texel precision): up to 1/512 of a texel step per map.
const TOLERANCE: f64 = 2.5e-3;

/// A height map's texel (R8, 0-1), wrapping both ways.
fn texel(layer: &[u8], size: [u32; 2], x: i64, y: i64) -> f64 {
    let (w, h) = (i64::from(size[0]), i64::from(size[1]));
    f64::from(layer[(y.rem_euclid(h) * w + x.rem_euclid(w)) as usize]) / 255.0
}

/// A linear repeating sample at `uv` (texel k's centre at (k + 0.5) / size).
fn sample(layer: &[u8], size: [u32; 2], uv: [f32; 2]) -> f64 {
    let x = f64::from(uv[0]) * f64::from(size[0]) - 0.5;
    let y = f64::from(uv[1]) * f64::from(size[1]) - 0.5;
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let t = |dx: i64, dy: i64| texel(layer, size, x0 as i64 + dx, y0 as i64 + dy);
    (t(0, 0) * (1.0 - fx) + t(1, 0) * fx) * (1.0 - fy) + (t(0, 1) * (1.0 - fx) + t(1, 1) * fx) * fy
}

/// The kernel's height for texel (i, j) of a tile of `ts` (SI §5.3): the UVs in f32 as the kernel has them, flipped and
/// offset per map, each map's value inverted for a negative mix, weighted by |mix|.
fn by_hand(r: &HeightSampleData, maps: [&[u8]; 2], size: [u32; 2], ts: [u32; 2], i: u32, j: u32) -> f64 {
    let uv = [(i as f32 / ts[0] as f32).fract(), (j as f32 / ts[1] as f32).fract()];
    let k = [uv[0] * -2.0 + 1.0, uv[1] * -2.0 + 1.0];
    let uv1 = [r.flip[0] * k[0] + uv[0] + r.offset[0], r.flip[1] * k[1] + uv[1]];
    let uv2 = [r.flip[2] * k[0] + uv[0] + r.offset[1], r.flip[3] * k[1] + uv[1]];
    let v = |s: f64, mix: f32| if mix > 0.0 { s } else { 1.0 - s };
    v(sample(maps[0], size, uv1), r.mix[0]) * f64::from(r.mix[0].abs()) + v(sample(maps[1], size, uv2), r.mix[1]) * f64::from(r.mix[1].abs())
}

pub(super) fn initialize_elevation(t: &mut Tester) -> Result<Vec<Check>, String> {
    // The 16 maps as the rocks load them, on this device (the game binds the rocks' own texture).
    let maps = map_array("")?;
    let td = maps.texture_descriptor.clone();
    let data = maps.data.as_deref().ok_or("the height maps have no data")?;
    let size = [td.size.width, td.size.height];
    let texture = t.device.create_texture_with_data(
        t.queue,
        &TextureDescriptor { label: Some("usim_selftest_height_maps"), usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST, ..td },
        TextureDataOrder::LayerMajor,
        data,
    );
    t.exec.set_height_maps(&texture);
    fresh(t)?;
    let settings = Settings { enable_heating: false, enable_fragments: false, enable_phases: false, ..Settings::default() };
    let mut w = world_at(RES, settings, SPEED)?;
    let body = usim::from_mass_and_radius("Selftest world", 5.0e24, 6.0e6, None, Some(280.0), &mut CreationRandom::new(SEED)).map_err(|e| e.to_string())?;
    let hm = body.height_maps.ok_or("the made body has no height maps")?;
    let (Some(l0), Some(l1)) = (height_map_layer(hm.maps[0]), height_map_layer(hm.maps[1])) else {
        return Err(format!("not two shipped maps: {hm:?}"));
    };
    if l0 == l1 {
        return Err(format!("both maps are planet{}_height: pick another seed", l0 + 1));
    }
    let id = w.add_body(body).map_err(|e| e.to_string())?;
    // Frames until its InitializeElevation has run.
    let mut job = None;
    for _ in 0..4 {
        let dt = 1.0 / 60.0;
        w.step_frame(FrameInput { delta_time: dt, smooth_delta_time: dt, speed: SPEED, budget: SubstepBudget::Unbudgeted, fps: 60.0, tick_count: 0 });
        let jobs = w.take_surface_frame().jobs;
        job = job.or_else(|| jobs.iter().find(|j| j.kernel == Kernel::InitializeElevation).cloned());
        t.run(&jobs)?;
        for (id, data) in t.inbox.take_for(0, 1) {
            let _ = w.give_surface_readback(id, &data);
        }
        if job.is_some() {
            break;
        }
    }
    let job = job.ok_or("no InitializeElevation job in 4 frames")?;
    let s = w.body(id).and_then(|b| b.surface).ok_or("the body has no tile")?;
    // The record the kernel read is the body's own maps' (`HeightMaps::textures` of a terrestrial planet).
    let record = hm.textures(CelestialType::TerrestrialPlanet).sample_data(s.atlas_index);
    let carried = job.buffers.iter().any(|b| b.bytes.chunks_exact(HeightSampleData::SIZE).any(|c| c == record.as_bytes().as_slice()));
    let atlas = w.surface_atlas();
    let (g, ts) = (atlas.grid_size, atlas.tile_size);
    let a = s.atlas_index as u32;
    let tile = t.read(Tex::Map(t.roles.0[0]), [(a % g) * ts[0], (a / g) * ts[1]], ts, 4);
    let ys: Vec<f32> = tile.chunks_exact(4).map(|v| v[1]).collect();
    let (lo, hi) = ys.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &y| (lo.min(y), hi.max(y)));
    let layer = |l: u32| &data[(l * size[0] * size[1]) as usize..((l + 1) * size[0] * size[1]) as usize];
    let places = [(0, 0), (ts[0] / 3, ts[1] / 2), (ts[0] - 1, ts[1] - 1), (1234 % ts[0], 77), (ts[0] / 2 + 5, ts[1] / 5)];
    let got: Vec<f32> = places.iter().map(|&(i, j)| ys[(j * ts[0] + i) as usize]).collect();
    let want: Vec<f64> = places.iter().map(|&(i, j)| by_hand(&record, [layer(l0), layer(l1)], size, ts, i, j)).collect();
    let name = format!(
        "InitializeElevation: a made body's {}×{} tile from planet{}_height (mix {:.3}) and planet{}_height (mix {:.3}), 5 texels by hand",
        ts[0],
        ts[1],
        l0 + 1,
        record.mix[0],
        l1 + 1,
        record.mix[1]
    );
    let mut c = compare(&name, &got, &want, TOLERANCE);
    let er = f64::from(s.elevation_range);
    c.pass &= carried && hi - lo > 0.01;
    c.got = format!(
        "{} (elevation {lo:.4}..{hi:.4} of the range: {:.0} m of {er:.0} m{})",
        c.got,
        f64::from(hi - lo) * er,
        if carried { "" } else { "; NOT the body's own record" }
    );
    Ok(vec![c])
}
