//! frag §5.9's worked example (`tools/t04_volatile.py`) and FR T3.3 (`tools/t22_volatiles.py`).

use glam::{DVec3, Vec4};

use super::{volatile_spawn, volatilization_system};
use crate::usim::body::{Body, BodyKind, BudgetContext};
use crate::usim::config::{Settings, G_LITERAL};
use crate::usim::fragment::instantiate_fragment_system;
use crate::usim::ids::BodyId;
use crate::usim::materials::{material, MaterialBucket, IRON, NITROGEN, OXYGEN, SILICATE, WATER};
use crate::usim::quirks::Quirks;
use crate::usim::radiation::tests::printed;
use crate::usim::thermal::Temperature;
use crate::usim::world::{CommandBuffer, UsWorld};

#[test]
fn worked_example() {
    // frag §5.9: Earth-like (M 5.972e24, R 6.371e6, ρ 5514, T 288 K) losing water vapour at 1e5 kg/s over 3600 s, no
    // collision fragments, MaxNonAttracting 2048: n 6, m 6e7 kg, r 659.22 m (ρ at the 0.05 floor), v 12304.38 m/s.
    let water = material(WATER).unwrap().extended.molecular_weight;
    let body = (5.972e24, 6.371e6, 5514.0, 288.0);
    let s = volatile_spawn(1e5, 3.6e8, water, body, G_LITERAL, 0, 2048.0, 2048.0).unwrap();
    assert_eq!(s.count, 6);
    assert_eq!(s.mass, 6e7);
    printed(s.radius, 659.22, 0.01);
    assert!((s.density - 0.05).abs() < 1e-12);
    printed(s.speed, 12304.38, 0.01);
    // vth 515.59 m/s, vesc 11185.80 m/s (frag §5.9): the escape speed wins.
    printed(s.speed / 1.1, 11185.80, 0.01);
    // At 1 kg/s the loss parameter is 50.25 ≥ 43: none.
    assert_eq!(volatile_spawn(1.0, 3600.0, water, body, G_LITERAL, 0, 2048.0, 2048.0), None);
    // Impact debris crowds them out: a full collision budget leaves x < 1.
    assert_eq!(volatile_spawn(1e5, 3.6e8, water, body, G_LITERAL, 2048, 2048.0, 2048.0), None);
}

/// FR T3.3's parent: the hand-picked mix, losing N2 at 6e4 kg/s and water at 4e4 kg/s (t04's 1e5 kg/s case).
fn losing_world(quirks: Quirks) -> (UsWorld, BodyId) {
    // The planet would have a tile in US; its loss rates are set by hand here, so its temperature is trusted.
    let settings = Settings { trust_untiled_surface_temperature: true, ..Settings::default() };
    let mut w = UsWorld::new(settings, quirks, 3600.0);
    let mut b = Body::new(BodyKind::Celestial);
    b.mass.value = 5.972e24;
    b.radius.value = 6.371e6;
    b.density.value = 5514.0;
    b.velocity.value = DVec3::new(100.0, -20.0, 3.0);
    b.temperature = Some(Temperature { surface: 288.0, ..Default::default() });
    let mix = [(SILICATE, 4.0e24, 0.0), (IRON, 1.9e24, 0.0), (WATER, 1.4e21, 4e4), (NITROGEN, 3.87e18, 6e4), (OXYGEN, 1.19e18, 0.0)];
    b.material_buckets = mix
        .iter()
        .map(|&(id, mass, rate)| MaterialBucket { material_id: id, mass, mass_loss_rate: rate, phases: Vec4::X, ..Default::default() })
        .collect();
    let id = w.add_body(b).unwrap();
    w.try_init_bodies();
    w.state.advance_time = 3600.0;
    w.config.enable_volatiles = true;
    w.config.g = G_LITERAL;
    w.frame.tick_count = 123456;
    (w, id)
}

fn spawn(w: &mut UsWorld) -> Vec<BodyId> {
    volatilization_system(w);
    w.play_command_buffer(CommandBuffer::Fragmentation);
    instantiate_fragment_system(w);
    w.live_ids().into_iter().filter(|&i| w.live_body(i).is_some_and(|b| b.kind == BodyKind::Fragment)).collect()
}

/// Σ of one material over the fragments' buckets.
fn carried(w: &UsWorld, fragments: &[BodyId], id: i32) -> f64 {
    fragments
        .iter()
        .flat_map(|&f| w.body(f).unwrap().material_buckets.iter())
        .filter(|k| k.material_id == id)
        .map(|k| k.mass)
        .sum()
}

#[test]
fn volatile_fragments_as_us_makes_them() {
    let (mut w, parent) = losing_world(Quirks::universe_sandbox());
    let p = w.body(parent).unwrap().clone();
    let fragments = spawn(&mut w);
    assert_eq!(fragments.len(), 6);
    for &f in &fragments {
        let b = w.body(f).unwrap();
        assert_eq!(b.mass.value, 6e7);
        printed(b.radius.value, 659.22, 0.01);
        // On the surface, launched radially at 1.1 · vesc.
        let off = b.position.value - p.position.value;
        assert!((off.length() - 6.371e6).abs() < 1e-6);
        let dv = b.velocity.value - p.velocity.value;
        printed(dv.length(), 12304.38, 0.01);
        assert!(dv.normalize().dot(off.normalize()) > 1.0 - 1e-12);
        // Temperature in 288 · (0.5, 1.5), opacity from one of the two bands.
        let t = b.temperature.unwrap().surface;
        assert!((144.0..432.0).contains(&t), "{t}");
        let o = b.composition.opacity;
        assert!((500.0..600.0).contains(&o) || (2000.0..2400.0).contains(&o), "{o}");
        assert_eq!(b.lifetime.unwrap().budget, BudgetContext::VolatileFragmentation);
        assert_eq!(b.collision_mask.as_deref(), Some(&[parent][..]));
    }
    // frag §5.10 (US): the parent is not drained by the fragments (`ApplyMassLossJob` already took the mass) and gets
    // no recoil.
    let after = w.body(parent).unwrap();
    assert_eq!(after.velocity.value, p.velocity.value);
    assert_eq!(after.material_buckets, p.material_buckets);
    // The same millisecond gives the same draws (port guide §5.3: the tick count seeds them).
    let (mut again, _) = losing_world(Quirks::universe_sandbox());
    let rotations: Vec<_> = fragments.iter().map(|&f| w.body(f).unwrap().rotation.value).collect();
    let again_rotations: Vec<_> = spawn(&mut again).iter().map(|&f| again.body(f).unwrap().rotation.value).collect();
    assert_eq!(rotations, again_rotations);
}

#[test]
fn volatile_materials_us_and_t3_3_fix() {
    // FR T3.3 worked example: US's fragments carry the bulk mix (Silicate 2.440097e8, Iron 1.159046e8, Water 8.540339e4,
    // Nitrogen 2.360794e2 kg in all); the fix's carry exactly what escaped (Water 1.44e8, Nitrogen 2.16e8, no rock).
    let (mut w, _) = losing_world(Quirks::universe_sandbox());
    let f = spawn(&mut w);
    printed(carried(&w, &f, SILICATE), 2.440097e8, 1e2);
    printed(carried(&w, &f, IRON), 1.159046e8, 1e2);
    printed(carried(&w, &f, WATER), 8.540339e4, 1e-2);
    printed(carried(&w, &f, NITROGEN), 2.360794e2, 1e-4);
    let fix = Quirks { t3_3_volatile_fragment_materials: true, ..Quirks::universe_sandbox() };
    let (mut w, parent) = losing_world(fix);
    let before = w.body(parent).unwrap().clone();
    let f = spawn(&mut w);
    assert_eq!(carried(&w, &f, SILICATE), 0.0);
    assert_eq!(carried(&w, &f, IRON), 0.0);
    assert!((carried(&w, &f, WATER) - 1.44e8).abs() < 1e-6);
    assert!((carried(&w, &f, NITROGEN) - 2.16e8).abs() < 1e-6);
    // Each fragment's particle materials are its own buckets (or `ParticleLifetimeSystem` would end it).
    for &id in &f {
        let particle = w.body(id).unwrap().managed.as_ref().unwrap().particle.as_ref().unwrap().materials.clone();
        assert!((particle.iter().sum::<f64>() - 6e7).abs() < 1e-6);
    }
    // The recoil conserves momentum: (M)(V + ΔV) + Σ m (V + dv) = M V + Σ m V.
    let after = w.body(parent).unwrap();
    let mut p = after.mass.value * after.velocity.value;
    let mut fragments_mass = 0.0;
    for &id in &f {
        let b = w.body(id).unwrap();
        p += b.mass.value * b.velocity.value;
        fragments_mass += b.mass.value;
    }
    let expected = (before.mass.value + fragments_mass) * before.velocity.value;
    assert!((p - expected).length() / (before.mass.value * before.velocity.value.length()) < 1e-12);
    assert_ne!(after.velocity.value, before.velocity.value);
    assert_eq!(after.material_buckets, before.material_buckets, "ApplyMassLossJob already took the gas");
}

#[test]
fn an_emptied_or_nearly_emptied_parent_gets_no_recoil() {
    // Found in the game (2026-12-07): a thrown rock that `TransferMassSystem` emptied this frame (`Mass.value` 0, its
    // `DestroyEntity` queued; `collide/transfer.rs`) still sheds volatiles later in the same frame (its loss rates are
    // from `MassLossSystem`, earlier). FR T3.3's recoil divided by its mass: its velocity became infinite and the game's
    // net ended the collision. A sliver left (16,384 kg, as the game's log had it, against 3.6e8 kg shed here) gave a
    // finite speed far beyond light. Under FR T1.7 item 2's floor (0.01 of the mass before shedding) there is no recoil,
    // under both sets: the velocity stays as it was.
    for quirks in [Quirks::universe_sandbox(), Quirks { t3_3_volatile_fragment_materials: true, ..Quirks::universe_sandbox() }] {
        for left in [0.0, 16_384.0] {
            let (mut w, parent) = losing_world(quirks);
            w.body_mut(parent).unwrap().mass.value = left;
            let before = w.body(parent).unwrap().velocity.value;
            assert!(!spawn(&mut w).is_empty(), "an emptied body still sheds");
            assert_eq!(w.body(parent).unwrap().velocity.value, before, "{left} kg left");
        }
    }
}

#[test]
fn nothing_while_paused_or_with_volatiles_off() {
    let (mut w, _) = losing_world(Quirks::universe_sandbox());
    w.state.advance_time = 0.0;
    assert!(spawn(&mut w).is_empty());
    let (mut w, _) = losing_world(Quirks::universe_sandbox());
    w.config.enable_volatiles = false;
    assert!(spawn(&mut w).is_empty());
}
