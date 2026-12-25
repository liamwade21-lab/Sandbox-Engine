# Notes: the clouds, the weather and the gas giants' decks

Part of the project's notes: the top `CLAUDE.md` holds what every session needs, and this file was split
out of it on 2026-11-29, word for word. Read it before working in this area; keep it current when the area changes.

## What it is

`docs/ksp-clouds-notes.md` is how blackrack's volumetric clouds for Kerbal Space Program work (studied
for the clouds plan); what it was learned from (his public C#, the user's download's shaders exported
as GLSL, his wiki) is in `re/ksp_clouds/`, which stays out of git: someone else's code. Take methods
from it, never its code, shaders or textures.

## Gotchas

* Flat shells use their own pages of 16 `CloudUniform` records in `terrain/bindings.rs`.
  Binding 0 holds the page. Binding 11 selects the shell, while `CloudUniform.slot`
  still selects the light record. Binding 25 reuses the terrain gradient table when
  available. Only the flat shell fragment enables `CLOUD_GRADIENTS`. The other
  cover passes and the low memory path use the same `gg_noise` directly.
- Volumetric clouds (`volumetric_clouds.rs`, `volumetric_clouds.wesl`, plan in
  `docs/spec-volumetric-clouds-weather.md`): full-screen passes in `Core3d` after the main pass,
  before render_scale's `SolidUpscaleSet`, drawing into the solids' corner of the main texture. They
  read the depth buffer (the main camera's `depth_texture_usages` includes TEXTURE_BINDING). The
  active body's flat cloud shells are hidden only while the passes draw it (`VolumetricClouds::body`,
  read by terrain.rs). Positions go through "sphere space" (body frame / ellipsoid semi-axes) and the
  camera's altitude comes from f64, so ray-sphere maths stays exact near the surface. GPU time shows
  in `SE_PERF` as `volumetric_clouds/elapsed_gpu`. The cloud cover generators (SE's terra clouds, the
  port's procedural ones) live in `cloud_cover.wesl`, shared by the flat shells (`clouds.wesl`) and
  the volumetric cover map: change them there and check the flat clouds stay identical. The passes
  read the depth buffer as true distances, so their body must be in linear space, not scaled space.
  `VolumetricClouds::active` makes camera.rs `update_nearest` stretch the linear radius over it: a
  nearer moon once left the planet compressed and its clouds missing (fixed 2026-11-03). Ground shadows:
  `planet.wesl` `cloud_shadow` reads the cover map, the shadow record and the shadow map
  (`CloudShadowAssets`, bindings 27-31 of `PlanetMaterial`) and the weather cube (32, with the cover's
  sampler). The shadow map (`shadow_gen`, 40 km around the spot under the camera) and the cover's
  shadow farther out must give the same light, or a bright square of ground follows the camera (it did
  three times): both a quarter under thick cloud; near the camera the ground takes the map's shapes at
  the cover shadow's mean darkness (the map over its last mip, 8 texels of 10 km, times the cover's
  shadow: a patchy cloud lets more light through than an even one); both follow the star's ray over
  the round body (`cloud_cover.wesl` `climb_dist`: over flat ground a low sun's ray passed above the
  clouds); both go on past the terminator (cut there, the shadows ended in a line).
- Weather (`se_core/src/weather.rs`, `volumetric_clouds/weather_sim.rs`, `weather_sim.wesl`): the
  derived weather is a pure function of climate, place and date; its maps (two dates 10 simulated
  minutes apart, weather + wind layers) are made on a worker thread, at once on arrival or a date
  jump. A GPU simulation (cube 6 x 128 x 128: storm activity, stable air, anvils) runs inside
  `clouds_pass` before the trace and writes the weather cube the clouds and the ground read. Its rules
  (`SimClock`): live within 20 radii up to x1000; faster, farther or backwards it follows its seed state;
  paused it is frozen; a new body or a date jump seeds it at once. Near the camera the noise drifts with
  the wind (`CloudView` `noise_off`/`detail_off`/`motion`, also used by the reprojection).
  `SE_WEATHER_SIM=0` leaves the simulation's cells out (comparisons); `SE_WEATHER_NEUTRAL=1` turns
  the derived weather off as well (the cover exactly as SE's map or generator makes it). The cover a
  layer gets is `cloud_cover.wesl` `weather_cover` (the weather and the opacity on SE's cut cover:
  `se_cut` once, on raw map or generator values; the cover map is stored already cut), used by
  the march, the rain and the ground's cloud shadows: keep them on it. The weather must keep SE's
  cloud map recognisable: stronger terms once made Earth's storm track a beige overcast from orbit.
  `cargo test -p se_core print_cover_stats -- --ignored --nocapture` prints the weather's effect. Dev commands for weather tests:
  `timing frame` (a fixed 1/60 s a frame, so runs reach the same date whatever their speed), `resume`
  (undo `pause`), `switch KEY on|off` (a render switch such as `ShowRain`, for on/off comparisons).
- Weather sound (`volumetric_clouds/audio.rs`) reads the same `local_precip` and eight flash slots as the image
  through `weather_listener`. Keep the two GPU records and Rust copies in sync. One small readback can be in flight.
  Never wait on a GPU buffer or a lights tile. Each bolt uses the first return stroke and the wrapping effects clock.
  Keep the event in the body's frame. A date jump or change of world discards it. The mixer runs at 48 kHz stereo.
  Keep decoding on a worker and file access out of the callback. With `SE_WEATHER_AUDIO_TRACE=1`, compare the flash
  and arrival times in a live run. See AGENTS.md for the live and offline tests.
- The clouds' plan since 2026-11-03 is `docs/spec-clouds-v3.md` (one cloud system, the Flight
  Simulator look, speed first). On High and Ultra the ray-march draws the active body's clouds at
  every height; SE's flat shells only cross-fade with it between 40 and 60 radii (`CloudView::lod`,
  `VolumetricClouds::flat_hidden`; there clouds.wesl reads the weather cube and the `CloudShadow`
  record: key.w the weather's share, sun.w the shells' share, layer_b.w the layer index + 1), and it
  fades in over 1 s once ready. The earlier hand-over (flat shells from orbit down to 15x the cloud
  tops, docs/spec-cloud-lod-and-popping.md) was dropped: while the flat shells drew the clouds, the
  trace's rain shafts showed through them as dark patches, and it saved nothing near the ground.
  Whatever lies under the clouds (rain, fog, dust) must stay in the same march as the clouds, so they
  hide it. `SE_CLOUD_LOD=0` is the old hard switch without fades (comparisons).
  The cover map is 2048 a face (`COVER_SIZE`; catalog maps composed from SE's level-4 tiles, a thread
  a face). Each layer gets a stack of detail cover patches (`volumetric_clouds/detail.rs`,
  `DETAIL_LEVELS` 3, 2048 texels, Earth 800 / 1,600 / 3,200 km across, in the layer's frame, each made
  below 3.5x its half-width and re-centred after a quarter of it; catalog maps from their deepest
  tiles on a worker thread, generated layers by `cover_patch` on the GPU, one a frame); `cover_at`
  takes the finest that holds a point at its footprint (`CloudView::detail`, binding 19). The near
  pass traces the first 4 km of the rays (Ultra; High 2 km), at half the solids' size, a quarter of its texels a frame, with its own
  history, over the far trace (`CloudSize::params.w` the ray part, `CloudView::lod` z/w). The far
  trace does one texel of each 2x2 block a frame in turn (`CloudSize::trace`, `SE_CLOUD_QUARTER=0`
  all; the resolve reprojects each texel by the trace's distance, which must be the real scene
  distance for a clear texel: capped at 10,000 km, orbiting a planet turned its clouds into blocky
  ghosts, and a texel whose ray misses the cloud shell is always clear); the march takes long steps through clear air (`maybe_cloud`: never step back over what was
  sampled, that once hid whole decks) and the light from 20-40 km on comes from the cloud above
  (`light_column`, the area's mean: a low sun crosses the gaps). The composite sharpens far clouds to
  full resolution by the cover (`cover_tau`, the resolve's second target). The weather's own cloud is
  shaped by a baked pattern map (`weather_pattern`, `CloudShadowAssets::pattern`, binding 27; planet
  material binding 33) through `cloud_cover.wesl` `weather_shaped`: the march, the rain and the
  ground's shadows all use it (the flat shells not yet). `SE_DETAIL_COVER=0`, `SE_NEAR_PASS=0` leave
  parts out; `SE_CLOUD_REFERENCE=1` draws the reference to judge shapes and light against (every pixel
  at full size traced every frame over the whole ray, twice the steps, no history: slow); the dev command `vclouds 0|1|2` switches the 3D clouds off/High/Ultra within a run (flat
  vs 3D pictures; note the flat shells then draw without the weather). The march (`trace`) is nearly
  all of the clouds' cost; the worst case
  so far is the user's planet RS 8514-3620-1-7-69 1 (one layer, then a high veil at 14-18 km, and the weather's cloud): 11-16 ms
  at Ultra 3440x1440 before the plan, 1.4-2.7 ms after its step 4 (`.optimize/bench/rs8514_ultra.sh NAME "extra commands"`; planet 2's
  thin high layers ~5.5 ms looking around). Since 2026-11-04 that layer is cumulus heaps at 10.7-17 km, 1.2-1.8 ms.
- Layer heights (`layer_volume`) count from the ground's middle (`Terrain::ground_mid_m`: the middle of
  the relief, never below the sea; SE's generated layers stand on it). Every body's lowest layer is the
  lower atmosphere's cumulus, as Earth's (at most 9 km deep; an opaque map like Venus's stays a sheet).
  Once only a lowest layer under 15 km above the radius was cumulus: dry worlds with 20 km of relief
  (the ground's middle 10 km up) then got veils alone (the user: "procedural planets are missing the
  detail"). Earth's middle is 0.
- The far trace's steps grow with the distance from the camera (`step_rate`: q t, q bisected so the
  steps cover the ray's pieces inside the cloud bands, at least 0.004 t), and a sample's footprint is at
  least a quarter of its own step. The march goes through the cloud bands alone (`ray_piece`,
  `CloudView::bands` from `cloud_bands`: the layers' heights merged where they overlap), skipping the
  gaps between layers, each piece from its own jittered start. With the whole shell from the lowest
  layer to the highest as its path, a moon's heaps under veils 70 km higher got km-long steps: rings
  round the spot under the camera, heaps that appeared only lower down. Cloud density must stay inside
  each layer's bottom..top (the march never samples outside the bands). Each piece gets at least 8
  steps and starts jittered over its whole first step (`march_dt`): with 2 km steps over a 4 km layer
  and a start jittered over less, whole features came and went as the camera's height changed. With even steps (path / MAX_STEPS) a ray skimming a layer from inside it (150-300 km) had km-long
  steps next to the camera: the heaps there became the layer's mean, a flat band over the far heaps'
  tops that zooming in magnified (the user's 2026-11-04 video, a 10 degree view). The near pass keeps
  even steps.
- Night light: the clouds take the further lights as the ground does (`BodyLighting::extra`: other
  stars and planet shine; `CloudView::extra_dir` / `extra_light`, `night_light` in the shader, no light
  march of their own; their haze too) and SE's `AmbientLighting` (`sun_light.w`; the flat shells take
  it as well). The sun's light march is skipped where the sun has set (`tw_l` 0). Without these the
  night side's clouds were black over a moonlit ground. Test with `photo 2` (auto exposure, as the user
  plays) and Earth under a full moon (2026-11-24 14:53, 20 N 137 E is midnight under it).
- Lightning in `weather_sim.wesl` uses eight storm slots. Three search locally, three regionally and
  two globally. A storm's activity is B in the effects cube. The origin and seed stay fixed through a
  leader and its return strokes. `weather_geometry.wesl` shares the channel shape between simulation
  and drawing. Each `StormFlash` takes four vec4s in the buffer allocated in `weather_sim.rs`.
  The last two are points on the trunk for lighting the air and the ground. Keep these and the 256
  segments per flash in sync. Only the air in front of a bolt below the cloud base should hide it.
- Cloud shapes (the clouds plan's step 5): cumuliform layers are fields of heaps (`layer_density`,
  `heaps`): the shape noise, spread evenly over 0..1 by a logistic fitted to its distribution (about
  0.833 +- 0.041: se_core `cargo test -p se_core print_shape_quantiles -- --ignored --nocapture`; change
  the shape volume and refit it). Two wide 3D patterns pick where heaps stand. Sampling only the
  base extruded every small patch into a pillar. Height follows width and only strong convection
  over a broad field grows storm towers. The patterns repeat together every 32 tiles. Keep
  `HEAP_TURN`, the frequencies and `weather_sim.rs` `drift_phase` in sync so there is no jump
  when the wind wraps. The cloud types blend their tops (`type_top`, `type_height`) by weight, never their
  densities (that stood faint 8 km towers over every heap). Keep `heaps_ceiling` (the clear-air test's
  limit) and the mean curves (`type_density`, the far mean and the light from above) in step with
  `heaps`. Cloud types come from the regional cover (`regional_cover`, the cover map's mip 2), not the
  local one: SE's maps give each cumulus blob a cover near 1. The weather's own cloud (`weather_shaped`)
  must fade out with its share, never switch on at a level: a switch at 2 % cut its clouds into
  saw-tooth walls along the weather cube's texels.
- Cloud light (step 6): the light volume (`LightVolume` in volumetric_clouds.rs, `light_gen` and
  `light_at` in the shader, bindings 28-30 of the trace's group): 160 x 160 x 32 over the layers within
  60 km of the spot under the camera, two of them, the back one built 4 slices a frame, swapped when
  complete; only while the camera is within 30 km of the clouds' top. The march takes its first three
  light steps itself, the rest from the volume. The march (`trace`) is compiled twice (`HEAPS` set or
  not, `CloudPipelines::trace`): code compiled into it costs registers even where it never runs (the
  solid types' code slowed a body of veils alone by a third), so measure the user's planet
  (`.optimize/bench/rs8514_ultra.sh`, heaps) and a body of veils alone after adding to the march.
- Weather effects in `volumetric_clouds.wesl` use `media` for rain shafts, fog and dust. Each gets
  its own height interval, clipped against the scene, sea level and the near and far passes. The
  full resolution `weather_fx` pass draws the ground light and splashes. `weather_vertex` draws
  bolts, drops and flakes with depth testing in `weather_fragment`. The particle periods divide
  the 32 m CPU wrap. Surface hits use a 64 m wrap. Keep both in sphere metres for precise motion.
  The effects clock (`Drift::fx`) runs at most at real speed and stops when paused. Bodies with an
  atmosphere but no cloud layers also get fog and dust.
- Distant clouds and fog share a buffer. `cover_tau` may only sharpen a visible layer in front of
  the terrain from above. A far side intersection once drew speckles over the ocean. Use the actual
  shell radius in `CloudUniform.params.w` for table lookups. The triangle height draws a grid on
  coarse shells. A single opaque map such as Venus uses R for cover and GBA for the colour in the
  volume cube. Fade the whole column after it hides the rain underneath.
- `planet.wesl` `weather_reflection` shades the near ocean from above on the active weather body.
  It uses the atmosphere tables and the local cloud shadow map to estimate the reflected sky.
  The water below and its sun glint already include the shadow. Avoid dimming the sky a second time.
- In Git Bash run `bash .optimize/bench/weather.sh` for fixed views and checks of Venus, Earth,
  ocean fog, rain impacts, pause, snow, lightning and cloud height over the ocean. It prints the capture directory.
  `SE_WEATHER_DEBUG=1` draws a weather map at the top of the screen (red rain, green convection, blue
  fog, orange dust, cyan flashes, white dot the camera): use it to find test spots before taking
  pictures. Flashes last about 0.3 s, so a single screenshot rarely catches one.
- SE's gas giant cloud generator lives in `gas_giant.wesl` (noise primitives, `gg_height`,
  `gas_giant_cloud`), shared by `planet.wesl`, `brown_dwarf.wesl` and the volumetric giant decks.
  Change it there and check flat Jupiter stays identical (it was pixel-checked when split out).
* `far_share` resolves a cloud in stages. For broken cumulus blend transmitted light over
  a representative depth. Mixing densities here leaves a blanket until the last part of the approach.
  Keep `mean_column` and the single layer bound in `ray_piece` tied to `type_depth`. Check High and Ultra.
* Giant maps start loading above the visible decks. `keep_camera_above_ground` checks this frame's
  switches and captures. The last frame's active body can strand a fast dive at the flat surface.
  `system::OpaqueDeck` hides the sphere, corona, sky disc and flare under a thick deck. The sky supplies
  diffuse light until the mapped volume is ready. Test both quick jumps and ordinary descents.
- Gas giants' volumetric decks (`giant_specs`, `giant_sample`; on by default, `SE_GIANT_DECKS=0` off)
  fade in within 6 scale heights of the cloud tops and must match SE's flat bands there: a deck point's
  light counts the cloud above it from the main deck's own top there (`giant_sample` puts that column in
  the sample's `wx.x`), never the deck's mean top (that made belts five times too dark); they take the
  atmosphere's haze down to the radius (the tables' ground) like the ground; a catalog giant's colours
  come from its own colour tiles (`compose_face` with a tint, cover kind 5 with `kind.y` 1), else SE's
  generator. The rings shade every body's clouds (`ring_shadow`, in the body frame: in sphere space a
  flattened giant's shadow fell in the wrong places) and SE's rings winter fades a giant's deck. The
  camera may go down to 10 scale heights under a giant's radius while the passes work on it
  (`giant_floor_m`, terrain.rs `keep_camera_above_ground`; `trace` takes out of the depth only the flat surface, by the ray's own hit with the radius, so a ship or the hero in front of it stays in front of the decks); below the radius terrain.rs hides the
  giant's flat bands (seen from below, their nodes' skirts were a grid of lines). A hot giant's decks
  glow as its bands do (`deck_glow`, `CloudView::glow` from terrain.rs `thermal_uniform`; hotter with
  depth below the main deck's top, `giant_sample` puts that depth in `wx.y`), and a glowing atmosphere's
  light is in the decks' haze (`glow_atmo`). A collision's heat on a giant (Throw): the trace binds its draw maps'
  `state` (binding 32, `CloudView::surf`, `surf_turn`; a 1x1 stand-in on every other body, so no pipeline changes at a
  throw) and `deck_tile_glow` adds the hotter of the two glows (`throw/CLAUDE.md`). Giant lightning: `sim_flash` with
  `flash.w` 2 (`giant_storm` cells, flashes about the main deck's base). Compare with `SE_GIANT_DECKS=0`
  and `photo 0` (fixed exposure); find a giant's day side first (look down from 3,000 km at four
  longitudes).
- The clouds' weather makes the user's planet 2 spot (25.46 N, -48.19) clear: it lies in a dry
  subtropical belt. Cloudy test spots change with the date; check orbit pictures first to find one.
- Holes (2026-12-25): `CloudHoles` (up to 8 capsules in the body's frame, set by the Viltrumite mod's `aero.rs` along his path and round a boom)
  goes to `CloudView::holes`; `still_there` in `volumetric_clouds.wesl` thins the density inside. The count is 0 with no holes.
