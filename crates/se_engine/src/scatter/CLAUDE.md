# Notes: the scatter: vegetation, cities, civilizations, Megaton Rainfall's assets

Part of the project's notes: the top `CLAUDE.md` holds what every session needs, and this file was split
out of it on 2026-11-29, word for word. Read it before working in this area; keep it current when the area changes.

## What it is

`docs/spec-vegetation-civilizations.md` is the plan for vegetation and intelligent civilizations (the
user's interview of 2026-11-04 is in its Decisions table). Its reference is the game Megaton Rainfall
(the user's GOG copy in `C:\Users\liamw\Downloads\Megaton Rainfall`): how it draws plants and cities is in
`docs/megaton-rainfall-vegetation.md` and `docs/megaton-rainfall-cities.md`; its text files and shaders
are unpacked in `re/megaton_rainfall/extract` and the scripts that read its formats are in
`re/megaton_rainfall/tools` (both out of git). Its methods are learned, not its code; its assets (trees,
grass, facade kit, window textures, roads, props, cars) the user chose to reuse. Since 2026-11-05 the
ones the port uses are copied into the project (`crates/se_engine/assets/mr`, the user's decision: the
port must work without the game installed). Since 2026-11-09 the user ships that copy with the port
(in its assets folder), saying the files are free to use.

## Gotchas

- Megaton Rainfall's assets (vegetation and cities plan): `se_core/src/mr.rs` reads its archives,
  models and materials, `se_core/src/dds.rs` `parse_dds` its textures (every mip and layer),
  `se_engine/src/mr_assets.rs` makes Bevy images and meshes (`MrAssets` resource). The port reads its
  own copy of the files it uses (`crates/se_engine/assets/mr`: the 16 trees, their textures, the
  generated species' barks and branch cards, the grass, the window array, the street furniture, 14 cars
  and their textures, `Data/global.txt`; 85 files, 57 MB; `MrInstall::open_copy`), the install (`--mr-path` / `MR_PATH`, default
  `C:\Users\liamw\Downloads\Megaton Rainfall`) only when the copy is missing. A new use of one of its
  files must add it to the copy: list it in `scatter::library`'s ignored test `copy_megaton_rainfall`
  and run it (`cargo test -p se_engine --release copy_megaton_rainfall -- --ignored --nocapture`); the
  `mr` tests still read the install. A model's own embedded material is the source for most props (global.txt lacks them);
  `MrInstall::resolve` picks. A few textures its models name are not in the game's files
  (`brick_1`..`6`): draw those with a neutral texture, never fail.
- GPU scatter (`scatter.rs`, `scatter/`, `scatter.wesl`, `scatter_draw.wesl`; the vegetation and cities
  plan's step 2): objects on the ground are placed and culled on the GPU from fixed cells (the quadtree's
  nodes split to at most 800 m) and drawn with indirect draws in the alpha-mask phase. Test with
  `SE_SCATTER_TEST=1` or the dev command `scatter test|off` (MR's tree_0 evenly on any planet);
  `SE_SCATTER_DEBUG=1` logs cells, pages and the buckets' instance counts. A tree stands on the drawn
  triangle: the cull pass rebuilds it from the node's vertices (`terrain::node_vertices`, as
  `build_node` makes them) and the geomorph (planet.wesl's vertex shader, `scatter.wesl`
  `drawn_vertex`). Change the ground's vertex positions, triangle split or geomorph only together with
  those, or trees float. The objects' light comes from `ground_light.wesl` (the light record, cloud
  shadows, terminator, haze), shared with planet.wesl: change the ground's lighting there so both keep
  it. The scatter's pipelines are built at start even when it is off, so a validation error in them
  quits the port.
- Civilizations (the plan's step 5): `Life { Type "Intelligent" Civilization 1..4 }`. Generated
  bodies get them in `se_core/src/procgen/civilization.rs`, run inside SE's life generator with its
  own hash: it must never draw from SE's streams (every generated system would change), which
  `cargo test -p se_core civilizations_only_add_tags -- --ignored` checks. Read a body's level with
  `BodyRecord::civilization()` (Sol's Earth is level 2 built in, its catalog unchanged) and count
  Intelligent as multicellular (`LifeParams::multicellular()`). `print_civ_stats` (ignored) re-fits
  the base chance and level weights to the decisions (1 in 20 land-life planets; 45/15/20/20). The
  dev command `search LY civ` logs every civilization the star browser finds.
- Cities (the plan's step 7): the layout is a WGSL function (`city.wesl`) in the cube face's frame
  (face, 4,096 m tile of face metres, the ground's soil coordinate in it: `PlanetUniform::city_tile`,
  the scatter jobs' `tile`/`local`); every period in it divides 4,096. The ground draws its roads
  (`city_ground`) and the scatter places one building a lot (`ct_building`): both use `ct_lot`, so
  change the lots only there. Buildings are a scatter class of their own (`Scatter::bcells`, jobs of
  kind 1 near within `BUILD_RANGE_M`, kind 2 far: the tall ones to `FAR_RANGE_M`, both drawing the
  same box where they overlap), their record in the candidate's noise slot, the box the library's last model
  (`ScatterLibrary::building`, the body's `species.w`), drawn by `vertex_building`/`fragment_building`.
  The towns' land is measured on `Terrain::ground_range_m` (SE's bump height), never the relief value
  (`proc_params.y` is not the height range). Earth's towns come from its lights map (the ground's tiles,
  the scatter's patch `veg_lights`). Near the ground a town's night light comes from its streets
  (`CityGround::lamp`); the lamps and the traffic are drawn by the ground too (`ct_lamps`,
  `ct_traffic`: no state, moved by the clock). The dev command `town [village|town|city|mega] [ALT_KM]`
  goes to the nearest settlement of the selected body's civilization (level 1 villages: `village_ground`,
  `ct_hut`, the huts and longhouses the box's next two models with the port's own textures in
  `assets/textures/village/`) (the settlement field on the
  CPU: `civilization::nearest_settlement`, same hash as the shader); follow it with `agl M` (the
  ground can stand kilometres above the radius). `town KIND ALT_KM PITCH` looks across a city.
  Level 3 (step 9): `scatter.wesl` `place_future` places the lanes, arcologies, megatowers, skybridges
  and the lots' boxes; the library's models after the box are city.wesl's `M_*` (3 the future box,
  4-7 the towers, 8 the arcology, 9 the skybridge, 10 the flying lanes, 11-13 the hero models; keep
  `BUILDING_MODELS` and library.rs's order in step). A building's record packs its size in 0.5 m steps
  (1 m for skybridges and lanes, 4 m for the arcology and landmark) and its height as the square root
  of a share of 1,600 m: change `put_building` and `cull_building` together. The hero models are
  `assets/models/hero/*.bin`, written by `make_heroes.py` beside them (run it in Blender: it models
  and exports them); their real sizes are constants in city.wesl (`TEMPLE_SIZE` and so on):
  re-export, then update those. Level 3's textures: `assets/textures/future/`. Every scatter point
  of a block or district must reach the same decision: decide a shared object (arcology, landmark,
  temple, megatower) from the town's density at its own middle (`town_at(city_dir(..))`), never the
  point's own, and clear lots only when it stands.
- Level 4 in space (the plan's step 10): colonies are chosen when a system loads (`system.rs`
  `colonies_of`, `ActiveSystem::home`/`colonies`; `se_core` `civilization::colonized`) and get level 3
  towns of the home's culture, under domes without air (`Terrain::domes`, `PlanetUniform::city_land.z`,
  the scatter's `flora_k.w`; `city.wesl` `ct_dome*`, decided by the unbent district cell). Stations and
  traffic are `orbital.rs` (`SE_ORBITAL=0` leaves them out, for comparisons; `s` the stations alone,
  `t` the traffic alone): the stations' models are `assets/models/hero/station_*.bin` (`make_heroes.py`,
  the layer in uv: 4 hull, 5 lights, 6 solar cells, 7 habitat), drawn with `HullMaterial`, whose lights
  are written only when the star's direction or the shadow changes. The traffic's per-frame values are
  records of one storage buffer written in place (`write_records`); never put them in its materials
  (changed every frame they cost a millisecond). The dev command `station N KM` looks at station N.
- Street furniture and 3D cars: the scatter's cells of kind 3 (`Scatter::bcells`, within
  `Levels::street_range`: 250 m at Ultra, 150 High, 100 Low; towns of level 2 and up, not under domes).
  `scatter.wesl` `place_street` reads the ground's layout the other way round: lamps where `ct_lamps` has
  them (streets and arterials), furniture between them, traffic lights at street corners. Cars are not
  stored: a record per grid square a lane passes through, and `cull_cars` works out every frame which
  cars' middles are in that square from the same hash and clock as the ground's `ct_traffic`
  (`ct_slot_car`, `ct_street_key`, `ct_art_key`; `street.y` is the ground's `globals.time`). So each car is
  drawn once and nothing moves in memory. Change the lanes in `city_ground` and `cull_cars` together; car
  speeds are in face metres (with true metres a car's place jumped where the metric changed). Models:
  `library.rs` `STREET_PROPS`, `STREET_CARS`, in step with `scatter.wesl` `S_*`; new files go through
  `copy_megaton_rainfall`. The furniture shares one palette texture (one material, whatever the model
  count), each car has its own texture; cars are turned nose to +x (Megaton Rainfall's face -x) with a dark
  patch under them; `street_surface` in `scatter_draw.wesl` draws them by `Model::flags` y. Models without
  impostors (buildings, street objects) take no impostor draw or atlas layers. Inside the range the
  ground stops drawing its flat cars and lamp heads, told through the light record's `glow_atmo.w`
  (`Scatter::street_range_on`), so they stay wherever the scatter draws none (colonies, `scatter off`,
  Cities Off, rural roads). A map body's scatter takes the ground's fixed grid spread 0.35 and sodium lamps
  (`Terrain::has_color_map`). The street draws are skipped while no cell of them is resident
  (`street_draw0`). A slot's "already placed" key holds the job's kind: a node's near buildings and
  street objects are the same cell. `SE_STREET=0` leaves them out for comparisons (the painted cars then
  show in the same places). Test: `surface 40.7498 -73.9796 0.3 -4 40; agl 4` in New York by day and night,
  and the hillside below.
- Roads on steep ground: the towns' streets and arterials are cut level into the ground's own heights
  when a node is built (`terrain.rs` `build_node`, `road_level.rs`, the layout's CPU mirror
  `se_core/src/procgen/city_roads.rs`). The layout in `city.wesl` (`ct_district`, `ct_grid`, `ct_local`,
  widths, seeds) and that mirror must change together; its tests compare them with numbers worked out
  from the shader. Levelled heights go to nodes of at most `LEVEL_SPACING_M` a vertex and into the normal
  maps down to `LEVEL_NORMALS_SPACING_M`; the geomorph's parent heights follow the parent's own rule, or
  nodes pop. The scatter stands on the drawn triangles, so trees and buildings follow by themselves.
  `SE_ROAD_LEVEL=0` leaves it out for comparisons. Test on a hilly white-star planet:
  `SE_CIV_TEST=2 SE_CITY_TEST=1`, `RS 8514-928-8-5906585-158 3`, `surface 26 -32 0.3 -22 40; agl 120` by
  day (Earth's data is too smooth to show it: Hong Kong's hills come out flat). Put `wait 200` before a
  first `rs` (the procedural stars load first) and `wait 800` before selecting its planet.
- Settlements seen from orbit (the plan's step 6): `settlement.wesl` (the field: Gaussian blobs in
  cells, each blurred to the pixel keeping its light; turned into the field's mean only once the pixel
  spans a good part of a cell, or towns vanish from orbit) and planet.wesl's civ block in `lit_ground`
  (generated planets only; Earth keeps its maps). The land's suitability says where towns stand (a soft
  threshold), never how dense they are. Earth and generated settlements ease through twilight
  using the local height of each sun (`ground_light.wesl`), ignoring moonlight. Generated lights take
  `levels.z` and mapped lights take `levels.y`. Inhabited lava basins have a setback in the unused
  lights slot. The final 16 vectors per scatter page mark blocked lots. Match the cell fade in
  `settlement.wesl` to the CPU road field in `city_roads.rs`. The culture (lights'
  colour, towns' colour, coast) is `se_core::procgen::civilization::culture`, carried by
  `PlanetUniform::civ`, `civ_light`, `civ_urban`. The test planets orbit deep-red dwarfs, several
  tidally locked: look down on a night side with `surface LAT LON 15000 -90` (level 2's best is
  WISEPA J090649.36+473538.6 1 at 35 130).
- Vegetation and Cities settings (the plan's step 11): graphics.rs `Quality::vegetation` / `cities`
  (keys `Vegetation`, `Cities`: 0 Off, 1 Low, 2 High, 3 Ultra; `preset_scatter`; a Custom block saved
  without them gets 3), read by `scatter.rs` `Levels` (the trees' distances, grass range, buildings'
  ranges; a change starts the cells over) and by orbital.rs (Off hides the stations and traffic). Test
  runs use the High preset (2): put `levels 3` in a run to see or measure what the user plays with.
- Seasons on the trees (step 11): `scatter_draw.wesl` `tree_season`, broadleaf models only
  (`Model::flags.x`, from `ModelSrc::deciduous`: MR's trees and the species with branch cards), from the
  star's declination (`sun_body.y`), its trend (`sun_body.w`) and the axial tilt (`tint_gain.w`),
  worked out by scatter.rs `season_of` from the ephemeris (`wind.w` 1 when on; from the orbit that
  makes the seasons, a moon's planet's, never the body's own motion). Snow on trees comes
  from the ground's snow at their place (the cull's `plant_weights` w, SE's terra worlds only), packed
  with the two fades in `Inst::fades` (`pack4x8unorm`). The seasons fade out from half the trees'
  range, because the ground's forest colour has no seasons. The model record is `ModelGpu` (64
  bytes): scatter/gpu.rs's layouts take its size (`MODEL_SIZE`); change both shaders' `Model` with it.
  Tests now fail when one side of the scatter's records changes alone (`shader_text.rs`, `docs/notes/rendering.md`): the
  uniforms field for field (`the_scatters_records_match_the_shaders`), the plain-bytes records byte for byte
  (`the_model_record_matches_the_shaders`, `the_cells_records_match_the_shader`, `the_probes_records_match_the_shader`).
- A plant's hash (wind phase, its season's bare patches) is `Inst::fades`' 4th byte, from the candidate alone (`cull`'s
  `plant_hash`). Nothing in the render frame may feed a per-plant number: the cells' `up`, `xa` and `pos` turn with the body
  every frame. It was `xa`'s low bits until 2026-12-07: they stepped every second or so and the far trees' patches jumped
  with the camera still (the user's video; `a_plants_hash_is_fixed_on_it`).
- Vegetation (the plan's step 3, on by default, `SE_SCATTER=0` or `scatter off` turns it off): bodies
  whose catalog Life has multicellular land life (`scatter::land_plants`, `Terrain::land_plants`) get
  trees and grass. Where: on Earth (any body with a colour map) from a 512-texel patch of its map round
  the camera classified into forest, grass and steppe (`scatter/earth.rs` `classify` and
  `vegetation.wesl` `veg_classes`: keep them the same) and sharpened by the woods' noise; on SE's
  terra worlds by the ground's own biome weights, which live in `surface_class.wesl` (shared by
  planet.wesl and the cull pass: change a biome rule there and both follow). The ground darkens the
  forest floor under the trees and draws the crowns past their 3 km range (planet.wesl `lit_ground`,
  `vegetation.wesl` `canopy_shade`); it learns the body's vegetation from its light record
  (`PatchLight::flags` z the kind, w the trees' range, written by terrain.rs). The trees take the
  ground's colour where they stand over their own mean colour times a gain matched by pixel means to
  the ground with the trees off (`BodyFrame::tint_gain`; re-match it if the ground's colours change).
  Grass is the same scatter in 40 m cells within 120 m (4 tufts built in code with MR's grass atlas).
  Species (step 4): the library's models are MR's 16 trees, Earth's 8 generated species, the active
  planet's flora (8, rebuilt with their impostors on arrival: `library.rs` `update_flora`) and the
  grass, in that order; the cull picks a tree's species from its climate (scatter.wesl
  `earth_species`, `flora_species`, by the places listed at `trees::SPECIES`: keep them in step). The
  port's own leaf cards are in `assets/textures/vegetation/` (power-of-two squares, alpha cut-out).
  The meshes' light is worked out once per instance by the compute pass `light` in scatter_draw.wesl
  (per vertex it cost 0.9 ms on a forest floor). The second part of the bucket table holds one row
  per 1,024 mesh instances (`mesh_batches` in `gpu.rs`). The first row is at `body.counts.w`.
  Keep `LIGHT_BATCH` a multiple of the lighting shader's 64 threads.
  A generated planet replaces only its 192 local tree views. Assemble the meshes and pack the mips
  on the worker. Upload them into the existing colour and normal arrays in small batches. Wait for
  both arrays before enabling that flora. A new world can interrupt an upload. Keep the species key,
  layer offset and upload progress together. See `.optimize/bench/city_arrival.sh` for the first descent.
- Throw's changed ground (P6b; `throw/CLAUDE.md` "Standing on the changed ground"): a collision's draw maps are the
  compute layout's bindings 21 (`state`) and 22 (`look`), 1x1 stand-ins on every other body, and `BodyGpu::surface` /
  `surface_turn` (after `street`, so the cull's `Body` stays a prefix) say when they are bound (one uniform branch
  otherwise). `drawn_vertex` adds the dent as planet.wesl's vertex stage does (`usim/surface/dent.wesl`); the cull drops a
  tree where US's vegetation test leaves less than a number of its own, and `town_land` drops buildings, street objects
  and cars where the settlement test is under half (at the point itself, so near and far cells agree).
- The mod's buildings' probe (`scatter/probe.rs`, `viltrumite/breakable.rs`; spec F12, step 9): the scatter's cull lists the buildings in a
  capsule round him (`scatter.wesl` `probe_building`, from `cull_building` after the range fade, before the view's planes) into binding 20,
  copied to one of six staging buffers made at start and read back 3-5 frames later (`BuildingProbe::list`, body frame; `age_frames()` is its
  age now; the list goes when the scatter stops taking the asks: at once when it's off or has no body, after `UNSERVED_FRAMES` otherwise;
  a frame with no idle staging buffer is counted, `skipped`). `ask_probe` and `receive_probe` run only while the mod asks (`run_if`: off
  costs nothing). Bindings 19 (the
  broken table, step 10) and 20 exist with the mod off and are in the compute layout every scatter pipeline is built with at start: a
  runtime-sized array's binding must be at least its header plus one element (64, 96), or validation quits the port for everyone.
  `body.street.z` is the probe's flag (0 with the mod off: one uniform branch; 1 as drawn; 2 measuring, both lists in full): never reuse it.
  A building's id is its face (`Cell::face`, the spare float) and its middle's face metres x 4 from the face's corner (`cell.tile` whole,
  so no f32 rounding). Near and far cells agreed within 0.25 face m (measured), but a box's middle is not exact: its front and back setbacks
  follow `down` (`city.wesl` `ct_building`: `core`/`urban` read at each cell's own grid point), which moves it along its lot's depth by up
  to 2.5 x the change of `down` / k face m, about 2.3 face m at a cube corner. So match within +-4 face m (`MATCH_UNITS`) and the same
  model (or by footprint); the record's hash differs between them. Heights and existence differ more. Change
  the building cull's positions, the cells' `tile`/`local`/`edge` or the records' layout (`ProbeRecGpu`, 48 bytes) with the probe. Each
  list is turned back by its frame's camera, body and turn (an 8-entry ring by `seq`): never by this frame's. `timing frame` steps
  `Time<Real>` too, so measure real milliseconds without it. Verbs: `hero probe log|list|trace|stats|anchor|both`; scenes
  `.optimize/bench/probe_flight.sh` (near-far-near, the capsule anchored), `probe_counts.sh`.
