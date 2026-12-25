# Notes: the Viltrumite powers mod (the hero)

Part of the project's notes: the top `CLAUDE.md` holds what every session needs, and this file was split
out of it on 2026-11-29, word for word. Read it before working in this area; keep it current when the area changes.

## What it is

`docs/spec-mods-viltrumite-powers.md` is the plan for the Mods menu and its first mod, a playable Omni-Man (the
user's interview of 2026-11-06 is in its Decisions log; its research tools are in `re/viltrumite/tools/research`, out of
git, and `re/` must be kept).

## Gotchas

- `ground/snow.rs` reads the final sole positions and the walk cycle after posing. Use the last
  planted soles for takeoff. Exclude roofs and carried poses. The hero's crunches follow local
  air pressure and work even when the first person sandbox is disabled. The existing impact
  effect handles the larger spray from a strike into snowy ground.

- Viltrumite's files (`assets/mods/viltrumite`, 52 MB) are written only by `python -I re/viltrumite/tools/convert.py` (out of
  git, its Blender and Mixamo routes too; `--check-guards` shows what it refuses to open, `sheet.py DIR OUT.png` draws him posed from the files alone:
  look at it after any change). Never edit them by hand; re-running replaces everything (Ogg files differ byte for byte each run, the rest doesn't).
  `se_core/src/hero_asset.rs` is the format (`omniman.sevm`, `clips.sevc`) and convert.py's `write_sevm`/`write_sevc` must change with it. Model space:
  metres, Z up, +Y the way a clip faces, +X his right hand, origin at his pelvis; the bind pose faces -Y only because `SKEL_ROOT`'s rest rotation is 180 degrees about
  Z, and a full clip's root track undoes that. Add a file: list it in convert.py, which writes the `Need` lines in `mod.cfg`. A sound goes through
  `mods::check_sound` (the guard, and the decoder's own panic caught) before anything plays it. A looping Ogg's length must be a whole number of 2048 samples
  (`make_loop`): otherwise the encoder pads the end with silence and the loop gaps. The Mixamo clips: FBX files in `re/viltrumite/mixamo`, re-run, they replace the stand-ins
  (`Clip::stand_in`); the retarget needs the file's rest pose to be the T-pose and warns if not; `make_test_fbx.py` and `--check-test-fbx` test the route without them.
  **His idle, walk, run and sprint are Garry's Mod's player's** (the user, 2026-12-01: "use Garry's Mod's walking and running animations"): `m_anm.mdl`'s
  `walk_all`, `run_all_01`, `run_all_02` (its fast run is the sprint), all eight directions of each blend grid (`walk`, `walk_ne` ... `walk_nw`, `COMPASS`; the
  sprint has only its forward clip, the rest are the run's), and the grid's middle `a_WalkC` as `idle`. Their data is in `m_anm.ani`, which `se_core::gmod`
  reads since then (`AnimSource`, `blend_sequence`); `cargo test -p se_core --release --lib export_player_gaits -- --ignored` writes them from the install to
  `re/viltrumite/gmod` (out of git), and convert.py's `gmod_clips` retargets them with `retarget(.., rig=VALVE_RIG)` (`--only-clips` re-makes just the clips,
  every other file byte for byte). Gotchas of that route: ValveBiped's bind pose faces -y but its animations +x (`anim_forward` turns the clip, or he walked
  sideways); its up is +z (`up`: taken from the bind pose's 2.9-degree lean it became a sideways roll in the animations, one foot a centimetre higher);
  its neck leans 33 degrees under a head that looks ahead, and its foot's ankle-to-toe line slopes otherwise than his (`keep_facing` for the neck, head,
  feet and toes: copied, he had the user's "nerd neck" and looked at the ground, and his feet pointed down); a Source model stands on its origin
  (`ground_at_origin`). His legs are split otherwise than ValveBiped's (thigh and shin equal), so bone directions alone left his planted foot rising
  3 cm a stride: `leg_ik` puts his ankles where the source's are (by the hips' scale), then his lowest sole as high as the source's toe or heel
  (from their rest heights), lowering his hips over the clip if a target is out of reach (`legs_ik`). Garry's Mod's swinging toe passes under
  where a planted one stands (its feet scuff): that dip is taken as clearance (the `abs` in `retarget`), or the free foot was his lowest and he
  stood on it. And its walk brings the heel down 0.13 s before the foot stops and skims it forward into the landing: a foot still going
  forward over the ground is kept `SWING_CLEAR_M` (1.5 cm) up, by its speed over the ground against his (`travel`, from each clip's root
  motion), so it lands still. A clip's `stride_speed` is how fast its planted foot's contact point goes back (`contact_speed`), not Garry's Mod's root motion: that
  is up to a fifth off its own feet (the fast run strides at 6.12 m/s, its root motion says 5.80). Directions are placed by each animation's root motion's
  way, never by its name or grid place. A gait's clips all carry its forward clip's `foot_l`, `foot_r` (Source blends a grid at one cycle, as made).
  Without the exported files convert.py warns and falls back to Mixamo or the stand-ins.
  Clips that aren't plain loops: the 14 lean clips (`CLIP_LEAN`) are one-way ramps, sampled at `lean * duration` and never looped or mirrored (a held lean would come and go); `fall` settles and
  goes on as `fall_loop`; walks, runs and sprints are never mirrored (`close_loop`'s `mirror`: the feet would slide backwards). Normalise quaternions before comparing them: their length errors read as a degree of turn.
  First enable looks inside every `Need` by its extension (`mods::check_files`: `parse_dds`, `check_sehm`, `check_sound`), so a new kind of file gets its check there; a refusal greys the row
  (`ModRegistry::mark`: `Missing` if the file has gone, `Bad` if it's wrong).
- Drawing the hero (`viltrumite/draw.rs`, `light.rs` (his light: the records, `light_record`, `LightProbe`, `LightPass`, which the sandbox, the skater and the Sidewinder use too), `anim.rs`, `hero.wesl`, `hero_light.wesl`, `hero_frame.wesl`; spec F13): his light is `ground_light.wesl` `point_light_at`, the same
  function the scatter's objects use (change the ground's lighting there and all follow), run once a frame by a compute pass; his draws read the result. Near a body whose light record is fresh (`Terrain::body_light_fresh`; an empty `drawn_nodes()` doesn't say so: under a giant's radius the list is empty and the record fresh), under
  its atmosphere's top, `HeroFrame` copies the body's light record and atmosphere (as scatter/gpu.rs); otherwise `free_light` fills the same record on the CPU, further lights in `free_*` taken with
  his normals. `planet_intensities` can return fewer values than lights (it ends at the first too faint): never index it blindly. Palette: one `ShaderBuffer` written in place, never a material; meshes at identity,
  camera-relative, `update_hero` after `update_node_transforms` and before `CameraUpdateSystems` (the near plane too). His pipelines queue on first enable under a palette of zeros (`HERO_PIPELINES`: add any new pipeline of
  his there, and its shader file to `pipeline_watch::hero_pipeline`). Skinned normals: green of the normal maps points down the image, as +v: `b = cross(t, n) * w` (it was found by the curl of the maps, not by eye). A cape joint's rotation must include the chest's
  (`hang_cape`), or the normals stay on the cloth's far side and it looks pale. The main world has no vertices after first enable (`HeroAssets.model.vertices` is emptied once the meshes are made). `hero clip NAME|auto`, `light`, `state` help pictures (a test's `mods on` needs a `wait` before them). Heights that compare with an atmosphere or a cloud layer (the fade in `hero_light.wesl`, `update_hero`'s limit) are the body's sphere frame's: the radial distance reads up to flattening x radius too low, 21 km at Earth's poles, 6,000 km at Saturn's. The street lamps on him are `RoadCtx::town_at` (`Terrain::town_ctx`, level 2 and up: the ground's own density, so none over the sea or in a village), on a worker thread because a map body's reads a lights tile. `update_hero` runs before `capture::follow_main` (the capture views copy his near plane, or he is cut from hi-res shots). `free_light` takes its suns from the shared list (`system::sun_list`: the stars, then Throw's loose lights; its lights and intensities `system::shown`'s, as every body's) and dims each through `system::disc_tint_except(.., true, sun.on)` (each body as the ellipsoid it is drawn as: `sun_sprite_tint`'s sphere hides the star from a point above a flattened giant's pole; a hot body is no occluder of its own light). His white suit reads 15-25 times brighter than Earth's forests: that is albedo (conifers are about 4 %, and the trees take the map's dark colour), not a light bug. Pixel comparisons that are bit-exact: `.optimize/bench/pixel_scenes.sh`, `freeze_clocks.py`, `pixel_cmp.py`.
  `town_night` has two states whatever the exe (2026-11-07: three runs each of the baseline and of step 9a's build gave the same two
  pictures, bit for bit, in no order): two runs differing by exactly 13.447 % of pixels (0.706 % by more than 2 levels, a fine grain on
  the facades and windows' edges) is that flake, not a change. Run it three times or more and look for a pair that matches bit for bit.
- The hero on the ground (`viltrumite/ground.rs`, `hero.rs`; spec F4, F6): walking is `ground::walk_step` on `Frame::Attached`, never `Frame::advance`.
  `support_height` is the ONE height walking, the feet, the shadow and the camera's floor use (step 9 adds a building slice's top there). The capsule's middle stays
  `STAND_M` over it, followed exactly; what's drawn is `post_pose`'s lift: the clip's `ground_z`, `Hero.ease` (a finer node moved the ground: eased, and the camera goes with
  it) and the root's drop to the lower foot (at most 0.25 m). Change a state between ballistic and not only before `Frame::carry` or after `advance`, as `carry`'s comment says: walking off something (`WalkEvent::Ledge`) changes it between them, so `hero_move` skips that frame's `advance` (`fall_starts`), or he hops by the ground's turn, 7.75 m at Earth's equator. Slopes: walk to 50 degrees, slide to 70, a wall above: `walk_step` turns a wall into a Ledge and `advance_attached` lands him on one only if he hits it at 35 m/s or more; otherwise he goes on down it at free fall (on a height field a landing and a fall would go on for ever: straight down from the ground is under the ground). Hits go by the ground's normal at the hit, flying and falling (`Outcome::flown_into`, `contact`), radial only for what the slide keeps; `ground::flight_lands` says when flying into it is a landing (Ctrl, or 12 m/s on what he can come down on; a giant or a star only stops him when asked), `Outcome::at` where he hit (a flight's slide has already gone on from there). `flown_into` only where a level exists (F2). `keep_camera_above_ground`'s push is told apart from a jump of the camera by `FlyCamera::floor_push` (a finer node rising past the camera's floor once dropped him out of any state into Hover).
  `Footing` says what he'd come down on: only `Land` gives Grounded; `Sea` is `hover_over_sea` (`keys_up_first`: or running off a beach launches him), `Nothing` a plain Hover.
  Turn clips turn the root in the clip (90 degrees): his body holds still, and when one ends the Director hands the turn to `hero.rot` and `Sampler::rebase_yaw` turns the frozen
  pose back, or the crossfade spins him. `hero feet FILE` logs his soles against the ground a frame (`hero trace` still logs the rest); `hero dist M`, `hold on`, `soil off`,
  `shadow off` are for pictures and measuring. In a `--run`, `hero trace` and `hero feet` paths mustn't hold a space: use a relative path (`trace` cuts its body name at the
  first space: a path with one wrote a stray file named after its first word).
- The soil hold-down (`planet.wesl`'s vertex shader, the `cloud_sh.hero` it reads): a line from where his soles' ray lands to where his head's does (`HeroSoil`, `draw.rs` `fall_over`), so his feet and his shadow's plane, which go by the CPU's heights, lie on what's drawn, and `w` how much it holds, by his height with the shadow's strength: no step at any height. `CloudShadow.hero` is w 0 with the mod off, so the ground is bit-identical; it and `hero_end` are followed
  only by `beam` (the Sidewinder's headlights on the ground, `volumetric_clouds::ShipBeam`, zeros with no ship or the lamps off: `sidewinder/beam.rs`; its profile table and `head.w` are written on the GPU by `sidewinder/exposure.rs` `fill_beam`); the three are the LAST fields of `CloudShadow`, in that order, in `ground_light.wesl`, `clouds.wesl` and `volumetric_clouds.rs`, which change together. `hero` is written from `HeroSoil`, only when it changes. Never index an array inside a record passed by value in WGSL (naga copies the whole array to a local for every pixel: +0.5 ms on the ground): read it through the caller's own binding (`beam_profile`).
- His shadow (`draw.rs` `shadow_plane`, `hero.wesl` `vertex_shadow`, `fragment_shadow`): the same meshes in a Multiply material, without the cutouts. Depth compare Greater with
  `frag_depth` from the pixel's ray on the plane through `view.main_pass_viewport` (never `frag_coord_to_ndc`, wrong under the render scale): every triangle of a pixel writes
  the same bits, so the first wins and nothing double-darkens. Clouds and eclipses scale the sky light with the star's, so the factor alone doesn't fade under them: `hero_light.wesl` writes their
  share of the direct light in `HeroLight.sun.w`. Its `depth_bias` of 2e10 is the transparent phase's sort: it must draw after the sea (1e10), which writes depth: the plane is 3 cm above the water, and drawn first it kept the sea out of his whole silhouette, waves and glint with it. The plane contains the line from his soles' ray's landing to his head's, by `ray_landing` over the real heights (`fall_over`), and every vertex ends on it (what dips under goes straight up to it, or its triangles lie on his legs and darken them). A
  material with two vertex entry points must name its entry point in `specialize` (Bevy leaves it to the module's single one, and wgpu quits the game otherwise).
- His cape (`cape.rs`): points in model space, every step ending with each link at its exact length from the chest, so it can't explode; everything that moves it is clamped
  in `hero.rs` `cape_frame` while it's still f64 (`cape_in`). A really fixed step with what's left over drawn between the last two (`Cape::left`): a position solve loses speed by the step, so a step that changes with the frame changes the swing. It runs on real seconds: `hero.rot`'s `was_rot`, `last_vel` and `felt` are taken or turned after `carry`'s turn, or at x100,000 the planet's turn blows it out sideways. `CAPE_FOLLOW` makes it turn with his chest as well as lag: without it a turn on the spot left it in front of him. Bones the
  capsules name must exist, or a capsule goes unused silently.
- The hero's motion (`viltrumite/frames.rs`, `hero.rs`, `camera.rs`; spec F4, F5, F7, F8). `Frame::Attached` (below `min(0.5 R, 300 km)` over the body's highest ground, leaving at 1.2x) is in the body's turning frame; `Frame::Free` is the
  frame the ship rests in (`frame_terms`: the body's motion to 50 radii, its turn to one radius of height), with `vel` relative to it, carried by the body's REAL change this frame, never its velocity: so `sim.jd`'s rounding, x1000 and a date jump can't move him against it. Falling
  he's inertial in both, and only what the game clock did beyond his own turns him (`carry`'s `turn * R(-w dt)`). `carry` and `advance` of one frame belong together: change `state` BEFORE `carry` (a state change after it was a 7.7 m hop against the ground, 210 m on Jupiter) (the keys that change it are one function, `hero.rs` `keys_before_carry`, which `hero_move` calls right after `impact::start` and before the carry: keep the call there; its last stages are functions it calls in this order, each taking what the frame's step left: `turn_body`, `play_clips`, `cape_frame`, `place_camera`, `air_and_readout`; the two test logs at its end are `log_air` and `log_trace`) and never apply the turn back at the end of a step (he'd jump by `w x r dt` at each handover). Velocity and spin come from `smooth_velocity`, `smooth_spin` over a
  minute, and the turn's quaternion must be taken with w over 0 (the orientation's sign flips between dates: `spin_at`, used as it was, read 6 rad/s for one frame and threw him 677 km). Proven with `hero trace FILE [BODY]` (a line a frame): step minus speed x dt under a mm across handovers on Earth at x1 and x1000 and Jupiter, flying and falling.
  Input: `mods::snapshot_input` (PreUpdate) reads `ModInput`, then `clear_just_pressed` for his keys, never `reset`; `input_controls` is gated branch by branch, not whole (the spec's F8 table); `FlightHold`, `sync_hold` untouched. The cursor is the snapshot's: into `Locked` only through a frame of `None` that also moves it to the window's middle (`mods::grab_cursor`, the one function for him, the sandbox's walker and the Sidewinder's seat; locked where it was, a click could land on another window: it did, in a test). Tests can't grab unless `SE_HERO_GRAB=1` (`settings::scripted`), which also makes focus real;
  `hero keys w+shift 3` presses real keys into `ButtonInput`, so every reader sees what a keyboard gives; use `timing frame` so `wait` means seconds (fps goes from 60 to 170 by the scene). Panels are gated in `draw_hud` only (`ModControl::panels_hidden`: not while he's loading, the row says Loading), the Mods window and the Ships button go with them. While he plays the snapshot takes the focus from any text field every frame and Find asks for it only with the panels up, or the keys go dead under a locked cursor. He owns `cam.pos` and `cam.rot`'s use while on: a Go To moves the camera and he's worked out from it; anything else moving the camera over 50 m (`TELEPORT_M`: Places, `surface`) carries him. `travel_and_move` returns early only once he's placed (`Hero.placed`) and nothing travels: until then the camera's binding carries it, or he appears a frame of the body's motion off (589 km at x1000); a Go To's first frame goes with `Hero.carrier` for the same reason. Only WASD cancels a Go To: Shift and Ctrl are held down to start Shift+G and Ctrl+G. A Go To into a body's centre ends at its ground. `camera::level_roll` must take the quaternion with w over 0 (a level view of the other sign read as a whole turn of roll: 85 degrees in a test at x1000). A giant's air counts from its radius (`air_height_on`), never the camera's floor under it: drag, the cap, the readout and steps 6, 7 go by it. The cap's distance comes from his place against this frame's bodies, never `cam.nearest_surface` (last frame's camera, hundreds of km off at x1000). `advance_attached` traces a falling step from where he stood against the ground (`from`, not the point `carry` turned back to) and lets a flown one slide its whole length. Step 5 owns the ground: `Outcome::contact` today only stops him in Hover.
- The hero's controls are the user's own Viltrumite mod's (the user, 2026-11-07; spec D16; `viltrumite/controls.rs`, the end of
  `tune.rs`; its source is `C:\Users\liamw\Desktop\Viltrumite\src`, read-only reference): Space taps (take off, drop) or charges
  (`SpaceHold`: a launch, a boost stack past the barrier), W/S twice for fast flight and out, W the speed ramp in fast flight (the old
  Shift ramp: D6's light speed; it is `controls::fast_step` alone, with the ramp's tests, since `hero.rs` `flight_step`, slow
  flight's step, lost its Shift branches on 2026-11-29), Ctrl a dive, Ctrl+Space the super jump, a punch combo and charged punch on the left button. Don't go
  back to F8's keys. Fast flight skims the ground (only a dive or slow flight lands); stack and super-run booms are effects outside
  F9's barrier (C15's silence holds). The camera's shake, kick, lag and field of view live in `feel.rs` (`Hero::feel`, below), the turn
  applied in `impact::apply_shake` after `sync_camera_transform` (it resets the field of view every frame). `hero keys space 1.9` holds Space
  1.9 s in a test (a full ground charge); the line of keys at the bottom is `controls::prompt`. The stacks lift F7's cap with the
  speed they give (`controls::stack_lift`; near a planet the cap braked a stack's speed back within 0.08 s). Past the barrier in air
  `Hero::buffet` (`controls::buffet`) drives a steady rumble (the streaks in the air are `aero.rs`'s, in the world: the old flat speed lines of the interface are gone). The loops' files differ four times in loudness: each has its own
  `tune::LOOP_GAIN` and a ceiling `LOOP_MOST` that keeps its peak from clipping; change those, not `SOUND_GAIN`, to balance them.
- The lock-on (`viltrumite/lock.rs`, the user's 2026-11-07): in supersonic fast flight the left button selects (`lock::picks`;
  `hero_move` hands the punches an input without the left button then, so the two must agree: both go by last frame's flow); plain
  G is his while the mod is on (`camera.rs` `input_controls` skips its Go To; `ModInput::g_pressed`). A pick off the markers goes to
  the port's own sky pick as `CommandQueue::click` and is checked over the next frames (`Hero.pick_wait`). The trip estimate
  (`trip_time`) uses `step_speed` itself: change the speed rule there and the 5-minute reach follows. Messages from `hero_move` go
  through `Hero.note` (shown by `lock_keys`). Since 2026-12-07 (the user: "immediately speed up the viltrumite to max speed that he can
  go") the lock has no top of its own: W takes him straight to F7's cap, never over the distance left over `LOCK_TAU_S` (a hard
  limit: coming in faster than that, as fast flight can, a brake on a time constant passed the stop). Its old 1e7 c top was slower
  than fast flight itself, and `trip_time` read a speed over the top as the trip's speed, so stars only came in reach after flying a
  while. The estimate simulates the cap as he leaves (`lock::Leaving`, filled each frame at the end of `hero_move`; `Leaving::caps`
  takes the way `toward` the target: out of the air at the 55 degrees `way` now forces there, then straight at the target's
  elevation, his distance from the body he leaves growing as that line does (a target low in his sky is slower to leave for: the
  checker's run grew 2x a second, not 20x), the stacks' lift) and, inside a galaxy (`FlyCamera.in_galaxy`), the stars he passes as
  `LOCK_FIELD_M` (the measured mean: 5.5e16 m/s between stars). It ignores other bodies on the way: leaving the Solar System its
  outer small bodies hold the space cap near 1e12 m/s for about 6 s, so trips from Earth read short. A barycentre target ("Sirius"
  by name: radius 0) stops him by its biggest star (`lock::stops_at`); `hero_move`'s `near_body` must skip that star too, or `way`
  climbs round it as a body in the way (15 s lost at the end, seen). Measured from Kansas with `.optimize/bench/hero_lock.sh`,
  locked 1 s into fast flight: Moon 18 s said, 19 s taken; Sirius 31 and 40; Betelgeuse 120 and 131.
- His feet's clips (`hero.rs` `Director::locomotion`, the user's 2026-12-01): one blend from standing to sprinting, as Garry's Mod's player
  does. The two gaits either side of his speed (`GAIT_BLEND_RUN_MS`, `GAIT_BLEND_SPRINT_MS`), each the two of its eight directions either side of the
  way he moves in his body's axes (`Cue::move_dir`: his body still turns to his way, so steady walking is the forward clip and the side and back
  clips show only while it turns), and the idle under them where the stride must shrink below `STRIDE_RATE`'s slowest. One phase drives every
  clip (0 his left foot landing, each clip's offset its own `foot_l`: the sprint's borrowed run clips land when the run's do; setting off from standing it starts at the gait's `pass`, where the
  right foot swings past the planted left: from the landing the right foot slid back under him), at his speed over the blend's stride: the planted foot keeps
  pace with the ground (`the_planted_foot_keeps_pace_with_the_ground` measures it on the real model: 1-3 % off in 2026-12-01's clips, 10 % allowed,
  20 % straight to the side; at a sprint only straight ahead is checked: any other way the run's clips stand in and stop at the rate's limit, 2.5
  (Garry's Mod's own 2, raised on 2026-12-01 for his faster run and sprint, 9 and 15 m/s), and he turns to his way in a fifth of a second). The blend fills slot 0 and `anim::BLEND_LAYERS` (1-4) on clocks of its own (rate 0), each
  clip weighted by its share so far; the leans are 5-7, the action 8. `go_at` empties the blend's slots: anything leaving the blend must go
  through it. `post_pose` takes the blend's `ground_z` (`Sampler::base_ground_z`). Its pose (GroundIdle, Walk, Run, Sprint) is only a label.
  `hero feet`'s log has the phase and each planted sole's slide over the ground (`slide_l`, `slide_r`, m/s, -1 when not down). Down is by the
  animation (the lower foot, within 6 mm of the clips' lowest sole: Garry's Mod's walk carries its free foot 5-13 mm over the ground late in its swing), never by the gap to the ground: on a slope the uphill foot meets the
  ground in mid-swing (no foot IK) and read as a 5 m/s slide. Measure the walk on flat ground (`.optimize/bench/hero_walk.sh`, in Kansas); the slide
  is followed on one sole point, never the lowest, which jumps from heel to ball as the foot rolls.
- His flying poses (`Director::wanted`, `turn_body`, `flight_frame`; the user's 2026-12-04): Hyper's tier plays the arm-out clips
  (`Pose::Hyper` arm ahead, `Pose::HyperUp` arm up when climbing past `HYPER_UP_DEG`) only from `ARM_AHEAD_MS` (31 km/s; "31,000",
  just over the air's cap, so in air it takes a stack); under it `Pose::Fast`, arms back. Both its values stay over `CAP_AIR_MS`.
  The tier itself (sounds, `flying_hyper`) is untouched. Fast's and Hyper's clips lie along his body's front (-Z) with
  the chest to -Y; HyperUp's clip is upright (head +Y, chest -Z), so its frame is the lying one turned a quarter about his
  right (`upright_turn`). Never build it from the view: the old `facing(-up, dir)` laid him level whenever the view was along his
  way (always, in fast flight). That quarter turn goes with the clips' crossfade, never with `BODY_TAU_S`: `Hero.upright` is
  last frame's share, `turn_body` eases his body with it taken off and `play_clips` puts back `Director::upright` (eased
  as the base layer's crossfade, from `go_at`, on a clock of its own: never the sampler's fade, which an action's fade-in
  and the walk's blend restart, and the turn came back 85 degrees in a frame; every faded change of the base layer's pose
  goes through `Director::crossfade_to`, or the turn stays where it was: a landing into the walk's blend left him a quarter
  tipped on his feet); eased on its own his spine swung 27 degrees
  off his way for half a second (`into_the_arm_up_his_spine_stays_on_his_way` measures it on the real model). `turn_on`
  settles it to 0 (`settle_upright`), and the leans are worked out in the frame without it. Above a body's horizon height (Earth's
  air top, 8.7 km on the Moon) there is no up to climb against: HyperUp gives way to Hyper. `hero trace` logs `lead_deg` (his
  front, the quarter off, against his velocity) and `upright`. Bench: `.optimize/bench/hero_climb.sh OUT [moon|earth|stack] [PITCH] [SIDE]`.
- The super run (Shift held, W twice; the user's 2026-12-01 "visually feel the speed he is going on foot"): up to `SUPER_RUN_MS` (550 m/s, Mach
  1.6) on the ground. `ground::walk_step` takes `WalkIn::fast` (`FastFeet`, `fast_feet`): the speed eased at its own accel and brake, the heading
  turned at a rate (keys up to 120 degrees off; further round they only brake); it stays on while `Hero::coast` (set by the super run, cleared on
  foot once he's down to the speed the keys ask, a stop with none, in a hover or flight, when he's placed), so letting go brakes him in under 2 s instead of `WALK_ACCEL`'s
  40 s skate. Go by `coast`, never by speed alone: a slide down a steep slope passes the sprint's speed too. Its boom is F9's own: `air_and_readout` steps the barrier whatever his state (the start's old fake
  `stack_boom` went: it never set the cooldown, so two booms). On foot while `coast` (`hero::feet_fast`) the buffet, streaks,
  widening view and fast flight's loops come in, so Space into fast flight changes nothing of them; Space on a super run takes off as it goes
  down (no tap-or-charge wait), climbs at least a launch's 15 degrees for `TAKE_OFF_RISE_S`, sets `ramp_t` (W held, `fast_step` never sees it
  pressed) and `take_off_level` (a look under `FLY_LEVEL_DEG` down flies level until the view goes further down; else he dived straight back to
  skim the ground). A hover within `FLY_LEVEL_NEAR_M` of the ground does the same for such a look and keeps `TAKE_OFF_HEIGHT_M` over it (a plain
  run's take-off used to dip back and skim the ground in the hover's pose). The dust behind his feet is `run_dust`: a `BlastKind::Wake` at each
  footfall of the blend's phase (0 and 0.5), from the 64-burst pool (the farthest goes first when it's full: punches' dust too). A wake burst
  moves each frame in `update_impacts`, never faster than he goes its way less `WAKE_BACK_MS` (or it flies on past him when he brakes or turns),
  and lives half as long: left still it would be behind the chase camera within a frame or two (never move one the frame it rose: it was a step
  ahead of him then). Plumes, every third low along the ground (`RUN_DUST_RING_EVERY`, odd so both feet throw both); `hero impacts` logs each
  burst's place ahead of him and to his right; he runs over the sea faster than `SEA_RUN_MS` (spray there), and lands running off
  a ledge while `coast` (`touch_down`, short of `HARD_LANDING_MS` into the ground). His legs: the blend's rate cap rises past the sprint to
  `SUPER_STRIDE_RATE` (`stride_cap`); his body leans and banks in `turn_body`. Bench: `.optimize/bench/hero_superrun.sh OUT [stop|fly|run]`.
- The re-entry's heat trail, the dust and the craters (`viltrumite/fx.rs`, `hero_fx.wesl`; spec F9; the vapour, the shocks, the contrail and the
  plasma are `aero.rs`'s, below): one pass after the clouds (`CloudsPassSet`), no depth
  attachment, no vertex buffers, one record buffer written in place; it reads the depth for a soft edge and the clouds' `CloudTextures::drawn`
  for what's behind them. The look is in `tune.rs`; `hero cruise V [M]` holds a speed and height whatever the view does (`hero aim` then goes round
  him), `hero boom FILE` logs the air and the barrier, `hero air` prints a body's air and F9's table for it. Scenes: `.optimize/bench/hero_fx.sh`,
  `hero_stages.sh`, `hero_dive.sh`, `hero_heat_table.sh`, `hero_fx_cost.sh`. A `shot` costs about 30 frames of a run, so plan pictures of a fast event
  with no `wait` between them. `perf.rs` drops passes under 0.05 ms: `hero_fx` is under that. `giant_dark` (volumetric_clouds.wesl) must keep leaving
  out what's within a few hundred metres of the camera, or the view's dark deep in a giant hides him 6 m away; his own light there goes by
  `light.rs` `deck_light`, measured against the decks' brightness: re-measure if those change. The trail's points die out of order (one laid
  as he cools lives less): `FxState::alive_until` says whether any lives, and `trail_records` keeps a dead point in the ribbon at no light;
  never stop its walk at the first dead point (the whole trail vanished at once). Points are laid at least a 254th of the longest life apart,
  so the ring holds a life at any frame rate. All of the air's effects go by the pressure (`fx::air_show`: nothing under 100 Pa). A plain Go To's path holds still in the universe's axes, so
  `hero.rs` `carried_velocity` takes the body's turn past x1 out of a carried speed (at x1000 it read 465 km/s over Earth's equator); Land
  on turns with the body. A run's command queue waits while a Go To lasts, so no picture catches one in mid-flight: use `hero boom`'s log.
  Under a giant's radius his air goes on denser and hotter (`air.rs` `AirModel::deep`, SE's polytrope; `AtmoParams::state`, the ship's,
  holds the radius's 1 atm all the way down): Jupiter 17 atm at -100 km, where he falls at 63 m/s.
- The mod's impacts (`viltrumite/impact.rs`; spec F11, step 8): `impact::start` reads the buttons before the frame's keys and before
  `Frame::carry` (a ground punch from a jump or a fall turns him to Hover, and a state changed after the carry throws him by the ground's
  turn, 7.75 m at Earth's equator), and `impact::act` runs the action after his step (`Hero.action`, its layer the sampler's slot 8 (`anim::ACTION_LAYER`), its clock its own: rate 0); a ground punch or a clap holds
  his keys (`Action::locks`). What an impact leaves goes into `Hero.blasts` (8, drained every frame by `update_impacts`), never straight
  into the pools. The pools (`Impacts`: 32 craters, 64 bursts, made at first enable) run while he's on or while they hold anything
  (`ModControl::aftermath` is "the pools hold something", set by `update_impacts` even while he's on, or turning him off would stop them
  before they're marked); a crater is freed only when both he and the camera are `CRATER_FREE_M` (the buildings' `FAR_RANGE_M` + 500)
  away, the camera alone in the aftermath, and never faded before (D3). Anything placed from `hero_move` must use the frame's position
  this frame (`Frame::world(scene, ..)`), never `Hero.world` (last frame's: Earth moves 500 m a frame, and the clap's dust landed 480 m
  off). Craters: `fx_decals` (`hero_fx.wesl` `decal_*`) multiplies the scene before the clouds, from the depth, so it follows the drawn
  ground and takes its light; a crater's middle is re-read from the ground each frame. It leaves alone what stands up (derivative normals:
  computed before any `return`, or the WGSL won't validate) and him: capsules round his bones as posed this frame
  (`impact::BODY_PARTS`, `BodyParts::place` in `update_hero`, `fx::PARTS` at most; an upright cylinder missed the ground punch's fist),
  and the sea (what stands under `CRATER_SEA_M`, 1 cm, over it: Earth's flat coasts are a few cm over the sea). A crater landing in a
  live one grows it (`CRATER_MERGE`): each multiplies the scene. Dust: `fx_pass`'s first draw, premultiplied over; its colour is read from the lit scene round each burst by `fx_dust_tint`
  (a compute pass before the craters, its buffer keyed by the burst's seed), so it's the ground's own colour, light, night and cloud shadow.
  Broken ground is `debris.rs` (below), lit by his light record. In the aftermath that record (and `fx.sun`) is worked out at the crater or
  dust nearest the camera (`draw::aftermath_light`, chained between `update_impacts` and `fx::upload`, the light pass on while there's one):
  frozen at the hand-back, rocks stayed sunlit into the night. The shake turns the clouds' view too (`volumetric_clouds::ViewShake`, read only in a frame it's written). Dev verbs: `hero crater [R]`,
  `hero dust [S]`, `hero splash [S]`, `hero impacts` (logs the pools, works in the aftermath). Scenes: `.optimize/bench/hero_crater.sh`,
  `hero_actions.sh`, `hero_splash.sh`, `hero_keep.sh` (kept, freed at 20.5 km, the mod off), `hero_impact_cost.sh`.
- The Viltrumite mod's sounds (`viltrumite/sound.rs`, spec F10; the live mix over them is `roar.rs`, below): only `play_sounds` spawns the files' voices. Whatever happens calls one function on
  `Hero.sound` (`Cues`), once, the frame it happens (`boom`, `punch`, `thunderclap`, `building_breaks` and so on are ready). Levels read
  `Hero.flow` and `Hero.heat_k` from `air.rs`, nothing else. Stop a voice by despawning it (removing `AudioSink` restarts it). **`wind_loop`,
  `superWind_start`, `wind_end`, `wind_attack_*` are the source mod's super breath: never use them for flight (the user, 2026-11-07).**
  `convert.py` refuses them and `no_breath_sounds` fails if one comes back. A new sound: `sounds!`, `convert.py`'s lists, then
  `python -I re/viltrumite/tools/convert.py --only-sounds NAME`, which also updates `mod.cfg` (every sound must be a `Need`: that's what
  checks it on first enable, and bevy_audio panics on a bad file). No test can listen: `hero sound` logs each loop's volume, pitch, paused
  state and position, `hero sound trace FILE` logs every frame (`.optimize/bench/hero_sound.sh`, `hero_shots.sh`), `hero sound cue WHAT`
  fires a trigger's function. `timing frame FPS` steps by 1/FPS, for frame-rate tests. `print_sound_levels` (ignored test) gives each file's
  real loudness: they differ by ten times.
  Where there's no air everything of his is silent (D12, the user's 2026-11-12: every loop and one-shot times `air_share`, 0 under 1 Pa;
  a silent one-shot is counted but gets no voice, and a playing one follows the air every frame, `Shot::air`); the sandbox's
  sounds and the music don't go by it. `Director::tier` follows the speed
  in every state, a fall's too: what's about Hyper flight goes by `hero::flying_hyper`. A Go To carries him with no velocity of his own: `Hero.flow` and
  `Readout.speed` take the camera's speed over the ground (`Hero.carried_from`), `speed` in `hero_move` stays 0 for his poses. `.optimize/bench/hero_sound_cases.sh` has these cases.

- A body changed for a while (`throw::BodyOverrides`, P6c): `Frame::follow_size` carries an attached hero with his body's
  size before the frame's carry (over the same place of the ground, as high over it; in proportion where it isn't
  loaded), from `Hero::size`, which is `Some` only while an override is set or he is on a body not yet back to its
  catalog size (the first frame of a change takes the catalog size as last frame's). A gone body is in none of his lists:
  on foot he is put in a Hover where he was (`hero_move`), flying he flies on. `ground::footing` asks `Terrain::sea_at`:
  ground a collision dug below sea level is land unless the simulation's liquid shows SE's sea there. Measured: Grounded
  1,136 m below sea level in a crater, Grounded at 90 m over the radius while a merge took Earth from 6,378.1 to 6,375.0 km.

## The 2026-12-25 overhaul (the user: "the sonic boom and flight trails look underwhelming and amateurish")

The work log, with what each pass changed and why, is `docs/viltrumite-overhaul.md`. Film any change (a still says little of a blow):
`.optimize/bench/hero_vfx.sh OUT SCENE` (scenes boom, side, turn, smash, clap, land, high, plasma, run, or `cmds "..."`; the dev verb `film DIR N
[EVERY] [WIDTH]` writes a picture every few frames), `hero_air_cost.sh NAME` for what the passes cost, and `hero_mix.py` to see the sound.
Wait for him to stand (`wait 460` after `hero keys x`) before a punch, or the click is lost in the landing.

- **The air** (`aero.rs`, `hero_aero*.wesl`, `hero_refract.wesl`; noise from `noise3.rs`): one system, `aero_passes`, in the order blur, air, bend.
  `AeroState` holds what is let loose (fronts, rings, gusts, cloud holes, the contrail's points) in the body's frame, set off by `boom`,
  `blast` (all round), `gust` (thrown one way: a punch, a clap, a launch). The vapour cone is thick only for `VAPOUR_BURST_S` after the barrier,
  then `VAPOUR_STEADY` of it, and on foot only the burst. Vapour, dust and plasma in front of him thin out round the line of sight (`clear_of_him`,
  the dust's `before`): he must always be seen. No vapour ring lying on the ground: edge-on it's a flat white band. Plasma hides what's behind it
  (alpha): only added to a day's sky it washed out to white. `cone_bend` fades at the cone's edge, or the scene inside looks cut out.
  What is his is never bent, blurred or copied (`hero_refract.wesl` `his`, `shows_him`: by depth, his cape too, which no capsule covers): the user
  saw "duplicates inside of the player" (2026-12-25). Look at him close up, from the front, past Mach 1, after any change there.
- **The ground** (`terrain/pits.rs`, `pits.wesl`): a crater is a real hole. `Terrain::set_pits` (from `impact.rs` `dig`) moves every CPU height
  (`dent_at`), `PitTable` the drawn ground (planet.wesl's vertices), the plants on it (scatter.wesl `drawn_vertex`) and takes away what grew
  inside (scatter_draw.wesl). The shape is one function on both sides (`shape`, `pit_shape`), and `up` is the way from the body's middle, not the
  slope's normal, or on a hillside the hole walked in isn't the one drawn. At most 16, the nearest, on both sides. The same table's `gusts` bend
  the trees; only `update_aero` writes them and `CloudHoles`, so `hand_back` empties both.
- **Broken ground** (`debris.rs`, `hero_debris.wesl`): 12 bursts, one mesh of 190 stones, their flight worked out in the vertex shader from the age;
  the first `SLABS` are the ground's own plates, turf on top. Its frame is left-handed, so `front_face` is `Cw`: with the default only the stones'
  insides are drawn (it looked like dark tents). The ground's colour comes from `FxInput::tints`, read from the lit scene round each crater
  (`dust_tint`, not where he stands: his cape dyed the dust red), so Mars, snow and the Moon match by themselves. A plate that would stand between
  the camera and him lies down.
- **Dust** (`hero_fx.wesl` `dust_vertex`): a crater's is a curtain, a surge and a column. `BlastKind::Front` tears dust up along the ground as a
  blow's front gets there (bursts born late, age under 0). `hero.rs` `skim` does it under a low fast pass; over a live ocean all sprays go to
  the ocean (`route_sprays`), a low pass's as `Skim` with its own loudness (`controls::skim_loud`): as blasts they were one roar at any height.
- **The camera** (`feel.rs`, `camera.rs`): his place stays exact; the camera hangs on a spring as an offset (`camera_off`), with noise for the
  shake (`view_turn`), roll in turns, `shove`, `knock`, and `hold` (a few still frames at a hard hit). Over land it may come down to `CAM_LOW_M`
  and comes in along its line (`camera::pulled_in`) instead of being lifted: looking up to launch, he used to drop out of the view. Its own floor is
  `FlyCamera::chase_floor_m`, not the sandbox's `eye_floor_m`.
  No braking pose and no tipping back when he slows at speed: the user had both taken out (2026-12-25).
  What the camera, his bank and his cape feel of a turn is how sharp it is (`feel::felt`), never `dv / dt`: that grows with his speed, and past a
  few km/s a 2 degree nudge of the mouse threw him 8 degrees across the view (the user, 2026-12-25). Falling, the cape takes `dv / dt` as it is:
  only then it feels nothing. With fire round him the camera backs
  out past the fire's tail (`fire_m`, `camera::out_of_fire`; `march_plasma` thins it near the lens too); `camera_dist` is how far out it is, all told.
- **Past light** (`past_light` in `mod.rs`, `FaintWarp` in `ship/warp.rs`): the ships' own warp bubble, faint. The camera is always inside its wall,
  so he's never bent; what's nearer than `sky1.w` is him and is never copied, edges too, and all that's far moves together (the Sun's disc left
  behind its glare made two suns). Its view must be the drawn one (`view_turn` and `fov_add` on top of the camera's), or the sky parts at the screen's edges.
  `update_hero` must run before it (`sky1.w` goes by the near plane he sets: with last frame's 1,000 m he was smeared along the star lines), and it
  leaves the solids at their reduced size (`render_scale.rs`), or the picture would sharpen with a jump at light speed. Crop him at full size
  after any change: none of this shows in a small picture.
- **The live sound** (`synth.rs` makes 12 kinds of layer, 4 takes each, at first enable; `roar.rs` mixes): wind by speed, Mach and air pressure, blows with
  echoes and a tail, a hole in the wind when one lands, all in one `Decodable` stream fed by `feed` through a try-lock (`Bus`; the audio thread
  never waits). A new event: `What`, `parts`, `press`, then `hero.sound.tell(What::.., hard)`. The files' loops and shots play under it by
  `LOOP_UNDER`, `SHOTS_UNDER`. Silent without air. `the_mix_for_the_ears` (ignored test) writes it to a file for `hero_mix.py`.
  No stones trickling down after a blow: the user had them taken out (2026-12-25). Don't bring them back, nor `Earth` after a landing.

## Elsewhere

- The buildings' probe the hero breaks buildings by: the scatter's notes (`scatter/CLAUDE.md`).
- The Mods menu (`mods.rs`): `docs/notes/assets-and-mods.md`.
