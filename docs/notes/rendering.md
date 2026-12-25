# Notes: the ground, flattened planets, GPU pipelines, slowdowns over a session

Part of the project's notes: the top `CLAUDE.md` holds what every session needs, and this file was split
out of it on 2026-11-29, word for word. Read it before working in this area; keep it current when the area changes.

## Terrain and volume rendering

* Use `STANDARD_GROUND` only when the patch has no lava, collision maps or giant bands and is
  not the water surface. Derive it from the material snapshot so the same change that binds
  or clears an impact also selects the matching shader. The full and standard variants must
  both be warm before a vertex noise upgrade. Hide any vents still waiting for their maps.
* The city and vegetation pass writes color and depth before opaque terrain. It must use the same
  attachments, samples and viewport as the main pass, including reduced solids. Nearby ground
  patches draw first. The edge walls share the mesh and draw after its grid. Keep the ordering
  in `terrain/order.rs` so a nearer patch can hide the next patch's walls before they are shaded.
* `scatter::CellSearch` shares the same cell cone across vegetation and city searches. Each change
  in camera direction, altitude or radius invalidates the distances. Retain the order of the walk
  because it also sets which cells are populated first.
* Scatter reuses height trees only with the same terrain revision, slots, cells and jobs. Incomplete
  trees retry. Keep active atlas pages marked as used, update the eye and surface orientation every
  frame and send placement jobs in current distance order even when reusing the trees.
* Terra noise can reuse a 70 × 70 × 70 gradient table built once by the GPU from
  `gg_hash`. The last plane repeats the first on every axis. The table uses about 5.2 MiB.
  Below a 2 GiB budget, or before the table is ready, use the original calculation. Keep
  binding 25 unfiltered. Airless worlds still need the 64 × 64 × 64 cellular noise there.
  Flat cloud shells can read the same gradient table. Volumetric cover still uses the original hash.
  `TerraClimate` and `TerraFine` enable `TERRA_GRADIENTS`. The latter uses the regular
  `Terra` vertex layout on tiles under 6 km across. Select the shader once per tile.
  Warm both fine variants last and use the ready `Terra` pipelines in the meantime.
  On larger tiles and `TerraPartial` the scattered texture reads cost more than the hash.
* `terrain/bindings.rs` packs 16 immutable patch uniforms per page at binding 0. Binding 15 picks the
  ground slot. Flat clouds use a separate page per 16 records with the index at binding 11.
  Ground and edge walls share a slot. Water has its own. Binding 37 holds biome tables shared
  across the body. When collision maps change, replace the shared patch and start with an empty
  uniform cache so queued frames keep their old maps and values together.
* Large nebulae use `nebula_raymarch/grid.rs` to march up to two visible volumes before transparent
  meshes. Keep the direct shader for small volumes, full quality, captures and other cameras.
  The grid can skip a pixel only if depth hides its whole filter footprint, including all MSAA samples.
* A large accretion disk can use a separate gas pass. The lens still traces the center ray per scene
  pixel. The sign of the stored optical depth keeps gas on the correct side of the shadow. Keep the
  extra sky rays at the photon ring and on stellar surfaces. A missing gas pass binds the small noise
  image and the lens does the whole trace itself.
* Both use `VolumResolution` with a minimum scale of 0.5. A scale of 1 keeps one sample per scene
  pixel. Each temporary target is limited to 1/128 of the available graphics budget and 64 MiB.
  Above either limit the game renders directly. This setting never changes the solid scene resolution.
* At black hole quality 3, the sky refreshes one side per frame plus any side that has moved by
  10% of the current distance to the hole since its own capture. Keep a separate position for each
  side in `blackholes::EnvCapture`. Using the last full capture for all six caused regular stalls
  in orbit. Quality 4 and large jumps still refresh the entire sky. The ship can request this too.

## Pits (the Viltrumite mod's craters, 2026-12-25)

* `terrain/pits.rs` digs real holes in the ground: one table of 16 pits and 8 gusts (`PIT_BUFFER`, 1,424 bytes, written in place only when it
  changes), bound by the ground (material binding 43), the scatter's cull (binding 23) and its draw (group 0 binding 8). With no pits the
  vertex shaders stop at the count, so the ground is as it was.
* `Terrain::set_pits` gives the CPU heights the same holes (`dent_at`); `node_vertices` stays without them, as with Throw's dents.

## Snow

* `terrain/snow.rs` adds the banks to the same height samples as collision. The coverage uses
  the body's ice, water, climate, relief and maps. Hot ground, water and cliffs shed the snow.
  Keep `Climate::cover` and `settled_snow` in `snow.wesl` together. The same climate travels in
  `biomes.climate[11]` for every patch. The ground shader blends from the walking grid to the
  snow line on the underlying terrain. Coarse parents use that snow line even during a rapid descent.
  Only small surface details should disappear with distance. Keep the colour of mapped ice on
  icy moons. On temperate mapped worlds, lowlands can thaw while peaks stay white. The plant
  pages carry four cover samples.
  Run `bash .optimize/bench/snow_distance.sh` after changing either snow calculation.
* `terrain/snow/mesh.rs` bisects triangles on workers. It swaps the drawn mesh only when ready
  and restores the ordinary patch on exit. The two sides of each shared edge use the same
  midpoint. The finest cuts follow the soles. The banks affect movement, the last few
  centimetres of crust, tread and displaced powder affect the drawing.
* The terrain material reuses the ground direction attribute for coverage and compression
  when its third component is 2. The shader recovers the direction from the local position.
  This happens after making the water mesh. Lava vents have their own vertex path.
* `terrain/snow/tracks.rs` keeps the last 192 impressions in body coordinates. A tile uses
  up to 48 nearby soles, pads or grooves. Each sliding contact owns its own trail. A straight
  section grows in place until the path turns or reaches 1.6 m. Break it when contact ends.
  The asynchronous local weather sample fills depressions in 16 stages even with sound muted.
* The mesh worker groups repeated changes to a moving track. The first mark and changes of
  detail go through immediately. An active trail can move again before the worker finishes.
  Show its completed section at the same detail while the newer version is being built.
  This keeps the track visible behind fast wheels. A pressure mark changes the drawn crust.
  Loose props also lose speed on powder. Signs of a landing never change the flight solver.

## City lights

* Use the local elevation of each sun for twilight in `ground_light.wesl`. The spare channel of
  a secondary light's colour carries its stellar intensity. Moonlight and reflected light still
  illuminate the surface. They must never switch off street lighting, windows or Earth's maps.
  Ring and cloud shadows shade the ground without triggering a stripe of daytime city lights.
* Volcanic settlements use `terrain/setback.rs`. Grids at levels 2 and 6 keep large molten
  lowlands clear. Each local vent instead has a footprint that scales with its radius. The R8
  image uses the free lights slot on generated ground. Keep it separate from permanent glow maps.
  The last 16 vectors in each scatter page mark blocked street cells. Keep the Rust and shader
  page sizes in sync. Test a populated rim on `2MASSW J1338261+414034 4.3` at 24.047685, −9.80.
  The old inlet at 14.89, −15.91 should now stay solid.
* Run `bash .optimize/bench/city_lights.sh` to repeat the night views and lava checks.

## Lava

* `terrain/lava.rs` passes through the original terrain `LavaLevel`. For a missing value,
  use the existing `SurfaceKind::Lava` fallback. The fragment shader evaluates the same
  temperature field as the old terrain colour and uses the lava slot's actual share of the
  biome blend. Only those contributions feed the animated crust. Ordinary light on hot
  rock, a gas giant or a city cannot place a lake. At distance use the original colour.
* A permanent lava map such as Io's `Io/Lights-SE` supplies its own footprint. Preserve
  that map even on a body with `NoLava`. Generated terrain has no separate lake height.
  Its normal texture keeps all eight alpha bits for the coast. The CPU height bound is
  only for keeping structures clear and culling vents. It cannot add lava.
* Do not use volcanic activity, `Completion.lava_coverage`, tidal power or an area target
  for placement. A thrown rock's bulk temperature controls its glow. Impacts use
  the collision map's existing layer 3 alpha for exposed melt.
  The camera window checks that channel before allocating vents at a collision.
  As bedrock melts from 1250 to 1750 K, traces of water can remain on individual simulation
  cells. Fade the sea over this range to avoid rectangular gaps in a hot crater. Keep ice and
  snow cover and the simulation's actual water amounts intact.
* The clock in `cloud_sh.map_e1.w` advances with simulation time even with clouds hidden.
  Only nearby visible terrain draws vent meshes. The GPU tests each launch site against
  the current heat. See `.optimize/bench/lava.sh` and `.optimize/bench/flight_visuals.sh`.

## Gotchas

- Flattened planets (Earth, Saturn, fast-spinning giants) are drawn on an ellipsoid. Any shader
  maths that uses a sphere (atmosphere tables, camera height) must undo the ellipsoid per axis
  first, as `planet.wesl` `table_local` and the sky shell do. Dividing by one radius left
  flattened giants mostly flat blue.
- Ground shader: on procedural worlds' fine nodes the colour generator's kilometre-scale noises are
  worked out per vertex (`planet.wesl` `SELENA_AT_VERTICES`, `TERRA_AT_VERTICES`,
  `TERRA_CLIMATE_AT_VERTICES`, chosen per node by terrain.rs `vertex_noise`), coarser nodes per
  pixel; both paths must keep calling the same `selena_noise` / `terra_noise` /
  `terra_climate_noise`. A new noise term with features finer than kilometres stays per pixel (or
  gets its own frequency in `vertex_noise`). Terra nodes too coarse for all of `terra_noise` split it
  (`TERRA_PARTIAL`, since 2026-11-04): the vertices carry its warp and each sum's coarse octaves
  (`vertex_octaves`, passed to the pixels as a flat value so the two stages never disagree), the
  pixels add the finer ones (`ter_fbm_from`, the same points and amplitudes as `ter_fbm`), and a pixel
  that keeps fewer octaves than the vertices works the whole sum out itself. `from` is a reserved
  word in WGSL (a shader using it fails to compile and the ground vanishes).
- The ground grid and its edge walls now use one opaque draw and one material. The walls cover
  gaps next to coarser neighbours. An older combined mesh shaded many hidden walls because tiles
  arrived in arbitrary order. Keep the grid indices first, draw nearer neighbours first and keep
  `discard` out of the ground fragment so early depth rejection works.
- What the ground costs (2026-11-04, Ultra 3440x1440, `main_opaque_pass_3d`): found by switching one
  part of planet.wesl off at a time in a copy of the exe with its own `assets/shaders` beside it (the
  exe reads those first; run the benches with `PORT_BIN=` that copy, so the repo's shaders stay as
  they are). The pixel shader alone is nearly all of it (a flat colour: 2.5-3 ms is raster, vertices
  and MSAA). Near the ground on the user's planet: the soils (within 2 km) ~7 ms, the sample layers
  3-4, the haze 1.7, cloud shadows 1.6, the normal map's jitter 0.3, sky light 0. From altitude SE's
  colour noise per pixel on coarse nodes is about half (the moon 5.1: the colour generator is ~80% of
  the ground from 13 to 350 km). Code that never runs cost nothing measurable (a far-only shader
  without the soils, a terra-only one: no gain). Probes that change the colour also change which
  soils the ground picks, which moves the soils' cost: read them with care.
- A Rust GPU record and the WGSL struct a shader reads it as must change together: one side alone still builds, and shows
  only as a wrong picture or a pipeline that fails when first made. `crates/se_engine/src/shader_text.rs` (tests only) reads
  both files' text: `assert_same_record(&source("FILE.rs"), "RustName", &shader("FILE.wesl"), "WgslName", consts, structs)`
  fails when a field, its place, its type or an array's length differs; `array_len`, `var_type` and `const_value` check a
  number a shader writes out. Tied so far (2026-11-29): the Sidewinder's palette, lights, scene and shadow records, the
  headlights' beam record, the hero's frame, light and effects records with the ground's records the frame nests
  (the atmosphere's `AtmParams`, the light's `PatchLight` and its `EclipseLight`), the ship's shade record (the older test in
  `volumetric_clouds.rs`), the ground's own (`PlanetUniform` with its biome tables, the cloud layers' `CloudUniform`, the
  clouds' whole `CloudShadow`, the generator's `TgParams`) and the scatter's (`BodyGpu`, `CameraGpu`, `MaterialGpu`, and the
  structs both scatter shaders declare: `Inst`, `Model`, `Camera`). A new record gets its one line in its own file's tests.
  That reader compares names, order and types, not bytes: a record tied this way must derive `ShaderType`, which lays it
  out as WGSL does. A plain-bytes record (`#[repr(C)]` with `bytemuck::Pod`, as the scatter's `ModelGpu`, `CellGpu`,
  `PageGpu`, `PlaceJob` and the probe's four are) is laid out by Rust's rule instead, so it has its own check:
  `assert_same_bytes(rust_src, "RustName", wgsl_src, "WgslName", renamed)` works out both sides' byte positions (WGSL's
  alignment rules, nested structs taken in place, padding fields ignored) and fails when a scalar's kind or place, a
  field's name or the size differs; it gives the size, to compare with `size_of`. Every one of these tests was seen to
  fail with its shader changed alone (a one-sided edit, the built test exe run, the file put back).
- GPU pipelines (`pipeline_watch.rs`): Bevy builds each one the first time something draws with it,
  and nothing using it is drawn until then; the NVIDIA driver takes 5-6 s for each planet.wesl
  variant on a cold start. `WARM_ORDER` prepares ordinary and special ground for each of five noise
  variants, the sea shader and two optional `TerraFine` variants. Add new variants there. Nodes use
  `VertexNoise::None` or a ready `Terra` pipeline while waiting for their own (`NodeNoise`,
  `upgrade_node_noise`). This keeps the planet visible during loading and landing.
  The loading screen (splash.rs) waits until the first view is
  loaded. se.log lists each pipeline that took over 0.5 s. A settings change that changes the view's
  pipelines (MSAA) still builds them on demand: the ground can be missing for seconds after it.
- Slowdowns over a session (the user plays for hours; test runs start fresh): measure with
  `.optimize/bench/session_explore.sh NAME ROUNDS [ENV=..]` (the same two views each round between trips;
  `session_table.py` prints the table) and read the counts `SE_PERF` writes per segment, `cpu_main`,
  `cpu_render`, `cpu_graph` (the render graph: recording, finishing and submitting command buffers) and
  `wgpu_peak`. wgpu sizes every pass's tracking by the most buffers and textures EVER alive at once (a
  peak never comes down, only a restart clears it), so one moment with too many GPU objects slows every
  later frame: this was the user's 80 to 40 fps. Keep the peak down: a limit on every cache of GPU
  objects (at most `PORT_LAND_NODES`, 4000, terrain nodes, the tile textures `TEXTURE_CACHE_MB`), a pool
  instead of a buffer per object, and shared terrain pages and biome tables as described above. se.log says
  "wgpu: a new peak" every 2,000 buffers. Flat cloud shells are made only
  for nodes down to `FLAT_CLOUD_MAX_LEVEL` while the 3D clouds draw the clouds; when flat clouds are
  really drawn (`TerrainQuality::fine_flat_clouds`: clouds off, capture views) the drawn nodes get theirs
  on demand (`shell_jobs`). `SE_FLAT_FINE=1` makes them all for comparisons. When comparing GPU times
  alternate back to back (`ab_nodes.sh`): a capped or unfocused window clocks the card down, and rows with
  GPU 0.00 mean the window was minimised. A test's `agl M` stays on until `agl off`. A per-system timeline: build
  `CARGO_TARGET_DIR=target-trace cargo build --release -p se_engine --features bevy/trace_chrome` and run
  that exe with `TRACE_CHROME=FILE` (about 2 GB a minute; `perf NAME` marks a `perf_mark` span).
- Throw's changed ground (P6a; `throw/CLAUDE.md` "The hit planet's ground"): `PlanetMaterial` binds two more textures
  (35 `surface_state`, 36 `surface_look`, read only with `textureLoad`) and `PlanetUniform` has `surface` and
  `surface_turn`. On every body but a collision's target they are 1x1 black stand-ins (`DefaultTextures::black`,
  `black_array`) and `surface.x` is 0, so the layout and pipelines never change and the ground reads nothing (one uniform
  branch). A target's node materials are rewritten when its collision's maps come and go (`apply_surface_draw`, 64 nodes a
  frame). The vertex stage adds `surf_vertex_dent` (metres along the radial up, Catmull-Rom: no facets at 20-40 km
  texels; the poles read one mean value, so the vertices meeting there agree); a dent of exactly 0 leaves the vertex as it
  was, and a pixel whose weight is 0 is SE's own bit for bit. Anything else that places the ground's vertices must add the
  same dent, through `usim/surface/dent.wesl` (the scatter's `drawn_vertex` does, P6b: the maps are its bindings 21-22,
  1x1 stand-ins elsewhere; `terrain::node_vertices` stays undented, the shaders add it). The CPU heights add it too
  (`Terrain::set_dent`, `throw/surface/walk.rs`). Bevy uses the undented mesh bounds for culling. Grow the box
  shared by a node and its edge walls by the largest dent (`pad_dented_bounds`) to avoid holes near the view's
  edges. SE's sea under a changed ground fades by the tile's liquid water (`Surf::tile_sea`; the 3D sea is not cut at
  half; molten rock is not water, P8d). The crater's glow (P8d) is in the star's surface radiance (`surface.w` undoes the
  draw maps' storage scale): the ground turns it into its light's units exactly as SE's `thermal_emission` does
  (`luma(e_sun) · thermal2.x`, times `levels.z`), so a hit planet glows as SE's lava at the same temperature, up to the
  knee (`tune::GLOW_KNEE_K`, above which it grows by log2 to at most `GLOW_MAX` times; the knee itself at most
  `GLOW_KNEE_LOCAL` times the sunlit ground there; the one copy is `usim/blackbody.wesl` `knee_glow`). The weight is
  already in it. A
  gas giant's volumetric decks read the same `state` map (the trace's binding 32; a 1x1 stand-in elsewhere).
