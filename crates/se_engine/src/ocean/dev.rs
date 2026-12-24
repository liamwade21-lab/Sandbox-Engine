//! Script controls for repeatable captures. None persisted to a player profile.
use super::*;

#[derive(Resource, Default)]
pub(super) struct Controls {
    wind: Option<(f64, f64)>,
    prevailing: Option<(Entity, DVec3, DVec3)>,
    pub temperature: Option<f32>,
    pub rain: Option<f32>,
    pub impact: Option<(f64, f64)>,
    glide: Option<Glide>,
    report: bool,
    frames: u32,
}

impl Controls {
    // An imposed wind is set by compass once. Carry it along the flight
    // instead of reversing the test weather when crossing a pole. Adopt a
    // new local heading after a teleport or a change of planet.
    pub(super) fn imposed_wind(&mut self, entity: Entity, basis: &Basis) -> Option<DVec3> {
        let (speed, heading) = self.wind?;
        let up = basis.up;
        let direction = match self.prevailing {
            Some((body, from, dir)) if body == entity && from.dot(up) > 0.998 => {
                basis.transport(from, dir)
            }
            _ => basis.east * heading.sin() + basis.north * heading.cos(),
        };
        self.prevailing = Some((entity, up, direction));
        Some(direction * speed)
    }
}

pub(crate) fn dev_command(world: &mut World, arg: &str) {
    if let Some(rest) = arg.strip_prefix("transect") {
        return transect(world, rest);
    }
    if let Some(rest) = arg.strip_prefix("discover") {
        return discover(world, rest);
    }
    if let Some(rest) = arg.strip_prefix("glide ") {
        let path = Glide::begin(world, rest);
        if path.is_none() && rest != "off" {
            warn!("ocean glide: need a sea and FRAMES FORWARD_M END_HEIGHT_M END_PITCH [TURN_DEG RIGHT_M]");
        }
        world.resource_mut::<Controls>().glide = path;
        return;
    }
    if let Some(rest) = arg.strip_prefix("seek ") {
        world.resource_mut::<Controls>().glide = None;
        return seek(world, rest);
    }
    if let Some(rest) = arg.strip_prefix("sequence ") {
        return world.resource_mut::<Sequence>().start(rest);
    }
    let mut it = arg.split_whitespace().skip(1);
    let mut control = world.resource_mut::<Controls>();
    let mut number = || it.next()?.parse::<f64>().ok().filter(|v| v.is_finite());
    match arg.split_whitespace().next().unwrap_or("state") {
        "state" => control.report = true,
        "natural" => *control = default(),
        "wind" => {
            let mut parts = arg.split_whitespace().skip(1).filter_map(|s| s.parse::<f64>().ok().filter(|v| v.is_finite()));
            control.prevailing = None;
            control.wind = parts.next().map(|speed| (speed.clamp(0., 80.), parts.next().unwrap_or(45.).to_radians()));
        }
        "rain" => { control.rain = number().map(|v| v.clamp(0., 1.) as f32); }
        "kelvin" => { control.temperature = number().map(|t| t.clamp(2., 1900.) as f32); }
        "impact" => { control.impact = Some((number().unwrap_or(50.).clamp(1., 100000.),
            number().unwrap_or(0.).clamp(0., 750.))); }
        _ => warn!("ocean: state | transect [DEG RADIUS_M] | wind MPS [DEG] | kelvin K | rain FRACTION | impact MPS [DISTANCE] | natural | discover [STARS] | seek sea/shore/here/sun/opposite [M PITCH HEADING] | glide FRAMES FORWARD_M HEIGHT_M PITCH [TURN RIGHT_M] | sequence FRAMES STEP NEW_FOLDER"),
    }
}

fn tracing() -> bool {
    static TRACE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *TRACE.get_or_init(|| std::env::var("SE_OCEAN_TRACE").as_deref() == Ok("1"))
}

pub(super) fn report(control: &mut Controls, ear: &Listener, sea: &State, ground: Option<f64>, sample: Option<Sample>, visible_share: f32, mean_k: f32) {
    let trace = tracing();
    if trace {
        for t in &ear.trails {
            info!("ocean bubbles: speed {:.2} start {:.3} end {:.3} length {:.3} width {:.4} strength {:.3} life {:.3}",
                t.speed, t.start_depth, t.end_depth, t.length, t.width, t.strength, t.lifetime);
        }
        // Log only contacts accepted by the pressure pool. The frame total
        // alone cannot distinguish a bullet, a wading step and an explosion.
        for event in ear.events.iter().filter(|e| e.hit.kind != Kind::Wake) {
            let e = event.hit;
            if let Some((r, h)) = event.breach {
                info!("ocean fracture: radius {:.3} m plate {:.3} m", r, h);
            }
            let radial = e.velocity.dot(e.point.normalize_or_zero());
            info!("ocean contact: {:?} speed {:.3} radial {:.3} mass {:.5} radius {:.5}",
                e.kind, e.velocity.length(), radial, e.mass_kg, e.radius_m);
        }
    }
    control.frames = control.frames.wrapping_add(1);
    if !control.report && !(trace && (control.frames % 120 == 1 || ear.events.iter().any(|e| e.hit.kind != Kind::Wake))) { return; }
    control.report = false;
    let l = sea.liquid;
    let compass = Basis::new(sea.basis.origin);
    let d = compass.up;
    let tide = sea.tide.level(d);
    let (swell, age, reach, direction) = sea.waves.arriving();
    let (z, f) = sea.field(ground.unwrap_or(-1.), sea.basis.origin, 0.);
    let fronts = &ear.rollers;
    let fall = fronts.iter().map(|r| r.fall).fold(0., f32::max);
    info!("ocean: {:?} seed {} lat {:.6} lon {:.6} g {:.3} K {:.2} rho {:.2} mu {:.7} n {:.4} ice {:.3} gas {:.3} water {:.3} hc {:.3} wind {:.3} storm {:.3} Hs {:.3} peak {:.2} slope {:.3} sigma {:.3} break {:.3} tide {:.4} range {:.4} sources {} level {:.4} flow {:.3} vz {:.3} foam {:.2} bed {:.3} column {:.3} eye {:.3} pressure {:.1} rings {} hits {} coast {} swash {:.3} wetness {:.2} fetch {:.0} exposure {:.3} fresh_wake {} forcing {:.4} permanent {:.4} admittance {:.4} star {:.4} rain {:.4} display {:.3} rollers {} fall {:.3} foam_seconds {:.3} arriving {:.4} age_h {:.3} path_km {:.1} bearing {:.1} coherence {:.3} holes {} opening {} pore_m {:.4} dry_half_s {:.1} flood_m {:.4} stain {:.4} mean_k {:.2} freeze_k {:.2} boil_k {:.2}",
        ear.body, l.seed, d.y.asin().to_degrees(), (-d.z).atan2(d.x).to_degrees(),
        sea.gravity, l.temperature_k, l.density_kg_m3, l.viscosity_pa_s, l.ior, l.ice, l.vapor, l.water, l.hydrocarbon,
        sea.wind.length(), sea.storm, sea.waves.hs, sea.waves.peak, sea.waves.steepness, sea.waves.compression, sea.waves.cutoff, tide, sea.tide.range, sea.tide.sources, z, sea.current.length(),
        f.rise, f.foam, ground.unwrap_or(f64::NAN), sample.map_or(0., |v| v.column_m), ear.height_m,
        sample.map_or(l.pressure_pa, |s| s.pressure_pa), sea.pulses.len(), ear.events.len(), !sea.coast.texels().is_empty(), sea.coast.sample(Vec2::ZERO).w, sea.coast.sample(Vec2::ZERO).z, sea.waves.fetch_m(), sea.waves.exposure(),
        sea.pulses.iter().filter(|p| p.trail_m > 0. && p.age < 0.10).count(),
        sea.tide.unconstrained, sea.tide.permanent, sea.tide.response, ear.light.sun_intensity, sea.precipitation, visible_share,
        fronts.len(), fall, sea.foam_seconds(), swell, age / 3600., reach / 1000.,
        direction.dot(compass.east).atan2(direction.dot(compass.north)).to_degrees(),
        direction.length(), sea.fractures.len(), sea.fractures.open(sea.basis.origin),
        sea.exposure.uniform[0].x, sea.exposure.uniform[0].y, sea.exposure.uniform[0].w, sea.exposure.uniform[0].z,
        mean_k, l.freeze_k, l.boil_k);
    if sea.precipitation > 0.001 { info!("ocean rain: {:.3}", sea.precipitation); }
}

// Sample the same query as props and swimmers every metre along a
// horizontal line. A missing cell must not look like a dry bank.
fn transect(world: &World, args: &str) {
    let Some(e) = world.resource::<Active>().0 else { warn!("ocean transect: no ocean"); return };
    let Some(body) = world.get::<SystemBody>(e) else { return };
    let Some(terrain) = world.get::<Terrain>(e) else { return };
    let Some(sea) = terrain.sea.as_deref() else { return };
    let mut inputs = args.split_whitespace().filter_map(|s| s.parse::<f64>().ok().filter(|v| v.is_finite()));
    let deg = inputs.next().unwrap_or(0.);
    let limit = inputs.next().unwrap_or(43.).round().clamp(1., 128.) as i32;
    let f = Basis::new(sea.basis.origin);
    let (s, c) = deg.to_radians().sin_cos();
    let across = f.east * s + f.north * c;
    let along = f.up.cross(across);
    info!("ocean transect: heading {deg:.2} radius {limit} m");
    for i in -limit..=limit {
        let dir = (f.origin + across * i as f64).normalize();
        let Some(z) = terrain.ground_height(dir) else {
            info!("ocean bank: metre {i} unloaded");
            continue;
        };
        let tide = sea.tide.level(dir);
        let level = body.to_shape(dir * body.radius_m) + body.to_drawn(dir * tide);
        let bed = (z - tide) * body.to_drawn(dir).length();
        let Some(p) = sample(body, terrain, level) else {
            info!("ocean bank: metre {i} bed {bed:.4} dry");
            continue;
        };
        let w = sea.coast.sample(sea.basis.project(across).as_vec2() * i as f32);
        info!("ocean bank: metre {i} bed {bed:.4} column {:.4} eta {:.4} across {:.4} along {:.4} grid {:.3}",
            p.column_m, p.depth_m, p.velocity_mps.dot(across), p.velocity_mps.dot(along), w.w);
    }
}

/// Bounded scripted search for test worlds in the surrounding galaxy.
/// Use the same generator as the browser. Do not load or edit the catalog.
/// The summary uses the completed planetary climate. The actual visit
/// also applies local thermodynamics and weather.
fn discover(world: &World, args: &str) {
    use crate::procstars::{ProcStarField, ScanLevels};
    let Some(field) = world.get_resource::<ProcStarField>() else { return };
    let count = args.trim().parse::<usize>().unwrap_or(40).clamp(1, 512);
    let center = world.resource::<FlyCamera>().pos.to_parsecs();
    let stars = field.scan().stars_within(center, 125., count, ScanLevels::All, &|_| true);
    let tables = world.resource::<SeData>().catalog.climate.as_ref();
    let mut found = 0;
    for (pos, star) in &stars {
        let (system, _) = crate::star_search::completed_system(star, *pos, tables);
        for obj in system.bodies.iter().filter(|obj| obj.has_ocean) {
            let gravity = 9.81 * obj.mass_me * (6371. / obj.radius_km.max(1.)).powi(2);
            info!("ocean candidate: rs {}; select {}; radius {:.0} g {:.3} K {:.1} atm {:.3} {}",
                star.name, obj.name, obj.radius_km, gravity, obj.t_surf_k, obj.pressure_atm, obj.class_desc);
            found += 1;
        }
    }
    info!("ocean discover: {found} candidate worlds in {} procedural systems", stars.len());
}

/// Reproducible flythrough for comparing surface crossings, horizon levels
/// and floating origins. The track and gaze are transported on a great circle
/// in body space. No keys, overrides, persisted camera or player files.
struct Glide {
    body: Entity,
    tick: u32,
    length: u32,
    up: DVec3,
    forward: DVec3,
    axis: DVec3,
    arc: f64,
    height: [f64; 2],
    pitch: [f64; 2],
    yaw: f64,
}

impl Glide {
    fn begin(world: &World, args: &str) -> Option<Self> {
        let entity = world.resource::<Active>().0?;
        let body = world.get::<SystemBody>(entity)?;
        let water = world.get::<Terrain>(entity)?.sea.as_deref()?;
        let cam = world.resource::<FlyCamera>();
        let point = body.from_shape(bound_point(cam, body, None));
        let up = point.try_normalize()?;
        let face = body.orient.inverse() * (cam.rot * DVec3::NEG_Z);
        let forward = (face - up * face.dot(up)).normalize_or(water.basis.north);
        let right = forward.cross(up);
        let start = point.length() - body.radius_m - water.tide.level(up);
        let mut s = args.split_whitespace();
        let length = s.next()?.parse::<u32>().ok()?.clamp(1, 36000);
        let mut next = || s.next()?.parse::<f64>().ok().filter(|v| v.is_finite());
        let along = next()?.clamp(-1e7, 1e7);
        let end = next()?.clamp(-1e5, 1e7);
        let pitch = next()?.clamp(-89.99, 89.99).to_radians();
        let yaw = next().unwrap_or(0.).clamp(-720., 720.).to_radians();
        let sideways = next().unwrap_or(0.).clamp(-1e7, 1e7);
        let track = forward * along + right * sideways;
        Some(Self {
            body: entity, tick: 0, length, up, forward, arc: track.length() / body.radius_m,
            axis: up.cross(track).normalize_or(right),
            height: [start, end], pitch: [face.dot(up).clamp(-1., 1.).asin(), pitch], yaw,
        })
    }

    fn pose(&self) -> (DVec3, DVec3, f64) {
        let u = f64::from(self.tick) / f64::from(self.length);
        // Ease pitch and altitude through both ends while retaining some
        // forward velocity. This also works for a completely vertical dive.
        let t = u * u * (3. - 2. * u);
        let rotation = bevy::math::DQuat::from_axis_angle(self.axis, self.arc * (u * 0.72 + t * 0.28));
        let up = rotation * self.up;
        let heading = bevy::math::DQuat::from_axis_angle(up, -self.yaw * t) * (rotation * self.forward);
        let angle = self.pitch[0] + t * (self.pitch[1] - self.pitch[0]);
        let h = self.height[0] + t * (self.height[1] - self.height[0]);
        (up, heading * angle.cos() + up * angle.sin(), h)
    }
}

pub(super) fn gliding(controls: Res<Controls>) -> bool {
    controls.glide.is_some()
}

pub(super) fn move_glide(
    mut controls: ResMut<Controls>, mut cam: ResMut<FlyCamera>, active: Res<Active>,
    hold: Res<crate::camera::FlightHold>, mods: Res<crate::mods::ModControl>,
    bodies: Query<(&SystemBody, &Terrain)>,
) {
    let Some(mut glide) = controls.glide.take() else { return };
    if hold.0 || mods.hero || mods.walker || mods.pilot || cam.travel.is_some()
        || active.0 != Some(glide.body) { return; }
    let Ok((body, terrain)) = bodies.get(glide.body) else { return };
    let Some(water) = terrain.sea.as_ref() else { return };
    if body.gone || cam.follow.as_ref().is_none_or(|f| f.target != body.obj) { return; }
    glide.tick += 1;
    let (up, face, h) = glide.pose();
    let point = up * (body.radius_m + water.tide.level(up) + h);
    cam.pos = body.pos.offset_m(body.orient * body.to_shape(point));
    cam.rot = crate::camera::look_rotation(body.orient * face, body.orient * up);
    cam.velocity = DVec3::ZERO;
    cam.hold_agl = None;
    cam.follow = Some(crate::camera::Follow::automatic(body.obj, body.pos, body.orient));
    if glide.tick < glide.length {
        controls.glide = Some(glide);
    } else {
        info!("ocean glide: complete, {:.2} m, {:.6} {:.6}", h,
            up.y.asin().to_degrees(), (-up.z).atan2(up.x).to_degrees());
    }
}

/// The same Bevy screenshot path as 'shot'. Allocate a fresh directory so a
/// retry can never overwrite an older recording. Only active during a script.
#[derive(Resource, Default)]
pub(super) struct Sequence {
    folder: std::path::PathBuf,
    step: u32,
    frames: u32,
    tick: u32,
}

impl Sequence {
    pub(super) fn audio_span(&self) -> Option<u32> {
        (self.tick == 0 && self.frames > 0).then_some(self.frames * self.step)
    }

    fn start(&mut self, rest: &str) {
        if self.frames > 0 {
            warn!("ocean: finish the current capture first");
            return;
        }
        let mut parts = rest.trim().splitn(3, ' ');
        let frames = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
        let step = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
        let dest = parts.next().unwrap_or("").trim();
        if !(1..=3600).contains(&frames) || !(1..=240).contains(&step) || dest.is_empty() {
            warn!("ocean sequence FRAMES (1..3600) STEP (1..240) NEW_FOLDER");
            return;
        }
        if let Err(e) = std::fs::create_dir(dest) {
            warn!("ocean: cannot create sequence folder {dest}: {e}");
            return;
        }
        *self = Self { folder: dest.into(), step, frames, tick: 0 };
        info!("ocean: capturing {frames} frames, stride {step}, in {dest}");
    }
}

pub(super) fn capture_sequence(
    mut commands: Commands, mut seq: ResMut<Sequence>, active: Res<Active>,
    worlds: Query<&Terrain>, ear: Res<Listener>, sim: Res<SimTime>,
) {
    use bevy::render::view::screenshot::{Screenshot, save_to_disk};
    if seq.frames == 0 { return; }
    if seq.tick.is_multiple_of(seq.step) {
        let index = seq.tick / seq.step;
        // Log at screenshot scheduling time, not on asynchronous image
        // completion. Retain the six tide coefficients for checking the
        // level away from the eye without another orbit integration.
        if tracing() && let Some(t) = active.0.and_then(|e| worlds.get(e).ok())
            && let Some(sea) = t.sea.as_deref() {
            let [a, b] = sea.tide.coefficients();
            let d = sea.basis.up;
            info!("ocean frame: {index} jd {:.10} seed {} tide {:.6} tensor {:.6} {:.6} {:.6} {:.6} {:.6} {:.6} eye {:.4} Hs {:.4} mesh {:.4} rings {}",
                sim.jd, sea.liquid.seed, sea.tide.level(d), a.x, a.y, a.z, b.x, b.y, b.z,
                ear.height_m, sea.waves.hs, sea.mesh_detail, sea.pulses.len());
        }
        let path = seq.folder.join(format!("{index:05}.png"));
        commands.spawn(Screenshot::primary_window()).observe(save_to_disk(path));
        seq.frames -= 1;
    }
    seq.tick += 1;
}

/// Position a capture over resident terrain with no external location table.
/// This is a one-shot request. The `here` option also resets height after
/// refining terrain, e.g. an initially dry coarse cell over a narrow lake.
fn seek(world: &mut World, args: &str) {
    use crate::camera::{Follow, look_rotation};
    let mut it = args.split_whitespace();
    let mode = it.next().unwrap_or("here");
    if !matches!(mode, "here" | "shore" | "sea" | "sun" | "opposite") {
        warn!("ocean seek here/sea/shore/sun/opposite [height_m pitch_deg heading_deg]");
        return;
    }
    let mut value = || it.next()?.parse::<f64>().ok().filter(|v| v.is_finite());
    let requested_height = value();
    let pitch = value().unwrap_or(-11.).clamp(-89.9, 89.9).to_radians();
    let heading = value().map(f64::to_radians);
    let Some(entity) = world.resource::<Active>().0 else { warn!("ocean seek: no active body"); return };
    let (Some(body), Some(terrain), Some(light)) = (
        world.get::<SystemBody>(entity), world.get::<Terrain>(entity), world.get::<BodyLighting>(entity))
    else { return };
    let Some(sea) = terrain.sea.as_ref() else { return };
    // A scouting view with enough coverage to find small, rare seas
    // before descending. The sun can be on either side of a generated moon.
    let orbit = matches!(mode, "sun" | "opposite");
    let height = requested_height.unwrap_or(if orbit { 0.78 * body.radius_m } else { 4. })
        .clamp(-100000., (1.5 * body.radius_m).clamp(100000., 34_000_000.));
    let pitch = if orbit && requested_height.is_none() { -89.9_f64.to_radians() } else { pitch };
    let compass = Basis::new(sea.basis.origin);
    let start = compass.up;
    let sun = body.orient.inverse() * light.sun_dir.as_dvec3();
    let (dir, toward) = match mode {
        "here" => (start, compass.north),
        "sun" => (sun.normalize_or(start), compass.north),
        "opposite" => (-start, compass.north),
        _ => {
            // Follow the same coast down through successive terrain levels.
            // Global scoring alone jumps between unrelated bays as new tiles
            // arrive. Close in, include resolved relief and tidal elevation.
            let nearby = if mode == "shore" {
                terrain.nearest_shore(start, body.radius_m, 0.75)
            } else { None };
            let Some(pair) = nearby.or_else(|| survey(terrain, sea, start, sun, mode == "shore")) else {
                warn!("ocean seek: no loaded {mode} on this hemisphere"); return;
            };
            pair
        }
    };
    let normal = Basis::new(dir * body.radius_m);
    let toward = if mode == "shore" && heading.is_none() {
        // Point across the beach instead of along a tile edge. Integrate
        // depth over a fan so a single boulder cannot reverse the camera.
        let mut gradient = DVec3::ZERO;
        for i in 0..16 {
            let a = i as f64 * std::f64::consts::TAU / 16.;
            let axis = normal.east * a.cos() + normal.north * a.sin();
            for dist in [5., 24., 100.] {
                let r = dist * (height.abs() / 12.).clamp(1., 100.);
                let d = (normal.origin + axis * r).normalize();
                if let Some(z) = terrain.ground_height(d) {
                    gradient += axis * ((sea.tide.level(d) - z) / r).clamp(-0.25, 0.25);
                }
            }
        }
        gradient.normalize_or(toward)
    } else { toward };
    let fwd_h = match heading {
        Some(h) => normal.east * h.sin() + normal.north * h.cos(),
        None => (toward - dir * dir.dot(toward)).normalize_or(normal.north),
    };
    let level = sea.tide.level(dir);
    let pos = body.pos.offset_m(body.orient * body.to_shape(dir * (body.radius_m + level + height)));
    let rot = look_rotation(body.orient * (fwd_h * pitch.cos() + dir * pitch.sin()), body.orient * dir);
    let follow = Follow::automatic(body.obj, body.pos, body.orient);
    info!("ocean seek: {mode} {:.7} {:.7}, mean {:.3} m, height {height:.2} m, ground {:?}, sun {:.3}",
        dir.y.asin().to_degrees(), (-dir.z).atan2(dir.x).to_degrees(), level, terrain.ground_height(dir), sun.dot(dir));
    let mut cam = world.resource_mut::<FlyCamera>();
    cam.hold_agl = None;
    cam.velocity = DVec3::ZERO;
    cam.follow = Some(follow);
    cam.pos = pos;
    cam.rot = rot;
}

fn survey(t: &Terrain, sea: &State, start: DVec3, sun: DVec3, shore: bool) -> Option<(DVec3, DVec3)> {
    use crate::terrain::GRID;
    let mut best = f64::NEG_INFINITY;
    let mut site = None;
    for tile in t.drawn_nodes() {
        let Some(h) = t.node_grid(tile) else { continue };
        let (u, v, span) = tile.uv_rect();
        let step = span / (GRID - 1) as f64;
        let at = |x: usize, y: usize| tile.face.uv_to_dir(u + step * x as f64, v + step * y as f64);
        // An inexpensive local level test rejects dry and fully submerged cells.
        let tide = sea.tide.level(at(GRID / 2, GRID / 2));
        let stride = if shore || t.drawn_nodes().len() < 350 { 1 } else { 2 };
        for y in (0..GRID - 1).step_by(stride) {
            for x in (0..GRID - 1).step_by(stride) {
                let i = y * GRID + x;
                let z = h[i] as f64 - tide;
                if !shore {
                    if z > -4. { continue; }
                    let d = at(x, y);
                    let score = 1.2 * start.dot(d) + sun.dot(d) + 0.14 * (-z / 250.).min(1.);
                    if score > best { best = score; site = Some((d, sun)); }
                    continue;
                }
                for (j, dx, dy) in [(i + 1, 1, 0), (i + GRID, 0, 1)] {
                    let other = h[j] as f64 - tide;
                    if (z < 0.) == (other < 0.) { continue; }
                    let a = at(x, y);
                    let b = at(x + dx, y + dy);
                    let s = (z / (z - other)).clamp(0., 1.);
                    let d = a.lerp(b, s).normalize_or(a);
                    let slope = (z - other).abs() / (t.radius * a.distance(b)).max(0.01);
                    let score = 1.4 * start.dot(d) + sun.dot(d) - 0.4 * slope.min(1.);
                    if score > best {
                        best = score;
                        let down = if z < 0. { a - b } else { b - a };
                        site = Some((d, down));
                    }
                }
            }
        }
    }
    site
}
