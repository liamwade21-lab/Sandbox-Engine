//! `InitializeElevation` from a body's height maps (SI §5.3, seeding.md §4.2): the maps bound, the records' bytes and
//! the dispatch per map pair, as `SurfaceInitElevationSystem.DispatchWork` makes them.

use glam::DVec3;

use super::{grid_settings, planet, step};
use crate::usim::create::{from_mass_and_radius, initialize_appearance, rock, CreationRandom, RockMix};
use crate::usim::quirks::Quirks;
use crate::usim::rng::DotNetRandom;
use crate::usim::surface::{Constants, GpuJob, HeightMap, Kernel, Map};
use crate::usim::world::UsWorld;

fn texture(job: &GpuJob, name: &str) -> Map {
    job.textures.iter().find(|t| t.name == name).unwrap().map
}

fn f32_at(bytes: &[u8], at: usize) -> f32 {
    f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

#[test]
fn initialize_elevation_binds_each_bodys_maps() {
    let mut w = UsWorld::new(grid_settings(256), Quirks::universe_sandbox(), 60.0);
    let mut random = CreationRandom::new(12345);
    let earth = from_mass_and_radius("Earth", 5.97219e24, 6.371e6, None, Some(288.0), &mut random).unwrap();
    w.add_body(earth).unwrap();
    let mut stone = rock(10_000.0, RockMix::Rock, true, Some(280.0)).unwrap();
    initialize_appearance(&mut stone, &mut random);
    let drawn = stone.height_maps.unwrap();
    stone.position.value = DVec3::new(1e8, 0.0, 0.0);
    w.add_body(stone).unwrap();
    // A body not made by `create`: no appearance, US's `Textures` defaults on the grey maps.
    w.add_body(planet(6.4171e23, 3.3895e6, DVec3::new(-1e9, 0.0, 0.0))).unwrap();
    let mut jobs = Vec::new();
    for _ in 0..3 {
        step(&mut w, 60.0);
        jobs.extend(w.take_surface_frame().jobs.into_iter().filter(|j| j.kernel == Kernel::InitializeElevation));
        if !jobs.is_empty() {
            break;
        }
    }
    // One dispatch per map pair, in the order the bodies came, each with its `_BaseIndex`, over one record buffer.
    assert_eq!(jobs.len(), 3);
    let earth_maps = [Map::HeightMap(HeightMap::Named("Textures/Planets/earth_height")), Map::Gray];
    let HeightMap::Planet(a) = drawn.maps[0] else { panic!("{drawn:?}") };
    let HeightMap::Planet(b) = drawn.maps[1] else { panic!("{drawn:?}") };
    let rock_maps = [Map::HeightMap(HeightMap::Planet(a)), Map::HeightMap(HeightMap::Planet(b))];
    let bound: Vec<[Map; 2]> = jobs.iter().map(|j| [texture(j, "heightmap1"), texture(j, "heightmap2")]).collect();
    assert_eq!(bound, vec![earth_maps, rock_maps, [Map::Gray, Map::Gray]]);
    let bases: Vec<i32> = jobs
        .iter()
        .map(|j| match j.constants {
            Constants::InitializeElevation(c) => c.base_index,
            _ => panic!(),
        })
        .collect();
    assert_eq!(bases, vec![0, 1, 2]);
    assert!(jobs.iter().all(|j| j.groups[2] == 1));
    let bytes = &jobs[0].buffers.iter().find(|b| b.name == "dataBuffer").unwrap().bytes;
    assert!(jobs.iter().all(|j| &j.buffers[0].bytes == bytes));
    assert_eq!(bytes.len(), 3 * 36);
    // Earth (`AddBodyAppearance(Earth)`: `earth_height`, mix 1, offset 0, no flips; map 2 unused, mix 0).
    assert_eq!([f32_at(bytes, 4), f32_at(bytes, 8), f32_at(bytes, 12), f32_at(bytes, 16)], [1.0, 0.0, 0.0, 0.0]);
    assert_eq!((20..36).step_by(4).map(|o| f32_at(bytes, o)).collect::<Vec<_>>(), vec![0.0; 4]);
    // The rock: `Randomize`'s draws, offset / 360, flips 0/1.
    let r = &bytes[36..72];
    let mix1 = if a != b { drawn.mix[1] } else { 0.0 };
    assert_eq!([f32_at(r, 4), f32_at(r, 8)], [drawn.mix[0], mix1]);
    assert_eq!([f32_at(r, 12), f32_at(r, 16)], [drawn.offset_degrees[0] / 360.0, drawn.offset_degrees[1] / 360.0]);
    let flips: Vec<f32> = drawn.flips.iter().map(|&f| if f { 1.0 } else { 0.0 }).collect();
    assert_eq!((20..36).step_by(4).map(|o| f32_at(r, o)).collect::<Vec<_>>(), flips);
    // The planet without an appearance: mix 0.
    assert_eq!([f32_at(bytes, 76), f32_at(bytes, 80)], [0.0, 0.0]);
}

#[test]
fn the_rocks_maps_are_the_sessions_next_draws() {
    // Earth draws once (`ReseedCityLights`; no `Randomize`: its row has a `Texture1`), so the rock's maps are draws
    // 2-11 of `new System.Random(12345)` (fresh-rock.md §2.1).
    let mut random = CreationRandom::new(12345);
    from_mass_and_radius("Earth", 5.97219e24, 6.371e6, None, Some(288.0), &mut random).unwrap();
    let mut stone = rock(10_000.0, RockMix::Rock, true, Some(280.0)).unwrap();
    initialize_appearance(&mut stone, &mut random);
    let mut r = DotNetRandom::new(12345);
    r.next_double();
    let a = r.next_in(1, 17) as u8;
    let b = r.next_in(1, 17) as u8;
    let maps = stone.height_maps.unwrap();
    assert_eq!(maps.maps, [HeightMap::Planet(a), HeightMap::Planet(b)]);
    assert_eq!(maps.mix[0], -0.8f32 + r.next_double() as f32 * 1.6f32);
    assert_eq!(maps.offset_degrees[0], r.next_double() as f32 * 360.0f32);
    assert_eq!(maps.use_maps, [true, a != b]);
    // A second call draws nothing more.
    let before = random.planet_appearance.clone();
    initialize_appearance(&mut stone, &mut random);
    assert_eq!(random.planet_appearance, before);
}
