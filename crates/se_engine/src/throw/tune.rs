//! Every number of the throw feature's game side that is ours and not Universe Sandbox's, each with its reason. US's own
//! numbers live in `se_core::usim`.

use se_core::usim::StarKind;

/// How many collisions may run at once (the spec's Summary and "The click": a fifth target is refused).
pub const MAX_COLLISIONS: usize = 4;

/// The message a fifth target gets (the spec's "The click").
pub const FIFTH_REFUSED: &str = "Four collisions are running. Reset one first.";

/// A thrown body starts this many of its own radii ahead of the camera, on the line to the aimed point (the spec's
/// "The click": far enough that the camera is never inside it, near enough to start where the player looks).
pub const SPAWN_RADII: f64 = 3.0;

/// A throw from the camera must start clear of what it is aimed at: [`SPAWN_RADII`] ahead of the camera, the body may
/// not touch the target, lie inside it or beyond the aimed point. A refused throw says how far to back away: to where its
/// start is this many of its own radii clear of the target (one: room to see it start).
pub const SPAWN_CLEAR_RADII: f64 = 1.0;

/// A thrown body or a fragment that is unbound from the collision's main body, moving away from it and further than
/// this many of its radii is removed from its world (the spec's "Reset, and the end of a collision": a miss stops
/// costing). Moving away matters: a rock thrown from further than this and still on its way in is not a miss. The radius
/// is the larger of the main body's and the one the collision's first target started with (decided 2026-12-07: a black
/// hole of 14.8 km taking over from a broken Earth put the line at 14,800 km and emptied the view of its debris).
pub const FAR_RADII: f64 = 1000.0;

/// A thrown planet (`thrown_planets.rs`, B10) whose rock is gone for good stays in its system this many frames as a gone
/// body before it is taken out: every reader of `gone` (the walker and the hero let go, the camera stops going to it, a
/// ship flies on) sees it at least once, whatever order they run in, before its `SystemBody` and record disappear.
pub const PLANET_DROP_FRAMES: u32 = 10;

/// At most this many thrown planets hold ground at once (B10 "Few hold ground"), the largest on screen first: every
/// planet holding ground keeps nodes, their materials and a light page alive, and the peak of live GPU objects never
/// comes down (`docs/notes/rendering.md`). The rest are drawn as their rocks.
pub const PLANET_GROUNDS: usize = 8;

/// A planet holding ground keeps its place among the [`PLANET_GROUNDS`] until another is this many times larger on
/// screen, so two of a size never swap every frame.
pub const PLANET_GROUND_KEEP: f64 = 1.25;

/// A thrown planet that stopped holding ground (not resolved, or its place taken) frees its ground's nodes this many
/// frames later (a second at 60 fps: a glance away and back finds the ground still there).
pub const PLANET_GROUND_IDLE_FRAMES: u32 = 60;

/// A thrown rock under this radius (m) is an asteroid of its system (SE's `Asteroid` class and tag), larger ones a world
/// classed by their mix: the port's system generator's limit for a round body (`procgen` makes a moon under 200 km an
/// asteroid).
pub const PLANET_MIN_RADIUS_M: f64 = 200_000.0;

/// The ranges every `throw` number is checked against (refused outside them, so no number the physics cannot hold ever
/// reaches a world): a thrown body's diameter (km; ten billion km holds the panel's heaviest black hole, 1e9 solar
/// masses, 5.9e9 km across), its speed (m/s; light's), and its start's distance from the target (m; 1e14 is about 670
/// AU: that black hole starts 3 of its radii, 8.9e12 m, ahead of a camera at least 4 radii out). Both were 1e9 km and
/// 1e13 m until the stars (P7b-game), which made the panel's top black hole impossible to throw.
pub const MAX_DIAMETER_KM: f64 = 1.0e10;
pub const MAX_SPEED_MS: f64 = 299_792_458.0;
pub const MAX_PLACE_M: f64 = 1.0e14;

/// The tick count a world's seeds read, in a test run's fixed-frame timing: the collision's frame count times this
/// (about a 60 fps frame's milliseconds), so runs repeat; the wall clock's milliseconds otherwise.
pub const FIXED_TICKS_PER_FRAME: i32 = 16;

/// A fragment at or below this density (kg/m³) is drawn as gas (the brief's split; US's own `IsGas` is below 2,000).
pub const GAS_DENSITY: f64 = 2000.0;

/// The thrown bodies' instance buffer (`draw.rs`), made once at start, never grown (a collision's thrown bodies and big
/// fragments, `max_attracting`, are 64). More than this in a frame: the largest on screen are drawn (one warning).
pub const ROCK_POOL: usize = MAX_COLLISIONS * 64;

/// The fragments' instance buffer (`fragments.rs`), made once at start, never grown: four full collisions, US's
/// fragment budget being 2,048 non-attracting bodies each (`Settings::max_non_attracting`), with room for the
/// attracting fragments a collision may carry besides (`max_attracting` is 64). More than this in a frame: the largest
/// on screen are drawn, the rest not (one warning).
pub const FRAGMENT_POOL: usize = MAX_COLLISIONS * (2048 + 64);

/// Gas puffs are drawn back to front (the fix of port guide §9.4's first row: US sorts them and throws the sort away,
/// RF §4, so they blend in insertion order). `false` is US's own order.
pub const SORT_GAS: bool = true;

// The glow of solid fragments (`fragments.wesl`) is the hit ground's (`GLOW_KNEE_K` below and its rule, `blackbody.wesl`
// `knee_glow`; P8d): US's emission (its radiated power through its brightness filter, flat above about 870 K, with a
// bloom stand-in on top) came out one flat cream above about 2,000 K, every channel clipped. Gas takes US's emission
// as it is: puffs are big and blend towards it.

/// A supernova's light ends with its shell (`ShellDissipated`; the fix of the spec's "Look" row for a supernova, B8 P8d-A:
/// US copies the shell's luminosity only while the shell exists, so its light stays at its last value until the next
/// load, the decompile's `rendering-impacts.md` §5.9, `Nova.cs:269-279`). `false` is US's own: the light stays on at
/// its last luminosity for as long as the collision runs.
pub const NOVA_LIGHT_ENDS: bool = true;

/// The black-hole lens's three slips (architecture-throw.md B8, "The lens's three slips"; the spec's "Look" row for a
/// black hole), each fixed in the game; `false` is US's own (the decompile's `rendering-stars/compact-objects.md` §5.1,
/// lines 266-277, `lens.wesl`). A camera within 4 of a hole's radii still sees it black inside and the pull round it
/// (US: the lens sphere's near root lies behind the camera, so nothing of the hole is drawn, lines 276-277): the pull
/// is US's re-expressed in the angle between the ray and the hole (`lens.wesl` `angle_pull`), the same at 4 radii from
/// either side and gone smoothly by 90 degrees; inside the hole's radius the whole view is black.
pub const LENS_FROM_WITHIN: bool = true;
/// The scene nearer than the hole (a planet or a fragment in front of it) is left alone, neither bent nor blacked (US
/// reads no depth, lines 274-275).
pub const LENS_DEPTH: bool = true;
/// The picture is pulled toward the hole's place on the screen (US pulls toward the screen's centre wherever the hole
/// is, lines 266-268).
pub const LENS_PULL_AT_HOLE: bool = true;

/// The supernovae drawn at once (`nova.rs`): their blobs are one pooled buffer, made once at start, [`NOVA_POOL`] novas
/// of US's 60 blobs each (its High setting). A fifth nova replaces the oldest (four collisions, one star each).
pub const NOVA_POOL: usize = MAX_COLLISIONS;

/// The shockwave rings drawn at once (`marks.rs`): one pooled buffer made once at start; a new ring past it replaces the
/// oldest (US pools its rings without a cap; a ring lives for days of simulated time on a star, so a few at once).
pub const RING_POOL: usize = 16;

/// The glow marks drawn at once (`marks.rs`): one pooled buffer made once at start; a new mark past it replaces the
/// oldest. US's R3b leaves 46 alive in its first second (the decompile's `rendering-impacts.md` §8); four such
/// collisions with room to spare.
pub const MARK_POOL: usize = 512;

/// A glow mark's ground is asked of the struck body's `Terrain` only while the camera is within this many of the body's
/// radii (the brief: "from afar the body's radius is enough"); further, the mark lies on the body's radius.
pub const MARK_GROUND_RADII: f64 = 3.0;

/// The thrown black holes US's lens draws at once (`lens.rs`; US's own buffer has no cap). More are not lensed (the
/// nearest kept).
pub const LENS_POOL: usize = 8;

/// Gas puffs are drawn at this fraction of the solids' resolution (each way) into one target, then laid over the scene
/// (`fragments/gpu.rs`; architecture-throw.md B7, ours: US draws them at full size). From inside the cloud every puff's
/// three planes fill the screen, which cost 9 ms at 3440x1440 at full size; the puffs are soft, so half is not seen.
/// `gas.wesl`'s `GAS_DIVISOR` is the same number (a test reads both).
pub const GAS_DIVISOR: u32 = 2;

/// The frame rate passed to the worlds until the game has measured one (US's own `FPSCounter` starts at 60; a 0 or NaN
/// breaks the fragment budget's `FPS / 60`, frag §5.11).
pub const FPS_UNTIL_READING: f32 = 60.0;

/// How much of each new frame's rate goes into the smoothed frame rate the worlds get (about a second's memory at 60
/// fps, as US's `FPSCounter` averages `smoothDeltaTime`).
pub const FPS_SMOOTHING: f32 = 0.05;

/// The same for the speed a collision really runs at (`throw state`).
pub const SPEED_SMOOTHING: f64 = 0.05;

/// The step (s) over which a catalog body's spin is taken from its orientation (`frames::body_spin`): long enough that
/// the Julian date's rounding (about 40 µs) is negligible, short enough for any body spinning slower than once in
/// two minutes (faster spinners are stars, which the core does not make yet).
pub const SPIN_STEP_S: f64 = 60.0;

/// The panel (the spec's "The button and the panel"): its width (logical px, "about 260"), docked to the right edge left
/// of the filters toolbar with this gap.
pub const PANEL_WIDTH: f32 = 260.0;
pub const PANEL_GAP: f32 = 8.0;
/// The Size and Speed sliders are at least this wide (logical px): what is beside them wraps first, so the panel keeps
/// its width for every choice (a third of the row: the slider can still be dragged finely).
pub const PANEL_SLIDER_MIN_PX: f32 = 60.0;

/// The panel's rock presets: name and diameter (km). The sizes are the bodies' mean diameters (the Moon's 3,474.8 km is
/// the spec's mock-up's "3,474 km"); "Dwarf planet" is Pluto, the best known.
pub const ROCK_PRESETS: [(&str, f64); 6] =
    [("10 km", 10.0), ("100 km", 100.0), ("Dwarf planet", 2376.6), ("Moon", 3474.8), ("Mars", 6779.0), ("Earth", 12742.0)];

/// The panel's star presets (the spec's "Making bodies"): name, kind and mass (solar masses).
pub const STAR_PRESETS: [(&str, StarKind, f64); 6] = [
    ("Red dwarf", StarKind::Star, 0.2),
    ("Sun", StarKind::Star, 1.0),
    ("Giant", StarKind::Star, 5.0),
    ("White dwarf", StarKind::WhiteDwarf, 0.6),
    ("Neutron", StarKind::NeutronStar, 1.4),
    ("Black hole", StarKind::BlackHole, 5.0),
];

/// The Size slider's range for a star kind (solar masses; the spec's "The button and the panel", from what BC §5.7 found
/// US can make): a star 0.08 to just under 11 (from 11 US's own creation path turns it into one of about 11.4 that dies on
/// its first frame), a white dwarf 0.2 to 1.35 (US's go Type Ia above 1.39), a neutron star 1.1 to 1.95 (US has none
/// from 1.977), a black hole 3 to 1e9. A throw outside its kind's range is refused (the dev command's too).
pub fn star_mass_range_suns(kind: StarKind) -> (f64, f64) {
    match kind {
        StarKind::Star => (0.08, 10.99),
        StarKind::WhiteDwarf => (0.2, 1.35),
        StarKind::NeutronStar => (1.1, 1.95),
        StarKind::BlackHole => (3.0, 1.0e9),
    }
}

/// A solar mass as Universe Sandbox counts it (kg; `Utilities.StellarAgeFromMass`, `1.9891E+30`): the panel's masses
/// are in it, because the core's ranges are (`create_star` refuses below `0.08 ×` this; SE's own solar mass is 0.03 %
/// lighter, which would put the slider's lower end under the core's).
pub const US_SOLAR_MASS_KG: f64 = 1.9891E+30;

/// What US gives a body it adds (BC §5.7). A star's age is drawn (`CreateStar`'s `StellarAgeFromMass`, from the
/// collision's stream); when the core refuses a draw it is drawn again, at most this many times, then the throw is
/// refused (ours: a mass where some draws fail, as between 11.05 and 11.99, never reaches the core from the panel).
pub const MAX_AGE_DRAWS: usize = 8;
/// A thrown white dwarf's age (s): US has no factory for one, and its pattern (BC §5.7) is the developer's test,
/// `TestSimulations2.cs:270`, `body.Age = 31557600000000.0` (a million years).
pub const WHITE_DWARF_AGE_S: f64 = 31_557_600_000_000.0;
/// A thrown neutron star's age (s): `CreateNeutronStar`'s only caller, `TestSimulations.cs:607-611`, passes
/// `AgeLogYearstoSeconds(3.0)` (a thousand years).
pub const NEUTRON_STAR_AGE_S: f64 = 31_557_600_000.0;
/// A neutron star's day (hours): `CreateNeutronStar` sets `DayLength = Random.Range(1, 500)` (`BodyTools.cs:450`, the
/// int overload: 1 to 499), here drawn from the collision's stream.
pub const NEUTRON_STAR_DAY_HOURS: (i32, i32) = (1, 500);

/// The thrown stars SE's star sphere and sprite can draw at once (`stars.rs`): a pool made once, on the first frame with
/// one to draw, never grown (four collisions with a star or two each). A ninth is not drawn (one log line).
pub const STAR_POOL: usize = 8;

/// A catalog neutron star whose spin (from its turn over [`SPIN_STEP_S`]) is below this (rad/s) has none, and gets a
/// thrown one's drawn day (ours: a turn in about 2,000 years; the turn's own rounding left Sirius B, which has no
/// rotation, 3.47e-19 rad/s, a day of 5e15 h, and the slowest catalog rotations are thousands of times faster: Venus
/// 3e-7 rad/s).
pub const LEAST_SPIN_RAD_S: f64 = 1.0e-10;

/// The coolest surface that lights its neighbours (K): US's `LightSystem.EmitsLight` takes a body whose blackbody colour
/// (`Heat.BlackbodyColor`, the LDR ramp box-averaged to 1x512, `tables/blackbody_ldr_ramp_1x512.csv`) has an HSL
/// lightness of at least 0.003 (rendering-impacts.md §5.5, "about 676 K"); where the shipped ramp crosses it (rows 11
/// and 12 at 511 T / 31000; `lights.rs` tests it against the table).
pub const HOT_LIGHT_K: f32 = 675.7;
/// At most this many hot bodies light the scene in a frame, the strongest (architecture-throw.md B8: SE has 4 lights a
/// body, US 8 an object).
pub const HOT_LIGHTS: usize = 8;

/// The Size and Speed sliders' ranges (the spec: diameter 1 to 40,000 km; speed 0.1 to 1,000 km/s on the slider, a typed
/// value up to light's 299,792 km/s).
pub const SIZE_KM: (f64, f64) = (1.0, 40_000.0);
pub const SPEED_SLIDER_KMS: (f64, f64) = (0.1, 1000.0);
pub const SPEED_TYPED_MAX_KMS: f64 = 299_792.0;

/// A refusal of the click (a fifth target, a star) stays in the panel this many real seconds (the spec: "for a few
/// seconds").
pub const MESSAGE_SECS: f64 = 5.0;

/// A body drawn smaller than this radius (logical px) is aimed at by its marker, not its disc (the spec's "Aiming": "3 px
/// or more" are hit as ellipsoids)...
pub const SOLID_MIN_PX: f64 = 3.0;
/// ... within this distance of the cursor (logical px: `overlay.rs` `pick_on_click`'s 14).
pub const MARKER_PICK_PX: f32 = 14.0;

/// A ray that meets no body but passes within this many radii of one's centre aims past it, at the ray's point nearest
/// the centre (`aim.rs`): out to one radius off the limb, so a throw can be made to miss or to bend down onto it.
pub const BESIDE_RADII: f64 = 2.0;

/// A collision lags (the panel shows the speed it really runs at) when its world is behind the game by more than this
/// many real seconds' worth of the time speed: under it, a frame or two of the clock's normal catching up.
pub const LAG_REAL_S: f64 = 0.5;

/// A solid fragment at least this big (radius, m) counts as a body of its collision like a thrown one: no throw may start
/// touching it, inside it or behind it (the arrival guard watches thrown bodies only). Smaller
/// ones are dust next to anything the panel throws: this is the radius of its smallest preset, the "10 km" rock. Gas
/// fragments never count (their puffs swell to tens of thousands of km).
pub const BIG_FRAGMENT_RADIUS_M: f64 = 5000.0;

/// The arrival guard (`clock.rs`; architecture-throw.md B3 "Corrections"): Universe Sandbox looks for contact once a frame,
/// so a body closing on the main body may cover in one frame at most the gap between their surfaces plus this share of
/// their combined radii. A quarter keeps the contact seen while the overlap it is first seen at stays shallow.
pub const ARRIVAL_SHARE: f64 = 0.25;

/// ... and only a body whose path (it and the main body alone) comes within this many combined radii of the main body's
/// centre: one passing further cannot touch (a fly-by, debris in orbit after a merge, which otherwise held the clock back
/// for good at high time speeds). The half beyond touching is room for what else pulls on it.
pub const ARRIVAL_REACH: f64 = 1.5;

/// The catch-up is spread (`clock.rs`; architecture-throw.md B3, decided 2026-12-07): a frame asks a world for at most
/// this many times what the game's speed asks for one frame, so a lag (the first frames, a throw made while paused, the
/// frames after the arrival guard, a long frame, a speed change) is made up over the following frames, never in one giant
/// frame. Making it up in one handed the world frames of 1.7e5 to 1.8e6 s when the guard let go, and US moves a fragment
/// in ONE prediction step a frame: fragments ran away at 1e9 m/s and more.
pub const CATCH_UP: f64 = 2.0;

/// ... and of a frame's real length at most this much counts for it (s): a long frame does not widen what the next one
/// may ask (US's own frame cap, `MAXIMUM_DELTA_TIME`, is the same 0.1 s).
pub const LONG_FRAME_S: f64 = 0.1;

/// A date jump is not owed (`clock.rs`; architecture-throw.md, the final review part 1, (d)): the game has no signal of
/// its own when the date is set (the `date` command, the date dialog, a place, a script, a session restored all write
/// `SimTime::jd`), so a frame whose date moved by more than this many times what the time speed gives for
/// [`LONG_FRAME_S`] is a jump, not the clock running (any move while paused is one). A real frame would have to last two
/// seconds to pass it; a 7-day jump at 1,000x is 300 times over it, at 100,000x 3 times (from about 300,000x on, a 7-day
/// jump is two seconds of play or less and is simulated, spread, like any lag).
pub const DATE_JUMP: f64 = 20.0;

/// A star in a collision whose light or temperature keeps changing has its sprite and sphere redrawn at most this often
/// (real seconds), and at once when the change ends (`stars.rs` `RedrawPace`): the Sun's sprite was redrawn 146 times in
/// two seconds (the final review, part 2). A quarter second is too short to see the steps.
pub const STAR_REDRAW_S: f64 = 0.25;

/// The log names each contact between two real bodies of a collision (never a fragment) once; every other contact is
/// counted, and the count logged at most this often (real seconds; `worlds/collision.rs`): every contact of every
/// fragment once made 5,934 lines in 20 s (the final review, part 2). The glow marks are counted the same way
/// (`marks.rs`: their coming and going made 171 lines in a 20 s run).
pub const LOG_COUNT_S: f64 = 5.0;

/// A thrown body moving faster than this relative to its collision's main body is a moving target: the panel makes no
/// landing claim at it (its path preview takes the target as standing still), it gives its distance and closing speed.
pub const MOVING_TARGET_MS: f64 = 1.0;

/// A body's starting surface temperature when SE has none for it (stars' other bodies, minor bodies): a fast-rotating
/// black body's equilibrium under the star's heating `heat` (L/d², the Sun's luminosity per AU², `BodyLighting::heat`),
/// `(L / (16 π σ d²))^¼` = 278.6 K at 1 AU from the Sun, and never below the cosmic background. A thrown rock gets
/// the same: it is in the same starlight as its target, and US's starting temperature is the equilibrium too.
pub fn equilibrium_temperature(heat: f64) -> f32 {
    (EQUILIBRIUM_AT_1_AU * heat.max(0.0).powf(0.25)).max(BACKGROUND_K) as f32
}

// ---- The surface grid on the GPU (P5b, P5c, `surface/`) -----------------------------------------------------------

/// The video memory assumed for a discrete graphics card when the card's own cannot be read (`graphics::video_memory_mb`
/// reads Windows' registry; elsewhere, or when that fails, it is unknown): 8 GB, the least that gets US's largest atlas,
/// what a discrete card of the last years has.
pub const SURFACE_DISCRETE_VIDEO_MEMORY: u64 = 8 << 30;

/// The first collision's atlas height (`settings.cfg`'s `ThrowSurfaceGrid auto`): US's own rule (SI §3.1
/// `DetermineBestAtlasSize`, `usim::surface::determine_best_atlas_size`) on the card's video memory (MB). Unknown, a
/// discrete card is taken to have 8 GB (2048: 4096 × 2048, about 1.6 GB for the first set) and any other adapter gets
/// US's smallest (256 × 512, about 30 MB a set). A set that cannot be made is tried one size smaller anyway.
pub fn surface_resolution(video_memory_mb: Option<u64>, discrete: bool) -> u32 {
    use se_core::usim::surface::{ATLAS_RESOLUTIONS, determine_best_atlas_size};
    match (video_memory_mb, discrete) {
        (Some(mb), _) => determine_best_atlas_size(mb * 1024 * 1024) as u32,
        (None, true) => determine_best_atlas_size(SURFACE_DISCRETE_VIDEO_MEMORY) as u32,
        (None, false) => ATLAS_RESOLUTIONS[0] as u32,
    }
}

const EQUILIBRIUM_AT_1_AU: f64 = 278.6;
/// The cosmic microwave background (US's `_cmbTemperature`, `Settings::cmb_temperature`).
const BACKGROUND_K: f64 = 2.725;

/// The hit planet's look (`surface/draw.rs`, `draw_maps.wesl`; architecture-throw.md B9) is laid over SE's ground
/// weighted by how far each texel is from the tile's start, and that weight only counts what a collision does: a crater
/// dug or filled by more than the first number (m) of this pair starts to count, by the second it is whole. Below a
/// metre is the f32 noise of a crater's rescaling when the radius changes; 50 m is about where a dent shows from a
/// few km up. A texel once touched stays touched (the weight never falls), so a cooled crater keeps US's look.
pub const DRAW_CRATER_M: (f32, f32) = (1.0, 50.0);
/// The same for heating (K over the start's sea-level temperature): the day's swing of a seeded tile and its first
/// frames' settling (about 2 K, `throw/CLAUDE.md`) stay under the first number; an impact's heat passes the second
/// at once (ejecta heat raises a texel by hundreds to thousands of K).
pub const DRAW_HEAT_K: (f32, f32) = (60.0, 200.0);
/// The draw maps are filled at most every this many frames while a target's ground is drawn and its tile changed
/// (presentation, ours: at 60 fps the look lags the physics by under 1/30 s, and the pass costs half as much).
pub const DRAW_FILL_EVERY: u64 = 2;
/// The start copy is taken this many frames after the frame whose jobs seed the tile (or after the tile is made, for a
/// target not seeded from SE's terrain): one frame of slack for the seed's own jobs to run, as the readbacks lag.
pub const DRAW_START_AFTER: u64 = 2;
/// The hit ground's glow (architecture-throw.md B9, "The glow's brightness"; `draw_maps.wesl` `glow_of`, the one
/// function, which the gas giants' decks read too): US's ramp colour at Planck's brightness against the star up to
/// ground this hot (K); above it each doubling of the physical brightness adds only [`GLOW_STEP`] of the brightness here,
/// up to [`GLOW_MAX`] times it. Planck alone turned the whole view white from 250 km for days (a floor of 2,000-5,000
/// K is 36 to thousands of times sunlit ground); US itself gets no brighter above 866 K. Set by pictures
/// (`.optimize/scratch/run/throw_p8db/knee_*`): 1,500 K ground is half as bright as sunlit ground of albedo 0.3.
pub const GLOW_KNEE_K: f32 = 1500.0;
pub const GLOW_STEP: f32 = 0.25;
pub const GLOW_MAX: f32 = 3.0;
/// The knee far from the star (architecture-throw.md B9, "The knee far from the star"): the knee's brightness is at most
/// this many times the sunlit ground there (`surface/draw.rs` `knee_local_cap`: ground of albedo 0.3 under the sun
/// overhead), so a fresh patch at Jupiter (sunlight 27 times dimmer) looks as it does at Earth. Earth's own ratio is 0.556
/// at 1 AU (1,500 K against the Sun's 5,772 K, Planck's law at SE's three wavelengths, by luminance), 0.538 at
/// perihelion and 0.575 at aphelion: 0.6 keeps Earth on the 1,500 K rule all year, so nothing changes there.
pub const GLOW_KNEE_LOCAL: f32 = 0.6;

/// A collision sound's voice is put this far (m) from the ears in the direction of its struck body's centre, as the
/// sandbox puts its placed sounds (`sandbox/audio.rs` `VOICE_DIST`): within a unit of the ears, so the spatial mix only
/// pans it and the distance's fading is US's own `(1 − d / (100 R))²` (`sound.rs`).
pub const VOICE_DIST_M: f32 = 0.5;
/// What a placed voice straight ahead loses to the spatial mix (both ears get three quarters), given back, as the
/// sandbox's `SPATIAL_MAKE_UP`: so a collision sound is as loud as US's at SE's "Sound effects" volume.
pub const SPATIAL_MAKE_UP: f32 = 1.0 / 0.75;

/// The camera shake at an impact (`shake.rs`; SE's own, US has none: the spec's "Sound and shake"). Only within this many
/// of the struck body's radii of the contact point (every point of its ground is within two, so standing on it always
/// counts), fading to nothing over the last [`SHAKE_EDGE_RADII`] so the line is not a jump.
pub const SHAKE_RADII: f64 = 5.0;
pub const SHAKE_EDGE_RADII: f64 = 1.0;
/// A shake's strength (0..1) from the impact's power reaching the camera: the energy over the time the core spreads it
/// (US's `EstimatedTotalEnergy / MaxDuration`), spread over a sphere round the contact (W/m², the distance floored at
/// the crater's estimated final radius, inside which it is all felt), on a log scale from felt (1 MW/m², a thousand
/// times sunlight: a 1 km rock felt 500 km away gives about a third) to full (1 TW/m²: a 100 km rock felt 500 km away).
pub const SHAKE_LOG_FLUX_FELT: f64 = 6.0;
pub const SHAKE_LOG_FLUX_FULL: f64 = 12.0;
/// The view turns by up to this at full strength (degrees): the Viltrumite mod's biggest impact shake
/// (`viltrumite/tune.rs` `SHAKE_MAX_DEG`), the engine's one size of a heavy shake.
pub const SHAKE_MAX_DEG: f64 = 1.0;
/// A shake dies away with this time constant (real s): from full to the [`SHAKE_END`] in under 5 s, so it settles within
/// a few seconds whatever the impact (an impact's own heating lasts from seconds to an hour: the shake is its jolt only).
pub const SHAKE_DECAY_S: f64 = 0.7;
/// A shake weaker than this (of full) is over: nothing is turned and nothing costs.
pub const SHAKE_END: f64 = 1e-3;
/// The shake's two frequencies a direction (Hz, at odd ratios: a rough rumble, not a sway).
pub const SHAKE_HZ: [f64; 4] = [9.0, 14.3, 11.1, 17.7];
/// The shakes kept at once (a fifth replaces the weakest): four collisions each hit once.
pub const SHAKE_KICKS: usize = 4;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equilibrium() {
        assert!((equilibrium_temperature(1.0) - 278.6).abs() < 1e-3);
        // Mars at 1.524 AU: about 226 K.
        assert!((equilibrium_temperature(1.0 / (1.524 * 1.524)) - 225.7).abs() < 0.2);
        assert_eq!(equilibrium_temperature(0.0), 2.725);
        assert_eq!(equilibrium_temperature(f64::NAN), 2.725);
    }

    #[test]
    fn surface_sizes() {
        // SI §3.1: > 6051 MB gives 2048; US's smallest is 256.
        assert_eq!(surface_resolution(Some(16303), false), 2048);
        assert_eq!(surface_resolution(Some(6051), true), 1024);
        assert_eq!(surface_resolution(Some(4000), true), 512);
        assert_eq!(surface_resolution(Some(1024), true), 256);
        // Unknown: 8 GB for a discrete card, US's smallest otherwise.
        assert_eq!(surface_resolution(None, true), 2048);
        assert_eq!(surface_resolution(None, false), 256);
    }
}

/// How quickly a collision target's drawn stretch follows its deformation (s of the game's frame clock: real time, or a
/// test run's fixed frames; ours; `bridge.rs` `TargetRest`). The target is drawn with the nearest shape along its own axes,
/// and a tidal bulge sweeps those axes as the planet spins under it: at 100,000x Earth turns 7 degrees a frame and the
/// drawn shape breathed by ±1.2 % (±80 km) at about 5 Hz under a 5 solar mass black hole at 3 million km (measured
/// 2026-12-07, its largest step a frame 1.2 %); 0.3 s brings that to ±0.2 % (largest step 0.12 %), while a change slower
/// than a second (the bulge's sweep at up to about 10,000x) is followed 0.3 s late.
pub const STRETCH_SMOOTHING_S: f64 = 0.3;

/// A collision target's stretch within this of its rest on every axis (a factor; ours; `bridge.rs`) is drawn as its
/// catalog shape exactly: what the core's own settling leaves of a deformation nothing pulls (2e-6, measured 2026-12-07
/// at 100,000x with only a 10 km rock in its world), and what a relaxed stretch comes back to; 64 m on Earth, under a
/// pixel from orbit.
pub const STRETCH_AT_REST: f64 = 1.0e-5;
