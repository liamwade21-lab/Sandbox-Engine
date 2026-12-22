use super::acoustics::{self, Echo, travel_secs};
use super::mixer::{Mixer, RATE};
use super::*;
use bevy::audio::{Decodable, Source};
use std::sync::OnceLock;

fn stream() -> WeatherStream {
    static BANK: OnceLock<Arc<Bank>> = OnceLock::new();
    WeatherStream { bank: BANK.get_or_init(|| Arc::new(Bank::load())).clone(), bus: Arc::default() }
}

fn controls() -> Mix {
    Mix { generation: 1, ambience: true, right: Vec3::X, forward: Vec3::NEG_Z, thunder: 0.24, ..default() }
}

fn strike(meters: f32, side: f32) -> Arrival {
    let ray = DVec3::new(side as f64, 0.24, -0.44).normalize() * meters as f64;
    let wave = Wavefront { seed: 710197, emitted: 0.0, points: [ray; 3] };
    acoustics::arrival(ray, 340.0, &wave, DVec3::ZERO, 0.0, &Surroundings::default(), 0.0)
}

fn take(mixer: &mut Mixer, seconds: f32) -> Vec<f32> {
    mixer.take((RATE as f32 * seconds) as usize * 2).collect()
}

fn power(x: &[f32]) -> f32 {
    x.iter().map(|s| s * s).sum::<f32>() / x.len() as f32
}

#[test]
fn distance_is_to_the_channel_and_uses_this_planets_air() {
    let p = DVec3::new(0.0, 6_378_123.0, 0.0);
    let wave = Wavefront {
        emitted: 103.0,
        seed: 5,
        points: [p + DVec3::new(680.0, 2500.0, 0.0), p + DVec3::new(680.0, -500.0, 0.0), p + DVec3::new(600.0, -700.0, 0.0)],
    };
    assert_eq!(wave.closest(p), DVec3::X * 680.0);
    assert_eq!(travel_secs(wave.closest(p), 340.0, DVec3::ZERO), 2.0);
    assert_eq!(travel_secs(wave.closest(p), 680.0, DVec3::ZERO), 1.0);
    assert!(travel_secs(wave.closest(p), 340.0, -DVec3::X * 10.0) < 2.0);
    assert!(travel_secs(wave.closest(p), 340.0, DVec3::X * 10.0) > 2.0);
    assert_eq!(travel_secs(wave.closest(p + DVec3::X * 340.0), 340.0, DVec3::ZERO), 1.0);
    assert_eq!(air_gain(0.0), 0.0);
    assert!(air_gain(500.0) > 0.0 && air_gain(500.0) < air_gain(101_325.0));
    assert!((elapsed(0.2, 9999.2) - 1.0).abs() < 1.0e-6);
}

#[test]
fn return_strokes_do_not_retrigger_and_far_storms_do_not_fill_the_queue() {
    let mut storm = Storm::default();
    let mut sample = WeatherSample::default();
    let mut f = probe::StormFlash {
        event: Vec4::new(0.27, 0.04, 199.0, 0.0),
        source: Vec4::new(300.0, 100.0, 80.0, 0.8),
        bend: Vec4::new(340.0, 100.0, 40.0, 0.0),
        tip: Vec4::new(500.0, 100.0, 10.0, 0.0),
    };
    for i in 0..6 {
        f.event.y = 0.04 + i as f32 * 0.09;
        sample.bolts[1] = f;
        storm.observe(sample, 900.0 + f.event.y as f64, DVec3::ONE, DVec3::ZERO, false);
    }
    assert_eq!(storm.pending.len(), 1);
    assert!((storm.pending[0].emitted - 900.032).abs() < 1.0e-6);
    sample.bolts[0] = f;
    storm.observe(sample, 901.0, DVec3::ONE, DVec3::ZERO, false);
    assert_eq!(storm.pending.len(), 2, "different slots may share an epoch");
    sample.bolts[0].event.z += 1.0;
    storm.observe(sample, 901.0, DVec3::ONE, DVec3::X * 700_000.0, true);
    assert_eq!(storm.pending.len(), 2);
    for j in 1..250 {
        sample.bolts[1].event.z = j as f32;
        storm.observe(sample, 901.0, DVec3::ONE, DVec3::ZERO, false);
    }
    assert_eq!(storm.pending.len(), 96);
}

#[test]
fn rain_reaches_the_right_surface_and_snow_has_no_splashes() {
    let rain = Vec4::X * 0.6;
    let land = layers(4.0, rain, 2.0, false, 0.0);
    let water = layers(4.0, rain, 2.0, true, 0.0);
    let high = layers(4.0, rain, 200.0, false, 0.0);
    let snow = layers(4.0, rain + Vec4::Y, 2.0, false, 0.0);
    assert!(land[4] > 0.0 && water[4] == 0.0 && water[5] > land[5]);
    assert_eq!(&high[4..], &[0.0, 0.0]);
    assert!(high[3] < land[3] && high[3] > 0.0);
    assert_eq!(&snow[3..], &[0.0, 0.0, 0.0]);
    assert!(snow[2] > land[2]);
    assert!(layers(12.0, Vec4::W, 2.0, false, 0.0)[2] > snow[2]);
    assert_eq!(layers(0.0, Vec4::W * 0.007, 1.0, false, 0.0), [0.0; 6]);
    assert_eq!(layers(0.0, Vec4::W + Vec4::X, 1.0, false, 0.0)[2], 0.0);
    assert_eq!(layers(0.0, Vec4::ZERO, 0.0, false, 0.0), [0.0; 6]);
}

#[test]
fn direct_path_turns_with_the_listener_and_distance_softens_it() {
    let s = stream();
    assert!(s.bank.valid());
    let mut mixer = s.decoder();
    assert_eq!(mixer.sample_rate().get(), 48000);
    assert_eq!(mixer.channels().get(), 2);
    let mut a = strike(450.0, 1.0);
    a.delay = 0.08;
    s.bus.send(controls(), &[a]);
    let quiet = take(&mut mixer, 0.079);
    assert_eq!(power(&quiet), 0.0, "no sound before the wave arrives");
    let near = take(&mut mixer, 0.6);
    let balance = |x: &[f32]| x.chunks_exact(2).map(|p| p[1] * p[1]).sum::<f32>() / x.chunks_exact(2).map(|p| p[0] * p[0]).sum::<f32>();
    assert!(balance(&near) > 1.9);
    s.bus.send(Mix { right: Vec3::NEG_X, ..controls() }, &[]);
    assert!(balance(&take(&mut mixer, 0.5)) < 0.63);
    let mut mixer = s.decoder();
    s.bus.send(controls(), &[strike(13_000.0, 1.0)]);
    let distant = take(&mut mixer, 0.6);
    let brightness = |v: &[f32]| v.windows(3).map(|w| (w[2] - w[0]).powi(2)).sum::<f32>() / (power(v) * v.len() as f32);
    assert!(power(&near) > power(&distant) * 3.0 && power(&distant) > 1e-7);
    assert!(brightness(&near) > brightness(&distant) * 1.6);
}

#[test]
fn far_ear_lags_and_blocked_strikes_are_quieter() {
    let s = stream();
    let hear = |side: f32, blocked| {
        let mut m = s.decoder();
        let a = Arrival { dir: Vec3::X * side, blocked, echoes: [Echo::default(); 2], ..strike(500.0, side) };
        s.bus.send(controls(), &[a]);
        take(&mut m, 0.24)
    };
    let right = hear(1.0, 0.0);
    let first = |ear: usize| right.chunks_exact(2).position(|p| p[ear] != 0.0).unwrap();
    assert_eq!(first(0) - first(1), 30);
    let left = hear(-1.0, 0.0);
    for (r, l) in right.chunks_exact(2).zip(left.chunks_exact(2)).take(RATE / 40) {
        assert_eq!(r[0], l[1]);
        assert_eq!(r[1], l[0]);
    }
    assert!(power(&hear(1.0, 1.0)) < power(&right) * 0.25);
}

#[test]
fn rain_has_its_own_room_sound_and_independent_mute() {
    let s = stream();
    let mut m = s.decoder();
    let wet = Mix { enclosure: 1.0, levels: [0.0, 0.0, 0.0, 0.14, 0.22, 0.0], ..controls() };
    let a = strike(700.0, 0.0);
    s.bus.send(wet, &[a]);
    take(&mut m, 0.7);
    let no_thunder = Mix { thunder: 0.0, ..wet };
    s.bus.send(no_thunder, &[]);
    take(&mut m, 0.07);
    let rain = take(&mut m, 0.6);
    assert!(power(&rain) > 0.000005);
    let mute = Mix { levels: [0.0; 6], ambience: false, ..no_thunder };
    s.bus.send(mute, &[]);
    take(&mut m, 0.04);
    assert_eq!(power(&take(&mut m, 0.4)), 0.0);
    s.bus.send(Mix { thunder: 0.24, ..mute }, &[a]);
    assert!(power(&take(&mut m, 0.55)) > power(&rain));
    let mut dry = s.decoder();
    s.bus.send(Mix { enclosure: 0.0, ..no_thunder }, &[]);
    take(&mut dry, 0.77);
    let open = take(&mut dry, 0.6);
    let difference: Vec<f32> = rain.iter().zip(open).map(|(a, b)| a - b).collect();
    assert!(power(&difference) > power(&rain) * 0.001);
}

#[test]
fn late_field_is_stereo_stable_and_longer_between_walls() {
    let impulse = |enclosure| {
        let mut tail = reverb::Tail::default();
        tail.set(enclosure, 0.25, 0.0);
        (0..RATE * 6).map(|i| tail.step(if i == 0 { 1.0 } else { 0.0 })).collect::<Vec<_>>()
    };
    let open = impulse(0.0);
    let city = impulse(1.0);
    let energy = |x: &[[f32; 2]]| x.iter().map(|s| s[0] * s[0] + s[1] * s[1]).sum::<f32>();
    assert_eq!(energy(&city[..RATE / 40]), 0.0);
    assert!(energy(&city[RATE..RATE * 2]) > energy(&open[RATE..RATE * 2]) * 10.0);
    assert!(energy(&city[RATE * 4..]) < energy(&city[..RATE]) * 1e-5);
    assert!(city.iter().any(|s| s[0] != s[1]));
    assert!(city.iter().flatten().all(|x| x.is_finite() && x.abs() < 1.0));
}

#[test]
fn switches_pause_jump_and_high_voice_counts_are_safe() {
    let stream = stream();
    let mut mixer = stream.decoder();
    let mut mix = Mix { levels: [0.8; 6], enclosure: 0.9, thunder: 1.0, ..controls() };
    let mut a = strike(90.0, -0.5);
    a.echoes = [Echo { dir: Vec3::X, gain: 0.45, delay: 0.14 }; 2];
    for _ in 0..4 {
        stream.bus.send(mix, &[a; 8]);
        let stress = take(&mut mixer, 0.28);
        assert!(stress.iter().all(|x| x.is_finite() && x.abs() <= 0.881));
    }
    mix.held = true;
    stream.bus.send(mix, &[]);
    take(&mut mixer, 0.1);
    assert_eq!(power(&take(&mut mixer, 0.15)), 0.0);
    mix.held = false;
    stream.bus.send(mix, &[]);
    assert!(power(&take(&mut mixer, 0.24)) > 0.0001);
    stream.bus.send(Mix { generation: 2, ..default() }, &[]);
    take(&mut mixer, 0.04);
    assert_eq!(power(&take(&mut mixer, 0.3)), 0.0, "no echo from the old planet");
    stream.bus.send(controls(), &[a]);
    take(&mut mixer, 0.16);
    stream.bus.send(Mix { thunder: 0.0, ..controls() }, &[]);
    take(&mut mixer, 0.07);
    assert_eq!(power(&take(&mut mixer, 0.22)), 0.0);
}

// Actual rodio output. Pitch and echoes must stay inside the source, including
// during overlapping peals on devices that use high output rates.
#[test]
fn overlapping_peals_reach_standard_and_high_rate_devices() {
    use bevy::audio::{ChannelCount, SampleRate};
    for rate in [44_100, 48_000, 96_000, 176_400, 192_000] {
        let s = stream();
        let (mix, mut out) = rodio::mixer::mixer(ChannelCount::new(2).unwrap(), SampleRate::new(rate).unwrap());
        let player = rodio::Player::connect_new(&mix);
        player.append(s.decoder());
        // Rodio connects the player while its queue is still empty. Let that
        // first silent span go by, then measure the running source itself.
        s.bus.send(controls(), &[]);
        assert!(out.by_ref().take(rate as usize / 5).all(|x| x == 0.0));
        let before = s.bus.frames.load(Ordering::Relaxed);
        assert!((2_400..=4_992).contains(&before), "startup at {rate} Hz consumed {before} source frames");
        let mut peals = [strike(670.0, 0.76); 8];
        for (i, p) in peals.iter_mut().enumerate() {
            p.seed += i as u32 * 7919;
            p.range_m += i as f32 * 970.0;
            p.delay = 0.03 * i as f32;
        }
        s.bus.send(Mix { enclosure: 0.9, ..controls() }, &peals);
        let audio: Vec<_> = out.take(rate as usize).collect();
        assert_eq!(audio.len(), rate as usize);
        assert!(power(&audio) > 1.0e-5 && audio.iter().all(|s| s.is_finite() && s.abs() <= 0.881));
        let count = s.bus.frames.load(Ordering::Relaxed) - before;
        assert!(count.abs_diff(24_000) <= 128, "source advanced {count} frames in 0.5 seconds at {rate} Hz");
    }
}

// Every decoded clip is shorter than 32 seconds. Exercise both ear positions
// across their seams, even for rare layers like rain on water.
#[test]
fn each_ambient_layer_wraps_without_dropouts() {
    let s = stream();
    for layer in 0..6 {
        let mut settings = controls();
        settings.levels[layer] = 0.25;
        s.bus.send(settings, &[]);
        let mut m = s.decoder();
        let mut last = [0.0; 2];
        for _ in 0..33 {
            let mut sum = [0.0; 2];
            for _ in 0..RATE {
                for ear in 0..2 {
                    let sample = m.next().unwrap();
                    assert!((last[ear] - sample).abs() < 0.32, "hard step in layer {layer}");
                    sum[ear] += sample * sample;
                    last[ear] = sample;
                }
            }
            assert!(sum.iter().all(|p| *p > 1e-7 * RATE as f32), "silent patch in layer {layer}");
        }
    }
}

/// Exercise the actual stereo source from a light breeze through a storm and snow.
/// SE_WEATHER_MIX_F32 is a developer audition file (stereo float, 48 kHz).
#[test]
fn complete_weather_mix_changes_with_the_storm_and_surface() {
    let stream = stream();
    let mut mixer = stream.decoder();
    let mut samples = Vec::with_capacity(RATE * 2 * 40);
    let start = std::time::Instant::now();
    for i in 0..40 {
        let wind = match i {
            0..=3 => 5.5,
            4..=8 => 8.0,
            9..=26 => 10.0,
            27..=32 => 7.0,
            _ => 5.5,
        };
        let water = (27..=32).contains(&i);
        let precipitation = match i {
            0..=1 => Vec4::ZERO,
            2..=8 => Vec4::X * (i - 1) as f32 * 0.065,
            9..=19 => Vec4::X * 0.74,
            20..=26 => Vec4::X * 0.49,
            27..=32 => Vec4::X * 0.58,
            33..=37 => Vec4::new(0.84, 1.0, 0.0, 0.0),
            _ => Vec4::ZERO,
        };
        let enclosure = if (16..25).contains(&i) { 0.75 } else { 0.09 };
        let settings =
            Mix { levels: layers(wind, precipitation, 2.0, water, enclosure).map(|g| g * 0.24), enclosure, wind_side: -0.32, ..controls() };
        let event = match i {
            4 => Some(strike(8700.0, -1.0)),
            11 => Some(Arrival { seed: 0x741ccfa0, ..strike(3050.0, 0.83) }),
            17 => Some(Arrival { seed: 0xeac73490, ..strike(435.0, -0.56) }),
            23 => Some(Arrival { seed: 0x7b30536a, ..strike(5700.0, 0.48) }),
            _ => None,
        };
        stream.bus.send(settings, event.as_slice());
        samples.extend(mixer.by_ref().take(RATE * 2));
    }
    eprintln!(
        "40 seconds of stereo weather in {:.1} ms, peak {:.4}",
        start.elapsed().as_secs_f64() * 1000.0,
        samples.iter().map(|f| f.abs()).fold(0.0_f32, f32::max)
    );
    assert!(samples.iter().all(|x| x.is_finite() && x.abs() <= 0.88));
    assert!(samples.chunks_exact(RATE * 2).all(|s| power(s) > 1.0e-7));
    if let Some(file) = std::env::var_os("SE_WEATHER_MIX_F32") {
        std::fs::write(file, bytemuck::cast_slice(&samples)).unwrap();
    }
}
