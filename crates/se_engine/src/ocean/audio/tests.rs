use super::*;
use super::rainback::Rainback;

fn reference() -> Scene {
    Scene {
        generation: 1,
        seed: 83,
        right: [1.0, 0.0, 0.0],
        fluid: Fluid {
            density: 1025.0,
            pressure: 101_325.0,
            tension: 0.072,
            viscosity: 0.001,
            gravity: 9.81,
            sound_m_s: 1480.0,
        },
        master: 0.3,
        ambience: 0.8,
        sea: 0.5,
        surge: 0.35,
        breakers: 0.45,
        flow: 0.2,
        ..Scene::default()
    }
}

fn impact() -> Splash {
    Splash { gain: 0.72, contact: Contact::Impact, point: Some([34.0, 0.0, 0.0]), range: [1., 34_f32.hypot(1.)], landing: Rainback::default(), delay_s: 0.1, radius: 0.23, fall_s: 0.31, froth: 1.0, thump: 1.0, treble: 0.9, ..Splash::default() }
}

fn render(mix: &mut Synth, scene: Scene, hits: &[Splash], blocks: usize) -> Vec<[f32; 2]> {
    let mut out = Vec::with_capacity(blocks * BLOCK);
    let mut block = [[0.0; 2]; BLOCK];
    for i in 0..blocks {
        mix.render(scene, if i == 0 { hits } else { &[] }, &mut block);
        out.extend_from_slice(&block);
    }
    out
}

fn power(x: &[[f32; 2]], ch: usize) -> f32 {
    x.iter().map(|s| s[ch] * s[ch]).sum::<f32>() / x.len() as f32
}

fn treble(x: &[[f32; 2]]) -> f32 {
    x.windows(2).map(|s| (s[0][0] - s[1][0]).powi(2)).sum::<f32>() / (power(x, 0) * x.len() as f32)
}

#[test]
fn pressure_and_density_move_the_bubble_resonance() {
    let f = reference().fluid;
    let hz = f.bubble_hz(0.001);
    assert!((3200.0..3300.0).contains(&hz));
    let high = Fluid { pressure: 4.0 * f.pressure, ..f };
    let dense = Fluid { density: 4.0 * f.density, ..f };
    assert!((high.bubble_hz(0.001) / hz - 2.0).abs() < 0.01);
    assert!((dense.bubble_hz(0.001) / hz - 0.5).abs() < 0.001);
}

#[test]
fn isolated_impact_is_delayed_and_reaches_the_correct_ear() {
    let scene = Scene { ambience: 0.0, ..reference() };
    let x = render(&mut Synth::default(), scene, &[impact()], 215);
    assert_eq!(power(&x[..4800], 1), 0.0);
    assert!(power(&x[4800..6100], 1) > 0.0001);
    assert!(power(&x, 1) > 5.0 * power(&x, 0));
    let mut turning = Synth::default();
    render(&mut turning, scene, &[impact()], 28);
    let reversed = render(&mut turning, Scene { right: [-1.0, 0.0, 0.0], ..scene }, &[], 180);
    assert!(power(&reversed, 0) > 5.0 * power(&reversed, 1));
}

#[test]
fn expanding_rainback_has_width_and_fades_as_the_listener_leaves() {
    let scene = Scene { ambience: 0.0, ..reference() };
    let hit = Splash {
        contact: Contact::Cavity { diameter: 14., load: 1., rebound_s: 1.6 },
        gain: 0.85, point: Some([0., 0., 12.]), range: [11., 11_f32.hypot(12.)],
        ..impact()
    };
    let correlation = |a: &[[f32; 2]]| {
        let lr = a.iter().map(|z| z[0] * z[1]).sum::<f32>() / a.len() as f32;
        lr / (power(a, 0) * power(a, 1)).sqrt()
    };
    let mut near = Synth::default();
    let mut far = Synth::default();
    let start = render(&mut near, scene, &[hit], 360);
    let first = render(&mut far, scene, &[hit], 360);
    assert_eq!(start, first);
    let stay = render(&mut near, scene, &[], 390);
    let leave = render(&mut far, Scene { listener: [0., 0., -340.], ..scene }, &[], 390);
    let wet = &stay[20_000..42_000];
    let distant = &leave[20_000..42_000];
    let ratio = power(wet, 0) / power(wet, 1);
    assert!((0.80..1.25).contains(&ratio), "unbalanced centre {ratio}");
    assert!(correlation(wet) < 0.90 && correlation(distant) > 0.91);
    assert!(power(wet, 0) > 100.0 * power(distant, 0));
}

#[test]
fn falling_cavity_has_a_second_directional_surge_then_decays() {
    let scene = Scene { ambience: 0.0, ..reference() };
    let cavity = Splash {
        contact: Contact::Cavity { diameter: 38., load: 1.0, rebound_s: 2.0 },
        gain: 0.85, treble: 0.1, ..impact()
    };
    let x = render(&mut Synth::default(), scene, &[cavity], 2100);
    assert_eq!(power(&x[..4800], 1), 0.0);
    let window = |ms: usize| &x[48 * ms..48 * (ms + 240)];
    let rise = window(1980);
    assert!(power(window(100), 1) > power(window(1240), 1));
    assert!(power(rise, 1) > power(window(1240), 1) * 1.6);
    assert!(power(rise, 1) > power(rise, 0) * 4.0);
    assert!(treble(rise) < 0.25);
    assert!(power(window(5150), 1) < power(rise, 1) * 0.05);
}

#[test]
fn immersion_and_viscosity_change_the_colour() {
    let mix = |scene| render(&mut Synth::default(), scene, &[], 320);
    let air = mix(reference());
    let diver = mix(Scene { immersion: 1.0, ..reference() });
    let thick = mix(Scene { fluid: Fluid { viscosity: 8.0, ..reference().fluid }, ..reference() });
    assert!(treble(&diver) < treble(&air) * 0.42);
    assert!(treble(&thick) < treble(&air) * 0.72);
    assert!(power(&diver, 0) > 1.0e-6);
}

#[test]
fn no_residual_hit_or_echo_crosses_a_teleport_or_mute() {
    let mut synth = Synth::default();
    let scene = Scene { reflection_gain: 0.34, reflection_s: 0.032, ..reference() };
    let burst = render(&mut synth, scene, &[impact()], 55);
    assert!(power(&burst, 1) > 0.00001);
    let mute = render(&mut synth, Scene { generation: 2, ..Scene::default() }, &[], 30);
    assert!(mute[BLOCK..].iter().flatten().all(|s| *s == 0.0));
    let after = render(&mut synth, Scene { generation: 3, ambience: 0.0, ..scene }, &[], 220);
    assert_eq!(power(&after, 0) + power(&after, 1), 0.0);
}

#[test]
fn storms_change_over_time_and_simultaneous_impacts_stay_bounded() {
    let mut synth = Synth::default();
    let calm = render(&mut synth, reference(), &[], 750);
    let storm = Scene { sea: 1.3, surge: 2.4, breakers: 1.9, flow: 1.0, master: 1.0, ..reference() };
    let waves = render(&mut synth, storm, &[], 360);
    assert!(power(&waves, 0) > 10.0 * power(&calm, 0));
    assert_ne!(calm[..RATE], calm[RATE..]);
    let smash = Splash { gain: 3.0, radius: 20.0, thump: 1.8, ..impact() };
    let out = render(&mut synth, storm, &[smash; 48], 660);
    assert!(out.iter().flatten().all(|x| x.abs() <= 0.841));
}

fn quiet_sea() -> Scene {
    Scene { sea: 0.0, surge: 0.0, breakers: 0.0, flow: 0.0, surface_pressure: 101_325.0, ..reference() }
}

#[test]
fn falling_sheet_delays_power_then_follows_the_head_and_clears_on_a_jump() {
    let mut s = quiet_sea();
    s.front.add(148. * DT, 1., 0.94, [1., 0., 0.]);
    let mut mix = Synth::default();
    let start = render(&mut mix, s, &[], 146);
    assert!(power(&start, 1) < 1e-13);
    let crest = render(&mut mix, s, &[], 120);
    assert!(power(&crest, 1) > 3. * power(&crest, 0));
    s.right[0] = -1.;
    let left = render(&mut mix, s, &[], 160);
    assert!(power(&left, 0) > 3. * power(&left, 1));
    assert!(power(&left, 0) > 1e-5);
    let jump = render(&mut mix, Scene { generation: 2, ..quiet_sea() }, &[], 360);
    assert!(power(&jump[BLOCK..], 0) < 1e-12);
}

#[test]
fn cover_cracks_during_a_thaw_then_settles_and_respects_pause() {
    let ice = Scene { cover: 1.0, stress: 0.2, plate_gain: 0.85, ..quiet_sea() };
    let thaw = Scene { cover: 0.0, ..ice };
    let mut synth = Synth::default();
    let sheet = render(&mut synth, ice, &[], 800);
    assert!(power(&sheet, 0) > 1.0e-7);
    let change = render(&mut synth, thaw, &[], 1);
    assert!(change.iter().flatten().all(|v| v.is_finite()));
    let after = render(&mut synth, thaw, &[], 2400);
    assert!(power(&after[..BLOCK * 2], 0) > power(&sheet, 0) * 2.0);
    assert!(power(&after[after.len() - RATE..], 0) < 1.0e-10);
    let paused = render(&mut Synth::default(), Scene { ambience: 0.0, ..ice }, &[], 900);
    assert_eq!(power(&paused, 0) + power(&paused, 1), 0.0);
}

#[test]
fn falling_rain_and_directional_spindrift_are_separate_from_contacts() {
    let mix = |scene| render(&mut Synth::default(), scene, &[], 600);
    let rain = Scene { rain: 1.0, ..quiet_sea() };
    let downpour = mix(rain);
    let drizzle = mix(Scene { rain: 0.2, ..rain });
    assert!(power(&downpour, 0) > power(&drizzle, 0) * 4.0);
    assert!(power(&drizzle, 0) > 1.0e-8);
    assert!(treble(&mix(Scene { immersion: 1.0, ..rain })) < 0.2 * treble(&downpour));
    let wind = Scene { spray: 0.9, spray_pan: -1.0, ..quiet_sea() };
    let jet = mix(wind);
    assert!(power(&jet, 0) > 3.0 * power(&jet, 1));
    let paused = mix(Scene { rain: 1.0, ambience: 0.0, ..wind });
    assert_eq!(power(&paused, 0) + power(&paused, 1), 0.0);
}

#[test]
fn skimming_wakes_entrain_fewer_large_bubbles_than_plunges() {
    let scene = Scene { ambience: 0.0, ..quiet_sea() };
    let mut skim = Synth::default();
    let mut plunge = Synth::default();
    let mut active = [0; 2];
    for i in 0..250 {
        for (k, synth) in [&mut skim, &mut plunge].into_iter().enumerate() {
            let hit = Splash { delay_s: 0.0, contact: if k == 0 { Contact::Skim } else { Contact::Impact }, ..impact() };
            let mut output = [[0.; 2]; BLOCK];
            let hits = std::slice::from_ref(&hit);
            synth.render(scene, if i % 20 == 0 { hits } else { &[] }, &mut output);
            active[k] += synth.foam.voices.iter().filter(|b| b.left > 0).count();
        }
    }
    assert!(active[0] > 0 && active[1] > 3 * active[0], "{active:?}");
}

#[test]
fn moving_ears_intercept_the_first_wavefront_or_outrun_it() {
    let sound = 340.0;
    let packet = |x, speed| wake::Arrival::first([x, 0., 0.], [speed, 0., 0.], [580., 0., 0.], sound, 0., 0.01);
    for speed in [0., 170., 340., 580.] {
        let (delay, range, _) = packet(34., speed).unwrap();
        assert!((delay as f64 - 34. / (sound + speed)).abs() < 1e-6);
        assert!((range - delay * sound as f32).abs() < 0.0001);
    }
    assert!((packet(-34., 170.).unwrap().0 - 0.2).abs() < 1e-6);
    assert!(packet(-34., 340.).is_none());
    assert!(packet(-34., 580.).is_none());
    let side = wake::Arrival::first([0., 12., 0.], [580., 0., 0.], [580., 0., 0.], sound, 0., 0.01);
    assert!(side.is_none());
}

#[test]
fn later_supersonic_packets_can_arrive_first_and_follow_camera_turns() {
    let packet = |distance: f64, age| {
        let (delay_s, _, arrival) = wake::Arrival::first(
            [distance, 0., 0.], [0.; 3], [-580., 0., 0.], 340., age, 0.01,
        ).unwrap();
        Splash { delay_s, gain: 0.3, contact: Contact::Fast(arrival), treble: 0.8, ..Splash::default() }
    };
    let old = packet(39.8, 0.01);
    let new = packet(34., 0.);
    assert!(new.delay_s < old.delay_s);
    let scene = Scene { ambience: 0.0, ..quiet_sea() };
    let mut synth = Synth::default();
    let direct = render(&mut synth, scene, &[old, new], 52);
    assert_eq!(power(&direct[..4800], 1), 0.);
    assert!(power(&direct, 1) > 4. * power(&direct, 0));
    let turned = render(&mut synth, Scene { right: [-1., 0., 0.], ..scene }, &[], 32);
    assert!(power(&turned[BLOCK..], 0) > 4. * power(&turned[BLOCK..], 1));
    let reset = render(&mut synth, Scene { generation: 2, ..scene }, &[], 32);
    assert_eq!(power(&reset[BLOCK..], 0) + power(&reset[BLOCK..], 1), 0.);
}

#[test]
fn splitting_a_pass_preserves_energy_and_keeps_impact_voices_free() {
    let scene = Scene { ambience: 0.0, ..quiet_sea() };
    let pass = |count| {
        let (_, _, arrival) = wake::Arrival::first(
            [0.; 3], [0.; 3], [580., 0., 0.], 340., 0., 1. / (60. * count as f64),
        ).unwrap();
        let hit = Splash { gain: 0.35, contact: Contact::Fast(arrival), treble: 0.74, ..Splash::default() };
        let mut synth = Synth::default();
        let mut samples = Vec::new();
        for i in 0..600 {
            let mut block = [[0.; 2]; BLOCK];
            let hits = [hit; 24];
            synth.render(scene, if i % 6 == 0 { &hits[..count] } else { &[] }, &mut block);
            samples.extend_from_slice(&block);
        }
        assert!(synth.voices.iter().all(|v| v.priority() == 0.0));
        let levels: Vec<_> = samples[BLOCK * 80..].chunks_exact(BLOCK * 10).map(|b| power(b, 0)).collect();
        let min = levels.iter().copied().fold(f32::MAX, f32::min);
        let max = levels.iter().copied().fold(0., f32::max);
        assert!(min > 1e-6 && max < 3. * min, "wake pumping: {min}..{max}");
        power(&samples, 0)
    };
    assert!((pass(1) / pass(24) - 1.0).abs() < 1e-4);
}

#[test]
fn broken_plate_starts_after_travel_and_keeps_the_impact_direction() {
    let scene = reference();
    let mut rng = Random(712069);
    let hit = Splash { breach: Some((5.7, 1.38)), ..impact() };
    let mut event = Voice::new(hit, scene.fluid);
    let mut output = Vec::new();
    for _ in 0..90 {
        let mut block = [[0.; 2]; BLOCK];
        event.add(&mut block, &mut rng, scene);
        output.extend(block);
    }
    let offset = (hit.delay_s * RATE as f32) as usize;
    assert!(output[..offset].iter().flatten().all(|&x| x == 0.));
    let mut rng = Random(712069);
    let mut ordinary = Voice::new(impact(), scene.fluid);
    let mut dry = Vec::new();
    for _ in 0..90 {
        let mut block = [[0.; 2]; BLOCK];
        ordinary.add(&mut block, &mut rng, scene);
        dry.extend(block);
    }
    let mut energy = [0.; 2];
    for (split, water) in output.iter().zip(dry).skip(offset).take(360) {
        for ch in 0..2 { energy[ch] += (split[ch] - water[ch]).powi(2); }
    }
    assert!(energy[1].is_finite() && energy[1] > 0.5 && energy[1] > 3. * energy[0], "{energy:?}");
}
