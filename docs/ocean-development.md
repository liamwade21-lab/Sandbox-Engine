# Planetary oceans

Working plan, December 23, 2026. Starting point is Sandbox Engine 1.8.1 at 630eeb3.
This is an engineering log. A checked item needs recorded evidence. Keep this file and
PROGRESS.md current for the next session.

## 1.9.0 release checks, December 24

The release request supersedes the local build notes below. The terrain colour in
1.6.0 is the reference for lava. Earlier experiments with a global molten area and
separate vents on otherwise cold terrain are retired.

* [x] Reproduce the disappearing clouds over southeast Australia. The old cloud
  floor included the difference between the local radius and a sphere. Read the
  simulated sea level directly, keep observer depth separate and use the body's
  shape frame. The first flight lost the bright layer at 2,500 km. The same
  14 views in `cloudrange` passed through 12,500 km and back. At 3,700 km the
  bright fraction of the Earth crop went from 1.0% to 41.1%. The two visits to
  2,400 km measured 30.12% and 30.14%.
* [x] Reproduce a breaking wave fading as the shore solver takes over. Use the
  larger of the incoming and locally generated foam on connected water. Dry cells
  and isolated pools do not import sea foam. Keep transported bubbles visible.
  Repeat `foamzoom surfzoom` with the wave paused at the same date and wind.
  The local reading changed from 0 to 0.92. At 9 m the bright fraction in the
  central daylight crop went from 16.9% to 83.2%. A separate flight to 1.65 m
  and back showed patches of clear water between crests.
* [x] Compare physics and rendering after the shore change. `measure` read
  11,712 samples over significant wave heights from 0.54 to 24.83 m. The
  height error was 1.43 mm RMS, 8.50 mm peak. The `caps` flight passed
  nine wind speeds with 12 images each. At 4 m/s both open water bands
  had zero bright whitecaps. At 20 m/s the bands measured 4.58% within
  60 m and 4.45% beyond 117 m. Both `onshore` and `coast` passed.
* The reference uses an isolated copy of the original Windows ZIP. Display the
  existing terrain's rocky term after the temperature check, the lava slot in
  the two blended biomes and Io's red glow map. Exclude sunlight alone,
  bulk thermal emission and the old interface. The normal colour reference
  was captured separately. Its older console did not support `hud off`
  or `pointer off`, so the legacy views include the interface.
  `.optimize/bench/lava_check.py` stores 334 interior reference points
  from Kepler-1415 b, a generated planet and moon, and Io. The rest of
  the grid skips the interface or mixed pixels at edges. Run the mask
  and worlds flights to check those points without the old installation.
* [x] Compared 13 original and current material views, including a generated
  planet and three moons. For the direct 1.6.0 comparison use the
  crop x = 331..1154, y = 62..645 at 1280 × 720. Only compare points where
  the shader classified terrain in both captures. Out of 6,087,459 points,
  both identified the same 504,610 original lava samples. The counts were
  43,579 on Io, 123,151 on Kepler-1415 b, 71,127 on generated B1 and
  266,753 on generated moon 2.5. No new or missing lava was found. The views
  of TRAPPIST-1 b, d, e and Kepler-444 A d were solid. This checks the
  original material contribution, not global area or animation brightness.
* [x] Check movement at 2 m. The first lighting pass missed the crust on
  Kepler-1415 b. Using the whole planet's 2,841 K temperature to scale
  each patch hid its lava. A fixed 1,500 K reference now scales the original
  fourth power term without changing the terrain samples. At 32.7334° N,
  20.1783° W the mean change per channel was zero while paused and 18.74
  out of 255 after resuming. Rock at 5° N, 35° W changed by 0.003.
  Check red against both green and blue. The tan light on TRAPPIST-1 d
  can pass a red versus blue check alone.
* [x] The first Rust run found a stale expectation for an inland bank.
  The water connection is zero at both 2 and 3 m above sea level.
  The coast solver has full weight at 2 m and partial weight at 3 m.
  The corrected test checks both. All 2,352 enabled tests passed on
  the repeat, with 202 ignored. Ran the installed catalog check separately.
  It tested 290 catalog bodies and 7,887 generated bodies. Only Io used
  a lava map. The original terrain source was selected for 142 catalog
  bodies and 33 generated ones. A source by itself does not mean an
  entire body glows.
* [x] The extracted ZIP matched all 13 reference views again, with the same
  counts above. With normal lighting, `light` and `vents` found no moving
  seams on the four controls. On Kepler-1415 b, B1 and moon 2.5 the mean
  change per channel after resuming was 17.13, 15.35 and 15.81. All three
  measured zero while paused.
* [x] Throw a 40 km rock at the Moon at 18 km/s. The area of exposed melt
  in the 620 km view went from 0% to 18.73% after the debris settled and
  back to 0% after reset. The 135 km view was inside the crater. Repeated
  with normal lighting to check the visible crater and restored ground.
  Use `bash .optimize/bench/lava.sh impact` for the material check.
* [x] Built with the lockfile. Verified all 2,308 ZIP entries and launched
  the extracted copy outside the checkout. Repeated cloudrange, foamzoom,
  surfzoom and flight_visuals. All four passed. The Io lake held still
  when paused. Its crust and ejected drops moved after resuming. The
  Jupiter and oblique Earth cloud checks passed as well.
* The extended run ended early. City lighting, the complete set of ocean
  routes and new 3440 × 1440 timings remain for a later run. The results
  below describe earlier builds unless the release checks above say otherwise.

## Milestones and acceptance checks

1. [x] Research and baseline. Read primary graphics, fluids, acoustics and planetary references.
   Trace the current terrain, water, atmosphere, camera, contact, audio and impact code.
   Preserve a comparison build. Capture a low ocean view, coast, orbit and a dry control.
2. [x] Planet and fluid model. Resolve the body from its actual catalog or generated properties.
   Keep seeds stable. Check chemical mixtures, optical coefficients, phase boundaries, gravity,
   rotation, density, viscosity, salinity, wind and depth response against numerical tests.
   Sample the local tide from orbit positions. Test the signs, falloff and superposition.
3. [x] Shared surface. Simulate a directional wave spectrum plus shoaling, breaking, currents and
   short ripples. Use one time and body coordinate system for queries and rendering. Check height,
   slope, velocity and pressure, including seams and very large distances. Bound all working sets.
4. [x] Rendering. Move the actual sea geometry. Shade its displaced surface and the wet shoreline,
   include bathymetry, reflected sky and light, refraction, absorption, foam, ice, caustics and
   an underwater view. Check sea level crossings, both terrain sources, far views and lower presets.
5. [x] Play and contacts. Swim, dive, walk out, float and sink rigid bodies. Connect weapons, rapid
   crossings, powered flight, impacts and other mod contacts. Drive waves, spray, cavities, wakes and
   bubbles from the same contact events. Check dry ground, menu changes, save and restore.
6. [x] Sound. Generate continuous ambience, surf, current, splashes, bubbles and submerged sound
   from the listener and actual wave and impact states. Check channel direction, levels, timing,
   variety and silence on dry land. Capture and listen to the resulting audio.
7. [x] Reproducible runs. Build and run the game with isolated profiles and fresh capture paths.
   Compare day and night, clear and storm, rock and ice, mapped and generated seas, multiple fluid
   mixtures and gravities, altitude transitions and high speeds. Include video and timed routes.
8. [x] Refine after the complete system runs. Record at least five distinct cycles below with the
   problem observed, change, repeatable test and result. Measure real frame times on the RTX 5080
   at 3440 × 1440. Check visual quality, dropped frames, resource use and stability.
9. [x] Targeted verification of the local build. Run the locked release build, tests, targeted regression flights and
   packaged asset checks. Restore any temporary test configuration. Remove only scratch created
   for this project, preserve the playable build, player data, tools, research and all releases.
   Record limitations and exact reproduction steps. This first local pass did not include publication.

## Work log

* 07:03 UTC. Checked the starting checkout and release. Local executable and all 2,297 packaged
  assets matched the local 1.8.1 ZIP byte for byte. The existing test scripts and user data stay
  in place. Traced water patch creation, lighting, camera, weather, movement, rigid body,
  weapon, flight and audio code. Primary references and the measured baseline follow.

## Validation and refinement record

Each entry records a stage of the work. Forward plans in older entries describe
what was open at the time. The milestones above and PROGRESS.md track current work.

Record the scenario and evidence for each run here. Distinguish a simulated input, a numerical
test, an in game observation and a hardware measurement. Keep failed runs in the record when
they affect a decision.

* 07:18 UTC. The new se_core material suite passed 11 release tests. A separate catalog probe
  found 387 liquid worlds over 500 nearby stellar systems. That is a data check only. Repeating
  EV Lac produced the same result. The chemistry, sound and contact notes are in ocean-liquid.md,
  ocean-audio.md and ocean-contacts.md in this folder. The first Rust checks exposed missing
  modules during integration, buffer mutability and a visibility issue. Corrected those.
* 07:28 UTC. The first engine build is linking. The active surface now evaluates four 32 mode
  bands on the GPU and samples the two geometric bands in gameplay. Added equilibrium tides,
  shoaling, finite energy contact waves, a moving wet edge and submerged optics. The dedicated
  spray pass and hooks for fast vehicles are entering the development build. Independent WESL
  and Naga validation passed for the compute shader and both spray configurations. The contact
  fixture and isolated DSP tests still need game checks. Next check the pipeline and visuals
  from the first flight, then the real camera, audio, planetary and interaction scenarios.

* 07:32 UTC. Initial live release flight on Earth completed. At latitude −5.62, longitude
  49.38, the loaded bed was at −4503.864 m. Local pressure rose from 101.325 to 131.6 kPa
  on the submerged capture. Moon and Sun plus a smaller tide source yielded a 0.415 m
  equilibrium elevation. The beach foamed too uniformly. Moderate swell looked too smooth.
  Underwater there was a visibly wrong dark band between distant floor and surface.
* 07:34 UTC. The first walking flight with an active clock produced a dive to 2.353 m,
  surfacing, an afloat crate and a live pistol splash. Listened to 6 seconds of device stream
  audio with a distinct dive, splash and impact. Peak 0.176, no clipping. The running waves
  were unexpectedly flat compared with paused captures.
* **Refinement 1, moving reference frame.** The wave origin used the last eye with this tick's
  orbital position. Reordering alone left a 435 m offset in walking mode. Pair the eye with
  the position and rotation of its own binding, then recenter on the final pilot's eye.
  Repeated the same walking route. It resolved fine waves around the swimmer and both props.
  Eye depth reached 2.238 m at 123.8 kPa and returned to 0.149 m above the sea. The crate
  was 6 to 7 percent submerged. The sealed metal barrel rolled with 14 percent submerged.
  A separate 100 image sequence at stride 3 captured the full 240,000 stereo sample frames
  at 48 kHz for five seconds. This verifies capture timing, not final picture quality.
* **Refinement 2, breaking and short waves.** The first beach looked like a white sheet
  and the gale looked calm. Normalized deep crest compression by the resolved spectrum and
  wind stress, varied swash coverage with local phase and added three fine ripple scales.
  The 24 m/s run produced 11.43 m significant wave height with visible whitecaps. The
  Seychelles shot now shows clear water between breakers. Foam distribution, texture and
  motion need further work. The full Rust tests are running. Next, resolve viewing distance
  underwater, improve the near surface reflection and wake and compare liquid worlds.

* 07:48 UTC. The first complete release Rust test run passed 2,206 tests and ignored 199.
  This preceded the shoreline solver and revised cavity, so both need retesting.
* **Refinement 3, optical paths.** The first submerged view had a band separating distant
  seafloor from sky. Added one camera volume after the cloud pass, using depth and the same
  dissolved material coefficients as the surface. Added the short opaque scene copy above
  water for bank reflections and bent rays. The repeat Earth flight showed a clear window
  6 m down, blue light at 28 m and almost complete extinction at 220 m. No shader errors.
* **Refinement 4, shoreline motion.** The simple height limiter had no memory of the swash.
  Added the 96 by 96 shallow solver in ocean-coast.md. Its 10 isolated checks passed. Repeated
  the Seychelles flight using shore 12 at 60 ticks per second. The 120 frame recording shows
  runup and retreat with a changing turquoise edge. Surf audio peaks at 0.072. A few thin
  strips still poke through the bank and mid distance normals need work.
* 07:55 UTC. Two tours sampled twelve bodies. HIP 84123 4 had liquid CO2 at 226 K,
  HIP 4569 5 a water and CO2 mixture and Wolf 1453 5 a 416.5 K pressurized ocean. Titan
  at 68.575630, 45.974360 had 95.9 percent hydrocarbon liquid with gravity 1.354 m/s².
  Its light wind produced too much remote swell. Test wind fetch and the ice surface next.
  Initial Viltrumite flight also showed residual dry sprites. Repeat after the effect guards.
* 08:00 UTC. The revised pulse couples a compensating annulus to a gravity scaled cavity
  and rebound. WESL validation passed. The controlled strike and real pilot flight will test
  this and show which ejection scales need more work.

* **Refinement 5, dry ground and sediment.** Use the actual mesh bed on close nodes, the
  filtered height code in the distance and blend the last few centimetres of coverage. Add
  weathered mineral grains on gentle coasts, preserving steep rock. Repeated the same three
  beach shots and the 12 m/s surf. The thin stripes disappeared and swash darkens the sand.
* **Refinement 6, impact and spray.** A controlled 645 m/s, 100 kg strike 48 m ahead of an
  eye 24 m above Earth showed a closed cylinder, then detached clumps. Replaced it with torn
  sheets, a collapse jet and projected droplet batches. The second run at frames 6, 20, 51,
  96, 147 and 186 shows a rising crown, fine outward drops and a connected jet. A separate
  real Viltrumite dive on Earth triggered a 453.32 m/s impact and a second 15.01 m/s contact.
  Dust and dry hit audio now yield to the liquid effect. The new foam hid too much of the
  cavity. The next pass reduces persistence and changes the bright ejected drops.
* 08:14 UTC. Added an advected GPU layer for foam and turbulence, with previous basis
  reprojection, plus three scales of pressure grid. First low flight at 118 and 580 m/s
  exposed a dotted wake. The next build integrates a continuous line load and bridged spray.
  A first terrain fetch check found a false 60 km default. The second resolved Earth after
  loading but missed a paused update on Titan. A cloud quality comparison isolated an arc
  on L 88-59 2 to the volumetric path. Both need retesting. See ocean-fetch.md.

* **Refinement 7, deep water and fetch.** Two isolated shader substitutions on L 88-59 2
  showed that the apparent cloud arc was actually a view through the sea where the terrain
  renderer stopped drawing its 69 km deep bed. Finish attenuation to optically opaque before
  that cutoff. Repeated the live view at 0.89 and 10 m/s with volumetric clouds 2. No arc.
  On Titan the loaded shoreline at 68.575630, 45.974360 now resolves 139 m of fetch at
  145° and 100,771 m at 325°. Both tests used 1.7 m/s. Significant height was 0.072 m
  and 0.470 m respectively. The second high speed flight also confirmed continuous wakes.
* 08:18 UTC. Walking and prop captures show a 2.389 m dive at 125.3 kPa, surfacing,
  a floating crate and sealed drum, sinking concrete and a live pistol splash. The skateboard
  and Sidewinder flights both reached the water. The latter recorded an 8.6 m/s touchdown
  and laser spray. A 453 m/s pilot impact and the controlled strike show a cavity, rebound,
  falling spray and a trailing wake. Ice support failed in a wave trough under a treading
  player. Added a 75 mm tolerance to separate treading from a deliberate dive.
* **Refinement 8, reproducible planetary climate.** The same RS binary companion originally
  generated an atmosphere of 1,650,605 Pa or 612,183 Pa depending on when it was first
  visited. Generate the procedural planet from its J2000 incident light. Use live light for
  events, weather, tides and temperature. Preserve normal catalog generation. A focused
  Rust regression passed. At 08:36 three new game processes loaded RS 8514-1792-4-961-139 3
  on different dates and via different systems. At −14.670048, 99.752425 all three gave
  610,267.5 Pa and bed −257.248 m. At December 23 05:47:06 the density was 1017.65 kg/m³,
  Hs 4.766 m and tide −3.1242 m. In March Hs changed to 9.016 m and tide to +7.3389 m.
  The multi system run logged one Bevy mesh extraction error during travel. Check separately.

* **Refinement 9, contact at freeze and breakup.** The tolerance alone still trapped the
  swimmer. Use the last measured eye clearance once as liquid turns to ice. Repeat 13:
  0.002 m below feet while standing and −1.372 m after diving. The crate rests on the ice
  and floats when the pack melts. Auditioned both transitions in the last seven seconds of
  the actual mix. Peak 0.221, no clipping. A second build added freeboard, ridged drifting
  plates and a perforated Rapier grid. The player stood on a partial plate at 270.52 K and
  a deliberately submerged swimmer stayed below the joined sheet. A test compared 2,500
  raycasts to the openings. All 23 selected movement, ice and ocean tests passed.
* 08:42 UTC. All 2,237 enabled tests in the second locked release run passed, 200 ignored.
  This predates the new ice grid, capillary rain and remote optics. Check again at the end.
* **Refinement 10, weather and scale.** Changed the remote terrain to carry the mixture's
  optical coefficients and latitude dependent phase boundary at all heights. Reviewed eleven
  live game viewpoints from 3 m to 4,900 km above Earth. The intermediate sun track loses
  too much detail. Next compare residual slope distributions. The weather probe now carries
  real near ground rain into dispersive rings. Checked the simulated downpour at two heights
  and a naturally populated shower at −2.5, 41 on Earth. The latter produced matching
  readings of 0.114 for surface rainfall and the weather mixer. The rings fade too quickly.
  The improved coast probe reached a 0.051 m dry bank at −43.4524580, 50.6320362 on
  RS 8514-1792-4-961-139 3 rather than jumping from bay to bay. Verify alongshore as well.

* **Refinement 11, measured cost of hidden beds.** The 256, 384, 512, 768 and 1024 side
  grids at 3440 × 1440 all returned 53 fps on the original frozen view. Normal seas
  ranged from 75 to 77 fps. In the 512 run the opaque pass was 4.85 ms and drawing ice
  took 10.01 ms. An experimental branch skipped lighting invisible beds after eight
  attenuation lengths, preserving their geometry and depth. The same open sea, gale and
  ice went from 13.00, 15.45, 18.80 ms to 9.16, 10.20, 13.24 ms. Less than 0.01% of
  pixels differed by more than 3 per channel in each frame. Use the branch only for
  submerged beds on ordinary surfaces, away from partial opacity and map boundaries.
* **Refinement 12, ice and transport.** Two more GPU grids sample the 3D plate edges
  and outward normals once per cell. The original raised plates tore into large spikes
  when a gale lifted their edges. Let each plate follow the same underlying long wave.
  The repeat open, gale and ice run took 9.06, 10.29 and 9.90 ms in the development
  profile, at 3440 × 1440. The signed wind and coast current model in ocean-currents.md
  now drives the drifting particles, buoyancy and foam. Added flexural ice sounds and
  rain transients. Listened to production DSP recordings with ice, rain and fast flight.
  The solid ice recording measured −54 dBFS. No drop or clipping in those checks.
* 09:00 UTC. Live input routes passed for swimming, weapons, ice, skating, Sidewinder and
  a 453.33 m/s hero dive. The mod support fix and the moving board need another check
  after the latest edits. Fast wakes still had two similar walls of foam. Use the slope
  and orbital wave velocity at each contact to vary the pressure load and plume.
  The next build also adds suspended matter and condensing vapour to the spray pass.

### Refinement 13. Surface contact and submerged light

The walk from dry sand in the Seychelles slowed from 3.36 m/s in ankle deep water
to 2.07 m/s at 0.68 m. The earlier swim transition at 0.83 m put the hull on the bed
while swimming, slowing forward travel to 0.39 m/s. Raise the transition toward chest
height and test both directions. A low pass at 118 m/s left a continuous wake, but the
580 m/s follow up lost new wake packets once the pool filled with stronger crests.
Retire the oldest matching tail before comparing amplitude. Preserve independent impacts.

I compared identical captures with and without the particle shader. Light mist changed
86% of the pixels by over three code values near boiling. In clear water at 12 m only
0.002% of pixels met that threshold. Increase the projected coverage of large suspended
grains. Leave the fog to the extinction integral.

The old compression contours produced bright closed loops on the bed. Compare a local
refraction map with this control. [Yuksel and Keyser](https://cemyuksel.com/research/heightfield_caustics/fastcaustics.pdf)
describe the projected intensity from a height field. [NVIDIA's survey](https://developer.nvidia.com/blog/generating-ray-traced-caustic-effects-in-unreal-engine-4-part-2)
covers mapping the footprint of a ray and reconstructing a mesh between hits.
The local approach can reuse the normal grids, bin the refracted flux on several
depth planes and integrate the same field along the underwater viewing ray. This
avoids building a ray tracing acceleration structure for a changing planetary mesh.

A first tail policy still replaced the only new packet when changing speed. The
newest version retires the oldest fast wake regardless of bearing or speed.
Repeated flight at 118 then 580 m/s retained 6 then 21 fresh linked packets in
the last tenth of a second and both trails were visible. Repeated wade, swim,
diagonal dive, ascend and walk out gave 1.71 m eye depth at 118.5 kPa and ended
dry. Ctrl now suspends the automatic tread even when moving forward. A focused
agent profile run passed 86 ocean checks with one ignored.

### Refinement 14. Sunlight below the surface

The live GPU now refracts four rays per texel from the shared slope grids into
four depth planes at 0.85, 2.1, 4.8 and 11 m. A bilinear deposit conserves energy
on the interior. The resolve resets each bin. The 24 m lattice is reprojected on
a moving body in subtexel increments. A 384 square receiver spends about 2.25 MiB
on bins, reuses the foam scratch texture and only runs near a lit shelf or
submerged observer. The new scene comparisons in the Seychelles replace contour
rings with patches of light and share them with the underwater scattering integral.
An upward view exposed a flat blue return outside the critical cone. Test a screen
space ray plus offscreen depth and sediment fallback with both Fresnel polarisations.

For the glint pass use [Su et al., equations 2 and 3](https://science-data.larc.nasa.gov/CRAVE/papers/SuApplOpt02.pdf#page=3)
and the [NASA SeaWiFS calibration study](https://ntrs.nasa.gov/api/citations/19950025799/downloads/19950025799.pdf#page=52).
The Earth reference mean square slope is 0.003 + 0.00512 U. Treat that as a guide
to the unresolved part of the distribution. The actual wave bands, liquid mobility,
atmospheric stress and dissolved material remain different from one ocean to another.

### Refinement 15. The glint path and reflected seabed

The second pass on the upward light test showed the bed returning outside the
critical angle with wave distortion. At the coast the first person weapon now
takes the same extinction and receiver light. At 3 to 15 km the glint lost
structure as the near bands faded. The camera now has a pair of wider slope
grids with curvature corrections and subcell reprojection. Blend unresolved
slope variance with the retained bands and the anisotropy of the local wind.
The 14.5 km test initially showed a square pattern. The revised field follows
the large scale convergence of the surface instead. These
[NASA observations](https://science.nasa.gov/earth/earth-observatory/the-science-of-sunglint-84333/)
and the [ESA coastal image](https://www.esa.int/Applications/Observing_the_Earth/Copernicus/Sentinel-2/Sun_glitter_reveals_coastal_waves)
show which structures survive the change of scale. An unpaused development build
at 3440 × 1440 measured 106 fps clear, 93 gale, 71 shallow water, 119 submerged
and 72 broken ice. The visible shallow ground remains a significant cost.

### Refinement 16. Elastic response and synchronously rotating seas

At first the equilibrium tide on Titan included Saturn's nearly fixed pull as
an enormous permanent offset. Separate the time average of the parent potential
in a locked frame from the live tide. Keep the eccentric and librating parts
and all other pulls. Estimate the response of a deformable bed using the
[homogeneous sphere solution](https://tidalpy.readthedocs.io/en/latest/Benchmarks/RadialSolver/Homogeneous_Viscoelastic_Love_Numbers.html)
and the [satellite stress analysis](https://zaneselvans.org/pubs/SatStress_2008.pdf#page=9).
This is an equilibrium approximation. The assumed effective shear and lack of
basin resonance limit accuracy on any particular world.

The day test near the Seychelles gave −0.1484 to +0.3220 m. The relaxed
Earth response was 0.6833. The two day samples across Titan's orbit gave
−3.0258 to +2.7888 m after removing the fixed 101.95 m potential.
Both runs returned to the same initial elevation after restoring the date.
Titan's reversed fetch test now gives 145 and 100845 m with Hs 0.074 and
0.470 m. The binary world still gave g 4.889, bed −257.248 m with March
and December tides +11.3074 and −4.8192 m. The north shore of its local bay
was 8 cm above mean water at −43.452579, 50.631912. A first six world
tour landed on dry ground for the nitrogen test. Recheck that location.

### Refinement 17. Contacts, sound and travel

Passed 100 focused checks, one ignored. In game, the uphill return from a
1.674 m dive at 118.136 kPa ended on dry land. Recorded the revised underwater
weapon optics and listened to the stereo pass. The 580 m/s heading test
measured −42.3 dBFS outside the cone and about −29 dBFS inside. Verify again
with the final softer wake. A separate isolated spacecraft run landed
an Apollo Eagle in deep ocean, saved it, restarted the game and restored one
spacecraft on the surface. At its fixed latitude and longitude the landing radius
followed the swell in the return run with 13 m/s wind. No player fleet was used.

Next check the spherical tidal elevation across large bays, scripted camera
crossings, natural breakers in gale conditions and the independent QA harness.

### Refinement 18. Moving through the waterline

A moving test camera now follows a spherical path on a rotating body. Its view
and altitude can change continuously without a teleport. Capture the real
frame sequence with a synchronized second tap of the stereo ocean mix.
The first script lost one of 180 frames because two screenshots requested the
same target. Separate those commands. Two new runs delivered all 180 frames
and 288000 stereo samples per channel at 48 kHz. Peak was 0.2135 on one pass.

A partially immersed lens formerly switched the entire cloud layer at once.
The water, cloud and post passes now share an optical port with short wave
detail and a small meniscus. The revised crossing kept clouds above water
through frame 70 and reduced the extreme curvature of the first cut. See the
[Crest discussion of the water line](https://docs.crest.waveharmonic.com/Components/System/WaterRenderer.html).

### Refinement 19. Tides and breaking surf

The shader evaluates the six independent coefficients of the same tidal
tensor as the CPU. It works on both sides of a planet and on exposed tidal
flats. Checked retreat, collapse and run up on a real island. A 16 m/s
onshore wind gave 5.73 m significant height offshore. A 12 m/s wind across
the island gave 0.17 m. The winter North Pacific with natural weather gave
18.08 m/s and 7.37 m with falling snow. The evening Atlantic reached
19.90 m/s and 8.88 m. A nitrogen sea at 73.3 K and 3.14 m/s² varied from
12.59 m in a 32.1 m/s wind to 0.44 m at a sheltered site. Inspected a dive
below the same liquid and exercised the six body composition route.

### Refinement 20. Which generated planets actually have oceans

Four early candidates selected by the estimated inventory had no liquid
on arrival. The final catalog completion step supplies missing atmosphere,
ocean and climate records. The search now uses that same completion pass
and generation light. 400 stars yielded 109 ocean candidates instead of
15, with eight in common. A live visit to RS 8514-928-8-5906587-160 B3
found a coast and a 250 m column at 22.54 m/s². Another world had boiling
water at 340 K and 19.3 kPa. An ocean record does not guarantee a stable
liquid at every latitude. A small lake can be on a different hemisphere.
The test camera can now orbit over the sunlit side or the opposite hemisphere.

### Refinement 21. Crossing seas and whitecaps

Measure both directional strain components and use the largest principal
compression at each point. Advect the foam with the contributing waves'
horizontal orbital velocity. Compared the same 24 m/s gale before and
after the change. The foam now stretches along wave faces. The 38 m/s
stress case kept 24.59 m significant height and a 576 m peak wavelength.
The iced, walking, gale, crossing and chemistry capture checks passed.
The chemistry run was paused and silent. It provides no audio evidence.

References for the surface criterion and lifetime include
[Dupuy and Bruneton](https://liris.cnrs.fr/Documents/Liris-5812.pdf),
[Tessendorf](https://jtessen.people.clemson.edu/gilligan/html/whitecap_fraction.pdf)
and [Callaghan et al.](https://agupubs.onlinelibrary.wiley.com/doi/10.1029/2012JC008147).

### Refinement 22. Narrow water contacts

Parry's static intersection query skipped both the ice and seabed height
fields. Use its supported contact query for these two colliders. The hull
can straddle an open lead, while diver clearance and bed recovery remain
separate. The resizing building test now carries the feet as the game does.
Its old setup put the full height player 4.5 mm through the floor.
A bullet now samples narrow wet and dry intervals through its full reach.
Added tests for two 38 cm crests and a 33 cm wet stretch at the coast.
Focused run passed 20 core and 113 engine checks, one ignored.

### Refinement 23. Planetary strikes, weather and small seas

The existing Throw system now reports impacts on the actual water column.
Direct hits and fragments within 2650 m feed the local pressure, foam,
particle and audio systems. A rock at 5 km/s delivered 2.20 × 10¹³ J of
incident energy. A 4 km/s test 277 m from the camera registered 2.41 × 10¹² J
and four secondary contacts. Repeated with a side view. The initial crown,
central jet and fading wave ring were all visible. Repeated attenuation at
the square edge of the foam history left a box. A single radial fade at
display fixed it. Use 1.4% as an approximate upper coupling before applying
column, angle, mass and fluid corrections. This models the nearby response.
It does not propagate a tsunami across an ocean. See
[Near and far field hazards of asteroid impacts in oceans](https://www.sciencedirect.com/science/article/pii/S0094576517314996)
and [Ward and Asphaug](https://www.lpi.usra.edu/meetings/LPSC99/pdf/1475.pdf).

Ran the inventory comparison with installed data across 24 systems.
It checked 21 wet and 3124 dry bodies against the completion path. A daylight
trip to RS 8514-928-8-5906586-2 4.4 reached a 99.5 K hydrocarbon lake at
1.401 m/s², density 477 kg/m³ and depth 30.67 m. Dove to 3.29 m. On
RS 8514-928-8-5794231-235 3 the liquid was 228 K, about 1151 kg/m³.
Dove to 3.55 m. Atmospheric condensation now uses the local solvent and
phase range. Rain on Earth reached 0.792 on the intensity scale. The Titan
visit exercised a cold atmosphere and wind changes, without rain at the eye.

### Refinement 24. Floes and eclipses

A warped field and smaller fragments now shape the rim of the ice on
both the CPU and GPU. Repeated the crate, ice support, thaw and trapped
dive checks. The 271.4 K case showed 44% ice and 0.31 m significant waves.
At 245 K the pack carried the player and crate, with zero wave height.
After thawing, waves returned to 0.99 m. See
[NSIDC on salinity and sea ice](https://nsidc.org/learn/parts-cryosphere/sea-ice/science-sea-ice).

A hot ocean on RS 8514-928-8-5906587-54 7b had glowing orange spray and
pink clouds under a total eclipse. Applied the local starlight occlusion to
the droplets and underwater volume, and tested the casters in the cloud
shader too. On March 21 at noon, direct visibility was zero and those
artifacts disappeared. Disabling eclipses and advancing two days separately
restored visibility to one. Local equilibrium level fell from 46.05 to
30.52 m over those two dates. This test also exposed zero wave height on a
boiling surface. Retest with thermal excitation.

### Refinement 25. Hot seas

The boiling signal describes the interface. Multiplying by its complement
erased all the wind waves while the body still had a liquid ocean. Kept
long waves, damped the shorter ones and added a band of thermal motion.
Scale the band with the capillary length and fractional superheat. The
size of a convecting patch and its wave energy are estimates. See the
[review of pool boiling](https://bura.brunel.ac.uk/bitstream/2438/23029/4/FullText.pdf).

Repeated the eclipsed moon. Significant height changed from zero to
0.330 m with a 340 K liquid under 19.3 kPa. Two days later it reached
0.399 m. With wind near 5.08 m/s on Earth the same measure fell from
0.799 m at 293 K to 0.541 m at 374.5 K and 0.476 m at 389 K.

### Refinement 26. The cost of clear shallows

Sample two decorrelated detail channels from a 129 cubed RG8 texture with
a copied border and cubic interpolation within each cell. Keep large
structures and collision masks in body space. At 3440 × 1440 the paused
transparent pass went from 4.84 to 4.44 ms. The whole frame changed from
64 to 65 fps. Removing soil lost rocks. Skipping all procedural material
work gave 82 fps but changed about 6% of pixels by over three code values.
Rejected both cuts. The initial alternative still took 15 ms. Diagnostic
colour showed the coarse mask straddling the coast above a bed at −3.32 m.
Use the sampled bed with tide and wave margins only where mapped colour
and soil can still supply detail. The next pass ran at 73 fps, mean
13.61 ms and 99th percentile 15.41 ms. Keep the full procedural path.

### Refinement 27. Shadows and quality settings

Near sunset, bright highlights appeared on slopes hidden by other crests.
Trace two local height fields toward the main star. Allow up to 16 samples,
include planet curvature and the tide gradient and use the open crest
height for transmission. Keep the ambient sky and secondary lights. With
18 m/s wind at 2840 × 1290, matching views with and without this step took
7.58 and 7.14 ms per frame. The sheltered faces lost the stray highlights.
See [Realistic, Real Time Rendering of Ocean Waves](https://www.microsoft.com/en-us/research/wp-content/uploads/2016/12/rtwave.pdf).

The presets flight changed Low to Ultra to High, hid the water, checked
the fading sound and restored the display. Repeated with the 2048 MiB cache
override. The log confirmed 256 square grids and all eight captures passed.
That test still used the RTX 5080.

### Refinement 28. Depth under floating ice

The collision lid was too thin. Use density and freeboard to derive the
submerged thickness. Added a lower collider and walls around openings,
including clearance when only a shoulder catches a sheet. Under the ice
the renderer now shows its base and attenuates light through snow, ice
and fissures. A first pass left triangular bands of light. Replaced the
hard surface facets in the transmitted light with smooth variations and
brine channels. Repeated all 12 views of the ice field from above and
below. In a live freeze the diver stopped with eyes 1.07 m under the water
at roughly 112 kPa and surfaced after thaw. The prop run showed different
drafts for the crate and barrel. The concrete sank past 34 m.

### Refinement 29. Impact pressure and returning spray

A 277 m distant strike sounded like individual bubbles. Kept those near the
source and used a lower band for the plume. Take the width, amplitude and
rebound time from the local impact model. Repeated the shot with live audio
and a second run of 246 video frames and 393600 stereo sample frames.
The largest quarter second in the first recording had about 44% of its
power below 140 Hz, up from about 10%. The second surge came after the
opening crash, followed by weaker fragments. The live peak was 0.201
of full scale. Listened to both. Checked delay, direction, decay, entry
angle and low gravity in the focused suite. 141 tests passed, two ignored.

Next run the release checks, repeat the timing routes, review the captures
and document the final build.

### Refinement 30. The last centimetres of the wash

The near view showed a straight triangle cutting into foam. A diagnostic
pass compared the undisturbed bed against the actual displaced depth.
On flat sand, stone relief could stick through a column deeper than
10 cm. Smooth this loose bed inside the working shelf, keep rock faces
and compare the visible depth against the undisturbed column at the
wet margin. In the comparison at −4.639650, 55.479086, the 0.118 m
sheet now covered the same sand as the physics query. The contour broke
into narrow irregular strands. Repeated the 12 image walk and the
seven image surf route. Both passed.

The CPU now sends horizontal flow, surface rise and the air source to a
second region of the existing shallow GPU layer. Reverse flow moves the
fine foam with the returning wave. The new bubble rise model sets a common
residence time on the shelf and in the open sea. Tide, ice, profile changes
and contact trails retain their own time scales. See [ocean-coast.md](ocean-coast.md).
The release suite before this change passed 2284 tests with 201 ignored.

### Refinement 31. Momentum at a wet front

Compared the actual pressure and transport functions against the
[frictionless dam release in SWASHES](https://www.idpoisson.fr/lucas/wp-content/uploads/sites/33/2018/12/DeLuKsDaLaVoJaCo13-IJNMF-complements.pdf#page=20).
Measured after 14 m of travel at the undisturbed wave speed. For a metre
of water under 9.81 m/s² and 360 timesteps, sum the absolute depth errors
across the section and divide by 14 m times the undisturbed depth. The
original local inertia scheme scored 0.365, against 0.100 after momentum
advection and 0.042 with the revised face depth, limits and diffusion.
The last cell above 1% depth was at 11.5, 16.5 and 20.5 m respectively.
The exact threshold is 23.8 m. The discharge error dropped from 0.308
to 0.038. The standalone kernel took roughly 0.27 ms a step in that
experiment, up from about 0.20 ms. This excludes forcing, terrain and
rendering.

The first revision trapped water on a slope when the incident train
ended. Counting only the submerged pressure lost the exposed head at
a drop. Added this head and switched toward the donor column at an
overfall. The repeat left wet sand. 144 focused tests passed, including
uneven still water, closed volume, flow across a momentum ribbon, dry
release at three gravities and two depths, and the original drawdown case.
A real walk on the earlier version still had 19 mm of water below the
runner on the last frame. Repeat after the overfall correction.

### Refinement 32. Falling water at the crest

Repeated the full walk after the overfall fix. The loaded column on the
last shot was dry and the dive reached 1.35 m. Kept the same path and
allowed four more seconds of running out for future high water runs.
The 145 focused tests passed, including the wet front, dry face and
reverse flow cases.

A steep wave still looked like a rising wall. Extracted local peaks in the
surface gradient, tested flow into the wet face, fitted the front between
cells and launched a falling sheet. The first shots had wide grey strips
and oversized drops. Made the sheet thinner, moved light into the falling
spray and divided the sheet into ragged streams. In the nine `rollers`
captures there were 1 to 96 active sheets and a maximum sampled fall of
2.010 m. The `spill` shot also showed a straight band through a steep crest.
The bent ray now checks its own destination depth and fades to scattered
light when the straight ray passes over the horizon. Repeated the same
angle and the band disappeared. Checked an open ocean sunset with the
same shader. Kept both tests in the game capture script.

### Refinement 33. Position and sound of falling water

The strip coordinate moved with the swash grid. It now travels with the
lattice when the observer walks. Added a numerical check on position and
phase after a four metre shift in both directions. Both the spray and
sound use the calculated throw speed, return time, aperture and strength.
At a crest the compressed bubble cloud now produces a lower band of sound
after the first hiss. The corner to corner pressure ramp had also been
shaded flat per triangle. Interpolating continuous values and turning the
grazing edge toward the colour of aerated water removed the sharp facets
in the close crossing.

Checked 146 focused tests, including a delayed front, turning the listener
and resetting it on teleport. The game recorded 315 consecutive frames
and 504000 stereo samples in 10.5 seconds. Measured a peak of 0.223
across the close pass in the first sound comparison. Replayed the surf,
the revised walk out and the sunset over open water. The walking
sequence returned to dry land.

### Refinement 34. Spray behind fast moving objects

Compared identical 132 and 580 m/s approaches with views from 18 to
340 m away. The pressure ring pool was evicting launches while the
droplets were airborne. Retained detached launches in otherwise idle
shore slots. They still move and fall under the original fluid, gravity
and wind equations. The active window on the flight had 48 pressure
events plus 96 detached spray events. The longer fountain remained
visible in the distant view without raising the per draw buffer limit.
147 focused tests passed. The seven image flight and eight image
plunge routes passed, with recording peaks of 0.183 and 0.227.
Checked video of a powered skim, a plunge and a rebound separately.

### Refinement 35. Current against a steep bank

A 99.5 K, 477 kg/m³ hydrocarbon channel on RS 8514-928-8-5906586-2 4.4
had a spurious ridge against one wall. Reproduced with a plane bed of
slope 1.4, no waves, gravity 1.401 m/s² and a 0.664 m/s current. The
old deep relaxation zone pumped the current straight into the bank.
In 650 ticks its peak response on the centre line was 2.323 m.

Added a depth weighted pressure projection to the current entering the
live grid. A single scalar solve worked when the wind held still. Kept
two unit solutions for immediate current reversals. A first attempt also
starved the interior of flow along the bank. Restoring the background
drag loss and adding a gradual initial impulse left 0.423 m/s along the
bank for 0.420 requested. The new peak against the steep wall was 0.069 m.
The two gentler slopes of 0.6 and 0.3 gave 0.116 and 0.181 m. The final
standalone solver ran in about 0.36 ms per tick in that comparison.
149 focused tests passed including the moving window, a strait and a
current reversal.

In the game, all three `ocean transect 21` passes had two dry ends and
46 wet samples. The surface varied between −0.1022 and +0.1007 m from
local tide. The ridge disappeared in the same camera angle. Checked the
next breaking wave, a flight along the canyon and the revised walk. One
scripted dive missed Ctrl. Two repeats with more frequent position samples
both reached 2.05 m. Added the actual controls to `sbx water` and kept
the extra samples for subsequent runs.

### Refinement 36. Compare the GPU water sampler to gameplay

`SE_OCEAN_VERIFY=N` schedules an asynchronous comparison every Nth full
detail tick. It runs the same shader function as the surface and seabed
at the eye, in four rings out to 64 m, and across the newest local contact.
Each dispatch returns 32 RGBA samples (512 bytes). The report compares
elevation, two derivatives and foam with Rust in the same tangent frame.
Normal play allocates no comparison pipeline or staging buffer. The check
covers the field before mesh interpolation, distant detail fade and ice.

The bilinear sampler in a fixed date Earth flight had a 7.17 mm RMS
difference in waves below 1 m significant height and 30.87 mm at 15 m
and above. The largest individual error in that storm was 115.57 mm.
Using the two physical derivatives already stored with each height,
Hermite interpolation gave 0.25 and 1.47 mm RMS, respectively. The peak in
the latter case fell to 7.96 mm. In the impact and breaking wave tests
the largest differences fell from 98.45 to 14.58 mm and 33.42 to 3.12 mm.

Ran the unpaused `live` script at 3440 × 1440 on both versions of the
development executable. Times in ms, in script order (sea, gale, reef,
underwater and broken ice), were 9.97, 10.94, 13.78, 9.01, 13.51 with
bilinear filtering and 9.66, 11.02, 14.10, 8.89, 13.81 with the curved
surface. These are single measurements in evolving conditions.

The `wade` route now observes actual forward and dive input through the
diagonal dive. A scripted hold restores its own missing keys after an
input reset. Both dives reached about 2.05 m eye depth, then the player returned to land.
More frequent hero state reports in `plummet` caught the initial splash
at 456.83 m/s before a 16.71 m/s second contact replaced it. The checker
now requires the fast splash and checks each canyon section at both banks.

### Refinement 37. A trailing wake and the centre of a splash

During `cone`, the bilinear approach had a 41.73 mm RMS elevation
error on frames with contacts. Its worst sample was 384.53 mm off,
26 m behind the eye. Hermite interpolation using the existing derivative
channels lowered this to 7.19 mm RMS, with a 78.06 mm maximum. A fourth
window between the ripple and impact grids brought RMS down to 1.74 mm
and the 95th percentile of frame peaks to 10.64 mm. One error remained
near the axis of an angled splash.

At the centre of a directional pressure source the old lobe depended on
the direction of approach, even at infinitesimal distance. Made the lobe
continuous within the cavity, rounded the radial derivative on the axis
and matched this in the shader. Tested directional limits and analytical
slopes against finite differences. The four pressure spans are now 11.5,
84, 216 and 1280 m. They share one sampler with the lighting, foam,
terrain and water. The extra 512² texture costs 2 MiB. It is only filled
when there are active packets.

The repeated 580 m/s flight reported 0.40 mm RMS for active contacts.
Across all 6,880 samples including the approach, RMS was 0.34 mm and the
peak was 3.35 mm. The diagonal swim had 0.08 mm RMS across 15,904 points
and a peak of 0.75 mm. Other measured maxima in mm were 2.60 in the
separate impact, 2.59 at the breaking front, 1.57 in the hydrocarbon
canyon, 4.32 on Titan, 2.81 in the generated seasonal route, and 7.96
in the Earth storm. These are in game results for the full detail field
on the development build before optimizing pressure tile selection.
The test runner now checks both missing probes and out of range values.

### Refinement 38. Cost of a full wake

On the GPU, form two masks of the swept segments and rings that can
affect each 8 × 8 tile. Visit only those packets, still in CPU order.
In a scratch build, five nonfinite probes exposed an assumption that
workgroup memory would start at zero. The engine can skip that clear.
Added an explicit atomic clear, a workgroup barrier before constructing
the masks, another one before reading and a packet count bound.
A check every frame on the fast flight then returned 81,024 finite
samples, 0.33 mm RMS elevation error and 4.00 mm maximum. Independent
runs peaked at 3.35 mm in flight, 0.84 mm wading and 2.60 mm at impact.

The two whole flights were too variable to measure the cost of the
wave grids alone. Added nested Vulkan timestamps for the field, foam
transport, shadow and caustic passes. At 3440 × 1440 on the same
development executable with the original and new field shaders,
`flyby` measured 0.15/0.15/0.15 ms for the field with the full scan and
0.09/0.10/0.10 ms with tile masks. Total ocean compute was 0.17/0.17/0.17
and 0.11/0.12/0.12 ms. The complete frames were 12.54/10.58/10.07 ms
and 12.68/11.10/10.80 ms. These runs support keeping the smaller field
workload. They do not establish higher overall fps. The transparent
pass dominates the GPU cost in this view.

### Refinement 39. Ice close to the eye

Frost in the sunset glide showed regular stripes. Two rotated sampling
directions, a low frequency warp and a slope correction broke up the
aligned facets. The first repeat lost too much relief on the plate
interiors. Added fine frost following the drift, with the offset reduced
to a short period in double precision and the cover responding to
temperature and maturity. Inspected the floes, plate interiors at 48 cm
eye clearance, submerged cracks and packed ice in 12 stills and the
201 frame moving view. The fine grains and cracks remained visible
without the earlier repeating zigzag.

### Refinement 40. Sound of returning drops

Listened to the rock strike and flight collision with synchronized game
audio. Both had a narrow, nearly mono wash. Retained the localized
pressure impulse. Mixed in decorrelated left and right noise at constant
power according to how much of the scene the falling sheet occupies.
Used two families of the actual spray launches with gravity and air drag
to predict when water returns. See [Harmonic Fluids](https://www.cs.cornell.edu/projects/HarmonicFluids/)
and [McCormack et al. on spatial rendering](https://leomccormack.github.io/sparta-site/docs/help/related-publications/mccormack2021rendering.pdf)
for the separate ideas of resonant bubbles and spatial coherence.

The 8.2 s rock strike retained a focused arrival, with stereo correlation
0.97 at 1.4 s. The later return at 5.95 s changed from 0.88 to 0.53.
The 6.5 s flight collision had a 456.63 m/s entry, a visible crown,
collapse and an audible tail after 2.65 s. Both captures were stereo
at 48 kHz, with peaks below 0.22 full scale and no clipped samples.

### Refinement 41. The view inside a cavity and actual controls

Take the camera sample after coupling this frame's impulses. Tested a
stationary eye just under the surface at a 380 m/s scripted impact.
The clearance went from −0.022 m to +2.038 m, then back below water.
Inspected the rising wall from inside and the submerged view after it
closed. Comparing 6,112 points gave a peak error of 1.05 mm. An actual
charged Viltrumite clap at hover produced a blast with 117.16 m/s
equivalent speed and a spray ring. The pistol test found a 351 m/s
entry and a second round emerging at 122 m/s. An additional deep shot
never reached the surface. Multiple shotgun pellets crossed. Added
separate checks for these actions. Also flew through Titan's lake in
natural light at 94.67 K, with 284 frames and 9.467 s of stereo audio.

### Resolution study

Repeated the same 0.54 to 24.85 m significant wave height run
(`measure`) on the RTX 5080. A forced 2,048 MiB cache budget selected
the 256² path. The height RMS was 6.90 mm across 15,008 samples and the
largest absolute error was 48.84 mm. At 1024² there were 12,832 samples,
0.82 mm RMS and 7.41 mm peak. The 512² reference peaked at 7.96 mm.
In the 580 m/s `cone` route the same three sizes, from smallest to
largest, peaked at 37.82, 3.35 and 0.62 mm. The default stays at 512².
The 1024² grid has four times as many cells. The budget override tests
a code path on this computer, not the performance of a 2 GiB card.

At 3440 × 1440 the `live` development run measured 10.62 ms for
open water, 12.17 for the gale, 15.20 for the reef, 9.13 submerged and
15.00 for the ice. At the reef the opaque and transparent passes
measured 7.45 and 5.73 ms. The field itself took 0.09 ms, and
the four caustic depth slices another 0.10 ms.

### Refinement 42. Landing and swimming

A walk placement on Titan reached the coarse ground while the visible
shore still stood 265 m higher than the resolved lake bed. The local tide
was about −3 m. Treat placement as an arrival until a deep enough column
and the collision bed agree or movement starts. Keep a V switch from
free flight as an actual fall. A forming cavity also uncovered the feet
and caused seven entry and exit events in a single fall. Require outward
relative motion to rearm the crossing. On the repeated Titan run direct
placement caused no impact. Switching from 31.3 m caused one entry
at 8.98 m/s. The eye reached 3.55 m under the surface before the swim
back up. The beach walk, wade, diagonal dive and walk out compared
14,624 field samples. Height RMS was 0.08 mm and peak error 0.72 mm.

### Refinement 43. Displacement on four worlds

Tested the same crate, sealed drum and concrete with actual rigid bodies.
Averages use four readings after initial impact. The product of liquid
density and submerged volume fraction should be close to the bulk mass
per cubic metre of hull even where gravity and composition change.

| Site | Liquid kg/m³ | Crate kg/m³ | Drum kg/m³ |
| --- | ---: | ---: | ---: |
| Earth | 1025 | 68.7 | 160.4 |
| Titan | 628 | 73.5 | 153.9 |
| Generated hydrocarbon canyon | 477 | 68.7 | 160.4 |
| Generated brine | 1151 | 69.1 | 160.3 |

Concrete sank on all four. Titan's objects were still bobbing. The
original canyon starting point drifted from almost 20 m depth into
a 2.3 m column by the bank. Kept that route as `bend`. Added `delta`
farther across the channel. The diver reached 2.14 m and returned.
These runs allow 19% for wave motion on the moving props. The
still water unit test checks the equilibrium separately.

### Refinement 44. Shots below the surface

A shot confined to the water lost energy correctly but left no visible
gas. Added bounded [entrainment](ocean-spray.md#bubbles-left-by-a-shot)
using the same resistance as weapon impulses. Added a submerged
directional sound. Checked pressure, viscosity, travel time, hit limits
and allocation. The `bubbles` movie showed three pistol trails of about
1.56 m at 3.8 m depth. No surface splash. Listened to the 180 frame
sequence with its own 3.000 s recording. Peak amplitude was 0.171.
The separate `gun` route passed the entry, exit and pellet checks.

### Refinement 45. Keep lighting shared and compile one surface at a time

Removed the evaluation of soil, cities, lava and snow on the separate
transparent surface. It still uses the same light and wet mask as the
terrain, including secondary stars, shadows and the collision tile.
Then separated the vertex paths and fragment entry points. Development
runs used the existing blend flag for the trial. The landed change uses
the water key directly through `SEA_SURFACE`, shared by both stages.

| 3440 × 1440 test | Clear | Gale | Reef |
| --- | ---: | ---: | ---: |
| Unchanged, transparent GPU ms | 6.05 | 7.51 | 5.71 |
| Unchanged repeat | 6.21 | 7.69 | 5.71 |
| Only light and coverage | 4.55 | 5.90 | 4.18 |
| Separate shader paths | 4.36 | 6.01 | 4.04 |
| Separate paths, full frame ms | 9.09 | 10.29 | 13.42 |

The water pipeline's build wait fell from 10.5 and 9.9 s to 6.1 s,
then 2.7 s. Other variants still compile in parallel. All WESL and Naga
checks passed, including the sea, regular and fine terrain variants.
Compared paused images of each view. Mean absolute channel changes
from the lighting revision to the separate paths were 0.24, 0.23 and
0.55 in 8 bit output. The two unchanged runs differed by 0.77, 0.67
and 1.07 respectively. Approximate thin foam gave no consistent saving.

On a separate shallow route, removing all soil detail would save
1.2 to 1.5 ms but blur the visible floor. Skipping swash and sediment
saved under 0.5 ms. Taking off all water lighting on the ground sped
up the reef by 2.74 ms on the opaque pass but lost the actual bottom
transmission, the moving waterline and caustics. Kept all three.

### Refinement 46. Offshore sources and measured whitecaps

Added [swell from earlier offshore weather](ocean-fetch.md#earlier-weather-and-arriving-waves).
All four new numerical tests passed, including a short storm impulse
that sent its long train to the observer first. In the North Pacific
with no local wind the seven date sweep gave 0.818 to 1.843 m of incoming
significant height. Restoring January 17 gave the same 1.8434 m, 13.69 h,
398.8 km, moving towards 64°. Reversing local winds of 18 m/s left that
train intact. At the same location Hs reached 7.49 m under the combined
forcing. The repeated `measure` route sampled 14,176 points and gave
0.94 mm height RMS, 8.47 mm peak. `titan`, `tides` and `incoming` passed.
In the Titan lake, reversing 1.7 m/s wind changed Hs from 9 to 47 cm.
Calm Earth, gale and reef timings were 9.07, 10.18 and 13.33 ms.

Added a wind sweep with a top down moving camera and 12 observations
at each of nine speeds. The original strain cutoff left almost no
moderate whitecaps and too much foam in extreme wind. Used the combined
wind fit of [Brumer et al., table 1](https://doi.org/10.1175/JPO-D-17-0005.1)
as a calibration target for Earth. Estimated the log area response to
the strain cutoff from diagnostic images. Roll off coverage smoothly
above the measured range. The initial revision gave whole image areas
of 1.29% at 12 m/s, 4.80% at 24 and 7.96% at 30 for a 0.20 foam threshold.
The first two values are close to the 1.36% and 5.11% targets. These are
short projected image samples, unlike the paper's long observational
averages. Splitting the image into radial ranges showed this apparent
match hid a sparse outer band. At 12 m/s the inner 60 m measured 3.28%,
but beyond 117 m the threshold was almost never reached. Added an
explicit test of both ranges and kept the failing control.

### Refinement 47. Extend the visible breaking zone

Added a second strain estimate outside the 216 m window. The GPU
reconstructs the principal compression of both wave bands over 912 m
and the long band over 11.26 km. Tried a 10% correction for the blur of
the bilinear filter. At 24 m/s bright foam covered 6.15% near the camera
and 10.39% in the outer region. Removing the extra gain gave 6.14%
and 7.01%. At 12 m/s it gave 1.93% and 1.46%. All nine wind speeds
passed the image checks. The 3440 × 1440 clear, gale and reef cases
took 9.14, 10.30 and 13.37 ms per frame.

In a separate climb the foam highlighted a repeating pattern of crossing
waves at 1 and 3.5 km altitude. Reverting the breaking shader hid some
of the pattern. The older reflection had it too.

### Refinement 48. Remove repeated rows of long wave crests

Changed the longest band from 32 to 128 directions and wavelengths.
Kept total spectral weight per interval and all three smaller bands.
This affects actual displacements, offshore swell projection, coast input
and contact points as well as normals. All 163 focused tests passed.
The gale route compared 12,608 GPU field samples with the CPU. Height
RMS was 1.58 mm and peak error 9.23 mm through Hs 24.83 m. The moving
camera wind sweep gave 1.78% inner and 1.75% outer bright coverage at
12 m/s, 5.51% and 8.51% at 24. All nine mask checks passed.

Checked the centre 512² luminance region of 2160 × 1080 images in the
same 16 m/s wind. Windowed with a Hann taper and suppressed frequencies
below ten or above 144 cycles per crop. At 1,010 m the strongest 40 bins
fell from 35.4 to 18.5% of the filtered power. Peak autocorrelation for
20 to 160 pixel shifts fell from 0.391 to 0.154. At 3,500 m the numbers
were 40.2 to 18.0% and 0.550 to 0.272. The full resolution clear, gale
and reef timings rose to 9.43, 10.64 and 13.65 ms. The field pass grew
from 0.11 to 0.25 ms. Retained the denser spectrum. Pale bands at
altitude still need attention.

### Refinement 49. Filter aerial glints and mask the tile edge

Tested two approaches to the pale crossing streaks. Weighted coarse
coverage by the fraction of the compression that can still be seen.
Broke up the rest at 64, 16 and 4 m, advected with local drift. The new
1,010 m capture had 6.1% of power in the strongest 40 bins and 0.064
peak side correlation. At 3,500 m the reflection itself dominates,
at 19.3% and 0.288. In the moving wind sweep at 146 m all 108 masks
still passed with the new coarse coverage.

The straight down view at 514 m exposed a square glint in the 216 m
grid and a dark hairline between patches. Filtered the middle band
before blending in the coast and contact solution. Shift the missing
energy into a wider sampled field and unresolved roughness. Use the
water mesh's overlap only where a second layer cannot refract the
same shallow water. Repeated the 80 to 9,200 m vertical sequence, six
oblique views and an independent 3 m to 4,900 km flight. Checked the
514 m seam and glint again. The storm comparison gave 1.44 mm RMS
and 9.23 mm maximum height error over 15,680 samples. The walk from
sand into the sea, dive and return to land passed with the new
spectrum. It gave 0.14 mm RMS and 2.05 mm maximum over 16,416 points.
Listened to the change in sound on diving and to the storm listener.
A 36 m/s wind in daylight revealed very little airborne spray over
breaking crests away from shore.

### Refinement 50. A transported cloud of windborne spray

Added [spindrift](ocean-spray.md#wind-above-a-breaking-wave) to the
GPU history. The first implementation launched it only on steep, high
faces. Of seven matched 36 m/s views, none changed by more than 0.25
levels of average absolute colour in the recorded 8 bit channels.
Including the active foam below the crest and adjusting the area per
particle raised this change to 1.6 to 3.0 levels per channel. The
control used the same spectrum, weather, date and camera. The finer
drops had an effect but did not reproduce the separate bursts at
the lips. The release model uses slightly less foam and gain than
the second experiment.

### Refinement 51. Direct checks on the suspended layer

Extended the optional asynchronous comparison to read the airborne
moments beside the 32 height samples. The first 36 m/s rise and fall
test returned 14,176 samples, 1.21 mm RMS height difference, a maximum
suspended vertical optical weight of 0.05481, and zero in the last
eight reports after the wind fell to 5.5 m/s. Reviewed the 192 frame
24 m/s film and its stereo recording. The full frame average combines
nearby pockets of spray with the sky. It cannot measure the peak on a
crest.

### Refinement 52. Wind torn drops and downwind sheets

The old crest pool sent only 64 of 192 particles per batch into the
air. Increasing the count in the shader alone changed less than 0.001%
of pixels by more than three levels in five of seven views. Increased
the search for steep faces during actual strong shear. Sample smaller
breaking waves within the troughs as well as on high faces. Keep a
minimum separation between launches and add their vertical orbital
speed. Added a bounded set of up to 48 crest strips. In the same
36 m/s wind the visible difference covered 4.0 to 17.6% of the seven
images. Stretched the initially round puffs along the local wind and
rechecked the low crossing and view from above. The final crossing
showed individual drops silhouetted against the sky and a streamer
running downwind. The corresponding 457 m/s flight impact film retained
the cavity, rising crown, return jet, foam and 6.5 s audio.

The first 3440 × 1440 live run with the new allocation gave clear
9.74 ms, gale 11.19 ms, reef 13.80 ms, submerged 8.27 ms and ice
13.40 ms. The 99th percentiles were 11.63, 12.87, 15.21, 10.23
and 14.61 ms. Spray cost 0.06 ms in the gale. The airborne volume
took 0.27 ms. Natural storm visits also passed with Hs up to 8.96 m.
The final streamer variant passed the rise and fall check with
12,224 GPU samples and a 7.92 mm maximum height error.

### Refinement 53. Interactions within a crest

Summing a separate Stokes correction for each mode made a crest
more symmetric when the same wave was split into more samples. Added
the cross terms for pairs of long waves close in angle and log
wavelength. One weighted complex sum plus a self term preserves the
single wave result. It also gives the slope and surface speed without
a loop over every pair. The coastal boundary, gameplay queries and
Vulkan fields share this expression.

A test splits the same crest into as many as 128 parts. A second test
checks slopes and vertical motion against finite differences. In 24,000
samples, height skewness rose from 0.012 to 0.194, mean displacement
changed from −0.40 to +0.33 mm and variance from 2.356 to 2.366 m².
All 168 focused tests passed. In a storm reaching Hs 24.8 m the
14,720 GPU samples differed from the gameplay height by 1.52 mm RMS,
10.46 mm at worst. During the actual walk, swim, dive and walk out
the 16,320 comparisons gave 0.14 mm RMS, 1.85 mm worst. The five live
views at 3440 × 1440 averaged 9.91, 11.40, 13.86, 8.16 and 13.51 ms
in the order clear sea, gale, reef, underwater and ice. These
measurements used the optimized development build.

### Refinement 54. Break up downwind spray

The strongest head on view at 38 m/s showed narrow parallel rows of
spray. Added transverse velocity fluctuations to fine droplets, tapered
their tails along the projected drag velocity and made opacity irregular
across the sheet. Compared the same cameras looking into the wind,
from above, across the wind and just over a wave. Fine spray became
patchier without losing the individual drops silhouetted against
the sky. The separate 36 m/s test gave a peak optical depth of
0.05481 and zero after a sustained calm. The sampler passed 13,376
comparisons in that run. Both MSAA variants passed shader validation.

### Refinements 55 and 56. Cross the poles during a flight

Recorded 192 consecutive frames on a great circle at constant altitude
for each of five routes. The original North Pole flight had no errors
in its height comparison, yet its waves changed in one frame. The
change in water image at frame 96 was 26.65 grey levels RMS, 2.62
times the nearby motion. At the Pacific date line and the terrain
face boundary the peak ratios were both 1.06. Added an image test
for these routes. It rejects the original polar recording.

First, changed the wind field near the rotation axis. The radii of
latitude circles now limit the local circulation. Eddies can travel
through the pole. Local and offshore winds use the same correction.
Transport a scripted wind along the flight. The gale and partial
ice passed. At low wind the image still changed by 3.51 levels at
the crossing, about twice the changes to either side. The new test
caught this smaller jump too.

Second, moved the simulation grid by parallel transport instead of
rebuilding it from the compass. Keep the compass for weather samples
and reading a heading. A test takes 16 paths through each pole.
All 177 focused tests passed. Frame 96 now differed by 1.65 levels
in calm water, in line with the surrounding motion. The gale with
6.03 m significant waves and the partial ice crossing reached at most
1.01 and 1.09 times nearby motion. All three image tests passed at
the original threshold, with 23,488 height samples in total. The
GPU and CPU heights agreed within 2.62 mm throughout those flights.
The polar flights temporarily set the temperature to expose water
inside the ice and returned to natural cold at the end.

### Refinement 57. Make the planetary data visible

* Select a loaded ocean world and use I to open its Wiki. The new Ocean
  tab reads the solvent mass split stored by the same resolver that built
  the liquid. It shows local wind, current, waves, immersion, optical
  and thermal measurements. A 193 sample plot reprojects the predicted
  gravitational potential at the camera direction. The 6, 24 and 72 hour
  ranges use the live tide model and catalog ephemerides. Direct universe
  edits turn off the prediction. They can change the actual orbital paths.
* Compared the chart against the scalar potential on a tilted planet
  with two inclined and eccentric orbits. Hourly values at two stations
  over a day agreed within 1e-9 m. An initial geometry with the moons
  73 degrees apart had a range of only 0.127 m, below my first expectation
  for this test. With an 11 degree offset the station crossed both
  -0.10 m and +0.25 m. All 181 focused tests passed. All 15 observations
  in forecast, shorttide and longtide agreed with the in-game changes of
  date to within 0.05 mm. Checked the panel on Titan, on a generated body
  with sulphur dioxide and at 1280 by 720. A dry moon clears the readings.

### Refinement 58. Break the pack ice

* Fast entries and concentrated impacts now consume some of their
  energy opening a cavity through the solid lid. The remaining energy
  reaches the liquid underneath. Up to eight openings move with the
  plate, admit swimmers, cut the collision mesh and clip the rendered
  surface independently of the normal current. Cooling can close them.
  See [contacts](ocean-contacts.md) for the assumptions.
* On a continuous lid the 7 and 14 m/s contacts left it intact. A 645 m/s
  impact opened roughly 11 m across. 7,904 GPU heights agreed with the
  CPU to 0.46 mm RMS, worst 2.57 mm. A 460 m/s hit let a player swim
  through and dive to 2.46 m below the surface. A filmed, powered
  457 m/s dive also broke through. Warming cleared the holes. The
  full release tests found the old buffer size in a layout assertion.
  Corrected that assertion and repeated the focused tests successfully.

### Refinement 59. One coastline on A3

* Reproduced the second coastline in the player recording at 16.483 N,
  38.784 E in RS 0-6-88941-1144-1826-8-2231489-66 A3. At 15:18:18 UTC
  on 2026-12-23 the local tide raises the sea 9.99 m. A narrow isthmus
  on the mean sea chart is under 9.86 m of water. Both shorelines
  previously showed during a zoom. Authoritative mapped lakes still use
  their maps. On procedural worlds, the two draws now use one tide
  relative to the bed, with a pixel width filter on the signed depth.
  A large tide uses the bed directly since the quantised mask loses
  about 22 cm per step at 10 m.
* The new tidalplain route samples eight places up close. It compares
  them to projected pixels over six altitudes and checks the falling
  tide six hours later. All 38 comparisons passed at both 1720 by 720
  and 3440 by 1440. Watched the zoom between 52 and 8.2 km. Rerunning
  the visit showed trees in a flooded lagoon. The scatter system now
  estimates the local high water mark from 96 fixed ephemeris samples.
  This keeps placement repeatable across visits. Rechecked the lagoon,
  inlet and dry land. 205 focused tests passed.
* A swim over the former land bridge succeeded. The old shore camera,
  however, stopped 8.86 m under the moving surface. Check the landing
  and shore controllers against the same datum next.

### Refinement 60. Place the camera on the same beach

* The game navigation and sound systems had a separate sea at zero.
  Use the active, local tide for landings, the shore camera, exposed
  ground, snow and acoustic queries. A collision can still mask water.
  Flight calculates waves directly from the loaded bed. The board's
  independent mesh still receives its own wave and tide offsets.
* A test with tidal height +10 or −5 m on a sloping beach found a
  directional bias in the old radial search. Comparing every bearing
  on the first ring with a crossing and bisecting the actual surface
  finds the nearby shore and avoids unloaded gaps. Reduce the setback
  when a strip of land is too narrow. 223 tests passed, 11 ignored.
* `baylanding` at 1920 by 960 moved the same camera from 8.86 m below
  the A3 sea to 1.94 m above it. It then checked a swim and a dive over
  the submerged neck. Six hours later the walker stood on dry ground.
  `bayzoom` matched all 1,520 projected samples over 240 frames at 30
  frames per second. The old executable failed on the very first frame.
  An earlier attempt with the old code logged a single Bevy mesh
  extraction error during startup on Earth. A second run was clean.

### Refinement 61. The sound and colour of an ice break

* Previously the surface kept the flat blue grey of the pack after the
  opening formed. The exposed share now uses the actual deep colour,
  roughness and capillary ripples of the liquid. Inspection of both faces
  confirmed a clear view through the opening. The solver also supplies
  the pressure and launch data for sound. This prevents the surrounding
  ice viscosity from erasing a second burst as water falls back.
* A new opening drives a short crack and six dispersive bending modes.
  Unit tests cover group speed, thickness, travel delay and pan. On a
  456.827 m/s dive through a 1.049 m plate, the opening radius was
  4.132 m. Heard the crack and the returning jet separately. Peak
  amplitude on the 6.5 second stereo recording was 0.2134 with no
  clipping. The overhead impact and the swimmer passed. The former
  compared 9,120 CPU and GPU heights, 0.47 mm RMS and 2.56 mm peak.
  All ten shore and controller regression routes also passed, including
  a saved and restored craft.

### Refinement 62. Water movement inside a broken ice sheet

* A crate in a 4.269 m radius opening through a 1.049 m plate stopped
  moving as soon as its landing settled. There was less than 0.1 mm
  of variation left in the surface. The liquid now rings in three damped
  gravity modes. Each moves equal volumes up and down and joins the
  irregular wall at zero height and slope. The renderer, drag, buoyancy
  and player sample the same displacement and velocity.
* On repeating the crate trial the surface moved through 88.3 mm. The
  vertical speed of the water ranged from −0.119 to 0.164 m/s. Both it and
  the crate settled. The new `icerock` route checks that response. Over
  8,896 GPU samples the difference from Rust was 0.45 mm RMS, 2.45 mm
  peak. The diver also passed. These tests used the new matching ice
  buffers on a separate executable while the earlier build stayed playable.

### Refinement 63. Sunlight through openings in pack ice

* Trace the refracted sun at the top and underside of the lid. Integrate
  single scattering along the common illuminated part of the viewing
  ray. This accounts for masking by the thickness of the ice at a low sun
  angle. The scattering aperture is a disk, the visible broken edge retains
  its detailed shape. No tracing on unbroken ice.
* Viewed the same opening directly below it, from the side, at the water
  and at depth. Light reaches the exposed shaft and falls off beneath the
  surrounding ice. On switching this term on, mean absolute change in
  the 8 bit channels was 8.50 looking up and 1.49 at the side. Checked
  both multisampling paths in Naga.

### Refinement 64. Keep settlements out of the tidal zone

* At 4.63537 S, 55.47186 E on Earth the street and light map admitted
  buildings, cars and lamps where the near shore simulation measured
  1.27 m of water. From above it was a grid of roofs in open water.
  Mapped and generated lots now need dry terrain as well as their own
  map checks. Use the same static high tide as trees. Check the downhill
  side of a building before both drawing it and emitting collision probes.
  Apply the bank to ground streets, road grading and the jobs that query
  street lamps and town echoes. Road workers share the tide projections
  and evaluate at the centre of their small tile.
* The new image checks failed on the original beach and inlet views.
  Both passed on the corrected build. The inlet area with blue water in
  the study crop rose from 81 to 99 percent. In daylight the largest
  change in a dry Manhattan pixel was one code value. The night frame
  matched exactly. The six coastal views and five harbour views were
  checked visually. 228 focused tests passed, seven ignored. Pending
  activation of the matching ice layouts, the layout test is reserved for
  the locked release suite. Fifteen shader variants passed WESL and Naga.

### Refinement 65. The offshore side of the shelf

* Once the flooded town was gone, there was a band of brown water in
  deep blue. Repeated the descent at five heights. A constant bottom
  colour still gave the bands. Taking full precision triangle heights
  removed the fine stairsteps, but the broad discolouration remained.
  A depth diagnostic put both edges at 9 and 12 m. The cutoff intended
  to protect high mapped lakes was applied below the sea as well.
* The new weight uses signed elevation. On the deep side stay with the
  physical bed. Filter the level surface by a pixel in vertical depth.
  Use the same weight on the ground and water draws, including the
  transition to the mapped lake path. The 188 m view now has one broad
  blue channel. At 1.6 and 5 km the secondary border is gone. Inspected
  both inland water and the west shore of Tahoe. Rechecked the Caspian,
  orbit at 1,700 km, a dive and the Seychelles coast. This is not a
  simulation of extra water levels for mapped upland lakes.
* The seven flight comparison passed. A3 again matched 38 projections
  at 3440 × 1440, 1,520 in motion and the swim to dry ground. Released
  locally for testing with all eight ocean shaders. The actual release
  executable passed `bayzoom shelf`. The locked suite had 2,326 passes
  and 201 ignored. Tested 15 WESL configurations including scatter.

### Refinement 66. Asset ordering during startup

* Two launches among hundreds logged a Bevy mesh extraction error near
  the first sorted nebula upload. Inspected the engine and Bevy 0.20
  source. Adding a mesh and replacing it immediately on the next frame
  after the asset messages are collected can deliver both messages
  against the second copy. A small Bevy app reproduced 40 successful
  and 40 duplicate extractions in 120 frames. Updating first yielded
  80 successful transfers, none stale. Put the nebula uploader before
  the asset message collector, as for galaxy meshes. No change to the
  content or ordering of sprites. The earlier error did not identify
  the mesh by name. Retain the strict log check for every launch.

### Refinement 67. Give the wake enough vertices

Following a long low pass from the side exposed a row of teeth in the
white wake. Pressure windows already carried a detailed trench, but
the water surface only had a vertex at each terrain sample.

Three reference grids of 64, 128 and 256 cells now share the original
terrain patch boundaries. Their local corners come from double precision
directions. Each vertex projects onto the sphere and reads the original
triangle height from the water material. A finer mesh cannot dig through
a cliff or move the edge of a shoal. The extra samples move onto the
parent lattice before the mesh changes. Camera distance is continuous
across each edge. The original mesh and bounds remain available.

The first trial cleared the teeth behind the flying player. Full time
subdivision was expensive. Clear water averaged 13.71 ms versus 9.91 ms
in the earlier moving view. The reef cost 17.88 ms. Even with the added
vertices, metre scale ridges remained along the crest near the beach.
Two tests check the change of mesh and measure the error of the local
projection on every cube face for four radii.

### Refinement 68. Reconstruct the moving water between cells

The beach solver stores an average in a one metre square. At grazing
angles, direct linear interpolation made a regular row of sharp corners
in the top of a breaking front. A positive cubic B spline now reconstructs
the 16 neighbouring samples. In the shader four hardware filtered
lookups recover all the weights as in
[Sigg and Hadwiger, GPU Gems 2](https://developer.nvidia.com/gpugems/gpugems2/part-iii-high-quality-rendering/chapter-20-fast-third-order-texture-filtering).
The outer cell still uses linear interpolation. The solver and its
conservative fluxes are unchanged. Rust uses the same reconstruction
for elevation, foam, wetness, boundary weight and motion. Tests check
exact constants, a tilted plane, a single foam cell and its integral.

Compare a fixed 315 frame glide at the Seychelles. The test follows
the blue channel edge of the same moving front in 11 images, measuring
local deviation from a chord 48 pixels wide at 960 lines. The original
linear case measured a median 6 pixels. The trial shader reduced this
to 0.5 pixels. Review the rest of the glide visually as well. This
measurement is specific to the wave and light in this shot.

A second A3 test accelerated the clock by 1800 for six hours. Eight
stations flooded and drained in the order of their measured heights.
`tidefilm` logged 26 crossings over 360 images. At the end the water
was 13.5884 m below datum, within 1 mm of a direct jump. The 12 second
mix at 31 km was silent.

### Refinement 69. Limit the dense mesh to surf and disturbances

* Added three inputs to the choice of grid. Use the significant wave
  height inside the swash solution, the height and reach of waves from
  contacts and the distance from the viewer. Taper off detail after
  nearby packets decay. The finest target is 7.8 cm. Beyond 38 m it
  relaxes with the square of the distance. All grids are shared.
* With this choice the breaking front still measured 0.5 pixels of
  median deviation. But following the fast Viltrumite flight brought
  the teeth back. Check the mesh weights on actual film frames.

### Refinement 70. Retain the tide through a telescope

* Kept the field over A3 approximately 23.6 km across vertically as
  the eye moved from 31.334 km to 24,500 km above datum. The previous
  transition to a mean level depended on altitude alone. The tide
  gradually disappeared even when a bay filled the entire screen.
* Carry at most eight distant ocean tide tensors in the existing
  storage buffer. Choose by apparent size. Each record needs 48 bytes
  and has a radius, terrain seed, shelf and six tensor coefficients.
  Drop the coverage of the astronomical tide as the apparent radius
  falls from 24 to 3 pixels. No additional local simulation runs on
  these bodies. Resolve water before lighting the wet ground.
* At the original camera orientation 65 of 88 samples matched in the
  previous build. Carrying the tide into the distance produced 74.
  These are initial diagnostic counts. At the narrowest fields the
  scripted camera also rolled over. Terrain still lost the lagoon.

### Refinement 71. Make screenshots and their measurements correspond

* Discarded one set of Windows captures that returned valid 1 by 1
  PNGs. In scripted screenshot runs only, `SE_CAPTURE_HIDDEN=1`
  requests a real Vulkan surface with an invisible window. The proof
  tool now checks the requested dimensions of every still and sequence.
  A negative control rejected the original empty images.
* With tracing enabled the sequence logs the frame index, Julian date,
  seed, tide, six coefficients, eye height, wave height, mesh detail and
  count of disturbances on the frame that requests the image. The
  360 images of the A3 flood were each a simulated minute apart. The
  local range in this six hour span was −18.40 to +33.77 m.
* In a 215 image flight there were 48 active disturbances but a mesh
  weight of zero throughout. A test with an invisible window gave the
  same flaw, full size images and usable sound.

### Refinement 72. A view of the same shore from orbit

Terrain selection used the straight distance to a patch even at very
narrow fields of view. An entire inlet could reduce to a triangle.
Above 16 km on ocean bodies, gradually contract the axial distance
according to the focal length. Keep lateral distances unchanged. This
avoids requesting the extra levels around the whole planet. The vertex
morph applies the same rule. Other bodies, wide shots, cloud layers
and the walking camera keep their ordinary level of detail.

The 31, 180, 680, 1,100, 2,450 and 4,820 km checks matched. Above
that the lagoon and neck were back but the frame turned. The script's
radial up vector became parallel to the view. Check heading at nadir.

### Refinements 73 and 74. Follow the pilot and measure the actual mask

* A pilot can own the camera without the ordinary Follow binding. Before
  the controller moves, the previous eye used with the new planet centre
  can be off by roughly 500 m on Earth. Retain its last position on the
  body while that same view is pending. Reject the prediction on a jump,
  bind, free camera or remote flight. Check new contacts at the final pose.
  An initial test compile found two callers that needed the ordinary
  position. Rebuilt and checked explicit jumps and unbound motion too.
* Repeated `lowpass` at 108, 325 and 580 m/s. Mesh detail remained above
  0.59 for all 215 frames. 184 frames were above 0.90. The false triangles
  on the pressure ridge disappeared. The flight check now requires the
  detail on the actual ridge.
* Moist sand under shallow water can retain much of its original colour.
  The new `tidemask` flight measures the coverage at the point in the
  terrain pass that decides whether to shade water. It compares the
  rendered result for 360 minutes with the spherical tidal level and
  the surveyed bed at eight sites. On the first run 2,878 of 2,880
  classifications matched. The other two were within 3.3 cm vertically
  of the crossing. These are 13 by 13 pixel area samples and the survey
  uses a point height from a much closer view.

### Refinement 75. Look straight down without rolling

For the scripted surface view, take right from the requested heading
and the ground normal before applying pitch. This keeps the heading
when looking straight up or down. A direct test checks the limiting
orientation from either side. 260 focused tests passed. The field
layout test awaits the matched release. The orbital run now matched
all eight sites at all eleven heights, including 24,500 km at 0.055
degrees. This view is never close enough to start the ocean mixer.
The check accepts silence for the whole trip.

A hidden window hit presentation limits. For instance, it averaged
16.66 ms on the ice and 20.35 ms on clear water. A normal window at
3440 × 1440 took 10.72, 12.25, 16.72, 9.31 and 16.53 ms in the clear,
gale, reef, dive and ice views. The three wake views took 13.09,
11.35 and 10.84 ms. A second project on this computer started
compiling during parts of this run. The opaque pass on the shallow
reef took 9.35 ms of GPU time, up from 7.40 ms in pass 53. Test a
cheaper way of evaluating the surf field before the release timings.

### Refinement 76. Differentiate the surf in the solver frame

* The cubic filter required four neighbouring reconstructions per slope
  pair. Differences commute with interpolation on the fixed lattice.
  Write the rotated slope once at the grid cell. Reconstruct it beside
  the displacement, instead of shifting by a metre in each camera axis.
  All three subregions fit in layer 6 even at 256². Skip spectral blending
  where the surf has fully replaced it. Rust applies the same stencil,
  even if the compass turns relative to the transported frame.
* Compared a single steep wave at 37 angles. 261 focused tests passed.
  On five views of the same breaker the initial shader change moved
  the average 8 bit channel by 0.48 to 0.96 levels. Median edge
  deviation stayed 0.50 pixels. Heard the crest in the 10.5 s recording.
  During the first wade the GPU samples matched the earlier CPU slopes
  within 0.0008 RMS and height within 0.14 mm RMS over 16,352 points.
  The solver change also keeps the rotation consistent for diagonal waves.
* At 3440 × 1440 the underwater frame dropped from 9.31 to 8.91 ms.
  The reef stayed almost unchanged at 16.68 ms. Profile this separately.

### Refinement 77. Reuse the shoreline height at the reef

* Paired trials in separate game builds at the same reef. The control
  took 16.70 ms. Omitting waves from the bottom pass gave 16.14,
  omitting detailed soil on the bed 15.49 and dropping close aerial
  perspective 15.46. The second lost most of the texture of the reef.
  Kept the full optics, movement and detail.
* Several reads of the terrain alpha repeated the noise that shifts
  the lookup coordinates. Use the alpha of the normal sample already
  in hand. At close range the chart's weight is zero, so the water
  draw can also avoid the lookup. With both changes the short reef
  view took 13.56 ms and its opaque pass 6.37 ms.
* The repeat of the full moving route gave 10.37 ms in clear water,
  12.10 ms in a gale, 13.49 ms over the reef, 8.36 ms submerged and
  13.72 ms over the ice. The three wake views took 12.80, 10.80 and
  10.61 ms. Timings are for the optimized development build on the
  RTX 5080 at 3440 × 1440.

### Refinement 78. Remember the ebb on an unvisited beach

* A coast only retained the moisture from waves that passed through
  the 96 m patch while someone was there. Added twelve hours of
  projected high water and a liquid dependent drying curve for exposed
  sand. [Method, measurements and limits](ocean-coast.md#a-beach-after-the-tide-falls).
  This can darken exposed soil. Reflections, coverage, collisions,
  the actual tide, wave runup and flood depth are independent of it.
* The first compile found the new field missing in the empty frame.
  Set it to zero and reran 264 focused tests successfully. These
  include weak gravity, viscous and evaporating solvents, a linear
  ebb, repeated tides and time sample boundaries.
* On A3 at 16.4646363 N, 38.7251372 E, the original 15:18:18 visit
  saw 9.867 m of liquid over the bank. At 17:00:48 local tide was
  −0.0542 m and at 18:29:00 it was −0.0586 m. Both left dry ground.
  At 342.93 K the local liquid gave a 10.46 cm fringe and 6,756 s
  for the saturation to halve. With the preceding tides included,
  the same bank brightened from 126.12 to 129.96 in 8 bit luma.
  After the next cycle the fresh exposure read 127.09. On winding
  back it was 126.12. The control gave 135.50 to 135.58 at the
  same times. The flooded view differed by 0.0011 colour levels per
  channel on average. Also looked at the sand from 13 metres. The
  new drying route checks the bank after a flood, on both sides of
  low tide, on a separate ebb and after moving the clock back.

### Refinements 79 and 80. Sidewinder gear on slopes and moving shores

* The Antarctic `snow_mods` flight left the board after an Ollie
  and could no longer spawn the Sidewinder. The same commands in
  1.8.1 spawned it 18 m away. The new height field check caught
  a buried corner of the upright box around a tilted ship. Test
  the box in the ship's frame, including the ice faces, edges,
  buildings and props. The repeat spawned at 18 m, left all three
  gear marks and landed at 8.6 m/s within 1 cm of the ground.
  A new test checks the old false overlap on a gentle slope and
  rejects a steep grade and an obstructed site.
* On the flooded A3 bank, spawning on the board mesh placed the
  feet 10.7 m too low. Query the moving surface at each leg on
  spawn and when leaving the seat. Prefer the active plate on ice
  and the bed in a dry column. With the fix the ship appeared at
  0.0 m, the same frame in which the player was treading water.
  Gear heights over the bed were 8.98 m and 8.76 m at the two
  readings. The new `tidaldock` check passes the repeat and
  rejects the submerged start. An Indian Ocean run reached a
  touchdown at 8.7 m/s but reported a Bevy diagnostic readback
  warning after exit. Limit GPU timing to the routes that request
  measurements and rerun the complete check.
* Pass 79 passed 2,338 locked tests with 201 ignored. Pass 80
  passed 270 focused tests including the new clearance tests.

### Refinements 81 through 86. Sun path, short waves and reflected energy

* Two short wave bands, from 2.8 cm to 1.9 m, faded with distance
  from the camera. The shortest waves were invisible even from a
  standing position. Pass 81 sampled 64 of the existing modes at
  the pixel. Their contribution now depends on the projected
  wavelength. Unresolved waves contribute to the width of the
  reflection. In the calm Indian Ocean view from 2.85 m up at
  2560 × 1200, horizontal luma differences in the lower 47% of the
  image rose from 1.15 to 3.65 RMS over one pixel. Across 16 pixels
  the change was 8.91 to 16.52. Checked the glint at sunset too.
* At 3440 × 1440 on the RTX 5080, the three timed views in the
  development build went from 10.35, 11.94 and 13.63 ms to 11.08,
  12.76 and 14.86 ms. Pass 82 skipped the tail of the sorted
  bands using a bound on the narrow axis of the projected footprint.
  Six image comparisons were identical through the 99th percentile.
  The clear transparent pass went from 6.75 to 6.54 ms but whole
  frame times were close. Left out the later samples that
  overlapped another project's build.
* Pass 83 integrated the exact dielectric return. Pass 84 fit the
  mean over the slopes visible to the camera. See
  [the fit and limits](ocean-rendering.md#short-wave-and-reflection-filtering).
  On 27,000 independent samples the mean absolute error in reflected
  fraction was 0.00243, RMS 0.00343 and maximum 0.0272. The Indian
  Ocean luma measurements were 3.45 and 15.42 with a much clearer
  path of light near the horizon.
* Pass 85 produced conspicuous streaks in fast motion. Dropped
  that change. Pass 86 added 32 probes to compare the live GPU
  with a 40 × 12 numerical integral in Rust. The first repeat of
  `measure` ranged from 0.54 to 24.83 m significant wave height.
  11,904 samples were within 9.76 mm, 1.46 mm RMS. Reflection error
  reached 0.00356 RMS and 0.01176 peak. Titan gave 0.44 mm RMS and
  2.62 mm peak over 9,888 samples. Both ship checks now pass.

### Refinements 87 through 89. Visual stability in fast flight

* Used an identical 208 frame flight with a stationary reference,
  200 m of travel at 109 m/s, then a stop. Measured the frame
  difference after removing the slowly varying lighting. Pass 84
  gave 13.55 RMS. Passes 85 and 87 gave 3.80 and 3.65 but lost
  too much detail in the glint. Pass 88 gave 8.70, down 36%, with
  the same detail at rest. The new `ripples` check rejects all
  three earlier versions. It compares moving alias energy to
  stationary detail so a blurred image cannot pass by accident.
* Pass 89 combined pixel and motion footprints before evaluating
  individual modes. It also uses the liquid's dielectric return
  on the direct sun highlights. The next flight gave a ratio of
  0.752 to stationary detail. Pass 86 passed 271 focused tests.

### Player report and new verification criteria for molten rock

The renderer was taking the sum of three climate indices as an area
fraction. The tidal term depends on the logarithm of total power, with
no division by surface area. In 210 generated systems with five host
spectra the previous decision returned lowland lava on 264 of 6,255
bodies below 245 K and 129 of 606 between 245 and 350 K. The selection
used bodies with positive mass, radius from 150 to 16,000 km and bulk
class below Neptune. In the installed catalog the engine's TRAPPIST-1 d
had 4.01 W/m² tidal flux but 26.25% assigned to lava and Proxima b
had 0.148 W/m² but 13.93%. These are game values. The previous lava
flight even expected a glowing lake on the former world.

* [x] Record the rule in AGENTS.md and reproduce the source selection.
* [x] Separate surface melting, local sources, maps, authored controls,
  impact melting and frozen or dry ground. Check the heat budget,
  placement, terrain queries, city and plant exclusion and persistence.
* [ ] Verify absence and presence in the actual game. Repeat the
  inventory, revisit flat A3 and the city on an inhabited volcanic
  moon, update regression flights and check the portable build.

### Refinements 90 through 94. Reflections at the waterline

* Pass 90 marched the linear clip transform of each reflection ray.
  A first scripted ship test started in the walking camera over land
  and used the fixed clock. Discarded both timings. Repeated in free
  flight at 3440 × 1440 with the normal frame clock. The transparent
  pass took 6.66 and 6.17 ms before and 6.61 and 6.21 ms after. Without
  tracing any reflected hulls or terrain the cost was 5.76 and 5.53 ms.
  Kept the visible reflections. Investigate the empty ocean case.
* A thin band of green ground appeared above the dark meniscus on A3.
  A fixed 144 frame dive reproduced it. Matching the near triangles
  to the side of the aperture helped the silhouette but left the
  discoloured patch. Disabling refraction in pass 92 removed it.
  The refracted sample could look up a submerged pixel awaiting the
  later volume pass and show its unattenuated bottom in air.
* Pass 93 limits the offset using the surface at the two ends of the
  refracted ray. Pass 94 reuses the known clearance and scales the
  margin in shallow water. The new `dome` test measured up to 4.812%
  of the view contaminated before and 0.0001% after. Reviewed the
  split view, the Earth crossing and the high tide ship again. The
  corrected shader passed all 15 WESL and Naga configurations.

### Refinements 95 through 99. Volcanism and the cost of an empty reflection

* Pass 95 fixed the source of the player report. The climate table's
  `lava_coverage` is an activity index. Preserve its original value for
  tools. Explicit catalog settings still win, including zero, authored
  lava maps and the control that disables procedural lava. Never infer
  a lake from the surface colour class. Io uses its own mapped pits.
* A sampled area is only a budget on exposed rock. Pass 96 divided
  internal heat by the whole surface area. The inventory includes
  tidal work in the interior term, so adding them would double count
  it. Subtract 1 W/m² of diffuse heat, bound the energy available to
  local pools to 32% of the rest and estimate radiation from hot gaps
  in a crust with 14% exposed and emissivity 0.95. Cap the footprint
  at 0.3%. These are simulation choices. The broad scale is informed
  by [Lava worlds](https://www.sciencedirect.com/science/article/abs/pii/S000928192030146X),
  [Io's global heat flow](https://ntrs.nasa.gov/citations/20110007901)
  and [Juno's observations of local sources](https://www.nasa.gov/missions/juno/nasas-juno-takes-temperature-of-jupiters-fiery-moon-io/).
  This predicts neither observed volcanism on exoplanets nor the
  timing of eruptions. Test the actual assigned values in this game.
* Seed the pit locations, distribute their area without rounding it up
  to whole tiles, sample the six root grids in a fixed order and keep
  a level per site. Reject deep ravines, ice shells and the full 64 m
  tidal margin. Only heat the flat, supported part of a site. On
  TRAPPIST-1 d the upper limit dropped from 26.25% to 0.003635%.
  In the game the former lowland is dark at night. Flew to the six
  largest sites from above and to two at ground level. At 27.828185 S,
  167.118829 E the moving lake and its rim were both present.
* Pass 97 added a capture of the actual shader decision. A centre
  circle avoids stars, nebulae and the limb. On one visit to each of
  Proxima b, TRAPPIST-1 e and Titan, zero of 441,757 pixels showed
  lava. For TRAPPIST-1 d and Gliese 12 b the same views contained
  29 and 16 pixels. Measured 507 pixels in a smaller circle over
  Io, and a fully molten view on Kepler-1415 b. These are projections,
  not the fraction of the globe that is molten.
* Pass 97 also tested skipping the empty part of the reflection
  search. A complete depth hierarchy as in [GPUOpen's discussion of
  screen space reflections](https://gpuopen.com/manuals/fidelityfx_sdk/techniques/stochastic-screen-space-reflections/)
  costs additional passes. The ready background pass can instead
  set a single GPU bit for opaque objects closer than 208 m. This
  bounds all reachable ray lengths and the refracted samples. No
  copy to the CPU. On open Earth at 3440 × 1440 the transparent pass
  went from 6.61 and 6.21 ms to 5.65 and 5.31 ms. Total frame means
  went from 11.05 and 11.02 to 11.37 and 11.15 ms. Do not claim an
  overall speedup. A real time pause admitted a different fraction of
  a second, so repeated with a fixed clock and a pause before setting
  the date. Across three 2200 × 1040 views the largest mean absolute
  difference was 0.0028 of 255 per channel.
* Pass 98 corrected the unbuilt belt around each pit. The old regional
  clearance hid ordinary settlements for kilometres. Use an equal
  area projection, a seeded fractured rim and a clearance proportional
  to pit size. The same street, terrain, plant and lighting tests
  follow it. Checked ten locations on 2MASSW J1338261+414034 4.3.
  None had lit pixels in the five pixel buffer. The first and fourth
  central crops recovered 24,628 and 41,122 lit pixels from zero.
  Checked the generated planet RS 8514-916-5-1030-108 B1 and a heated
  moon in RS 8514-916-6-8246-147. Both still have moving crust.
* Pass 99 aligned ordinary bedrock with the impact layer at 1250 K.
  This is close to the 980 °C solidus measured in [Makaopuhi lava
  lake](https://pubs.usgs.gov/pp/1004/report.pdf). Use 1373.15 K
  for streaming basalt. Compare [cooling Hawaiian lava](https://www.usgs.gov/observatories/hvo/news/volcano-watch-how-do-lava-flows-cool-and-how-long-does-it-take).
  Where most of the body is metal, shift both temperatures towards
  the [iron melting point](https://periodic-table.rsc.org/element/26/iron)
  in the existing simulator table. An ice shell still excludes rock
  regardless of the palette. Crust chemistry and exposed metal are
  estimates from bulk composition. The simulator keeps control of the
  liquid fractions it explicitly supplies on impacts.

### Refinement 100. Check the temperature of the material

* While checking the lights at 24.047685 N, 9.80 W on
  2MASSW J1338261+414034 4.3, the info panel showed 311 K.
  The sea took its reference from the 367.89 K generation step.
  A second comparison of 7,887 generated bodies and 2,366 catalog
  entries, including bodies without mass, showed why this matters.
  On the 181 generated wet bodies the mean absolute difference
  from the info panel was 9.5 K for the generation step and 3.4 K
  for the thermal model's mean at the sampled date. An ocean can
  cross a freezing or boiling point in this interval.
* Use the same mean as the planet's class and respect declared
  climate limits. The panel also reflects the present star distances
  and season. Use the stable reference for permanent bedrock melt,
  sea ice, weather and snow. Keep the volatile inventory, dissolved
  material, terrain noise and elevation grids of the original seed.
  Distinguish a lock to the parent moon or planet from a lock to
  the star. Keep the original terrain generation flag unchanged.
* On December 21 at 18:05:56 UTC in the game the volcanic moon's
  thermal mean was 312.95 K and its local sea was 322.74 K, down
  from 379.40 K. The vent bed was 3,410.75 m above the datum, with
  no water. At TRAPPIST-1 d the same camera over 82.44 m of water
  went from 305.70 K to 231.18 K, below the mixture's 261.71 K
  freezing point. The panel showed a 221 K average, the reference
  was 225.55 K. The surface held ice and the wave height was zero
  in the views from 230 m and 3 m. A separate dry vent was active.
  The new `phases` route includes these cases, Earth and Titan.
  A3 stayed liquid at 342.33 K at the submerged neck of the bay.

### Refinement 101. Keep seafloor heights out of city lights

* The night view over the Indian Ocean at 5.62 S, 49.38 E exposed
  a grid of bright patches, even with clouds and air hidden. Fine
  water meshes reuse a texture slot for the bed elevation. The final
  colour pass was treating those four packed bytes as a light map.
  The shader now adds emission only to the ground. Haze is common.
* `nightsea` rejected the old image and passed ten views of the
  corrected scene. The lower half of the night image went from a
  mean of 198.4 to 0.5 on the 8 bit scale with photo mode 0. The
  daylight mean stayed at 113.2. The orange sunset still reflected
  on the swells. Checked 18 WESL and Naga variants. Repeat the
  ground lights and lava checks in the release.

### Release checks in progress

* The locked release build finished at 20:15 UTC. The locked release
  suite passed 938 core, 4 engine library, 1,199 game and 209 Skate
  tests. It skipped 202 optional tests. Ran the installed inventory
  separately. The generation group below 350 K still contained 6,861
  generated bodies, for comparison with the old decision. With the
  updated mean, 5,965 were below 245 K and 731 were from 245 K to
  below 350 K. None received widespread lava. Of 7,887 generated
  worlds in the sample, 21 met the basin criterion and 734 had enough
  local heat to check the terrain for vents. These are candidate sites,
  not a count of visible vents. Of 290 installed catalog bodies in
  the sample, 91 were below 350 K. No cool body had extensive lava.
* The 19 pictures in `nightsea` and `phases` passed. The six world
  chemistry flight ran from 71.12 K to 408.99 K. The updated A3 shore
  matched 38 projections. During the running flight the player reached
  1.85 m of immersion. Jumping the clock by six hours left the player
  above the dry bed and the usual landing penalty applied.

### Refinement 102. Reflect the sky of the current world

* The water surface evaluated direct glints for four light sources, but
  its reflection and the view up from below only evaluated the sky
  for the first star. Include the extra stars and planet light with
  their own eclipses and ring shadows, and the atmosphere's own glow.
  Keep cloud attenuation and direct glints separate.
* Compared the same paused views with and without these contributions.
  On Earth the mean channel difference was 0.03 levels out of 255
  in daylight and 0.88 at dusk. At sea on RS 8514-1792-4-961-139 3
  the change was 8.38 levels and 4.91 below water. The night and
  procedural survey flights passed.
* In `channel`, time and weather ran normally over the flooded A3 neck.
  The 276 samples at 30 fps showed the tide rising from 10.722 to
  10.831 m during the dive. The eye reached 2.101 m under. Measured
  pressure spanned 25.38 kPa above the air reference. Checked frames
  on both crossings and listened to the 9.2 second stereo capture.

### Refinement 103. Break up the repeating sun path

* The 2.35 m shore view of RS 8514-1792-4-961-139 3 had a regular
  lattice in the sun reflection. Isolating the short bands reproduced
  it. A wider pixel filter alone sometimes made it stronger. Compared
  11 combinations of directional spread and phase variation in one
  paused view. Now each short crest covers a narrow range of directions.
  Two scales of distortion follow the current. The normal displacement
  of the player and the surface mesh is unchanged.
* A second sweep isolated the dark horizon strips to a hard dot product
  test in direct lighting. Compare nine masking functions. On the same
  955 by 42 pixel area the original sky pass showed 1,231 adjacent
  luma differences over 12. Fading the last visible facets left none.
  All 18 shader configurations passed WESL and Naga validation.
* Added `glitter`. It projects three six metre squares from the water
  into the frame, removes the large scale gradient, windows each
  square and checks the frequency peaks as well as detail. It also
  measures frame changes during a live 4.8 second glide. The strongest
  cycle in the original 1680 × 840 view held 10.16% of the measured
  energy. The new 3440 × 1440 view recorded 0.23%, 0.69% and 0.78%.
  Median frame change was 4.08 levels out of 255 and the maximum
  was 4.49. At different resolutions the closest shore command can
  select a different triangle in the same bay. The check verifies
  the bay, height, depth and body. Compare like resolutions separately.

### Refinement 104. Follow a skipped tide without falling

* A six hour date jump over a submerged neck left the player in midair
  when the tide retreated. The previous screenshot showed health 90.
  A swimmer now records the clock and equilibrium water height. Across
  a clock change longer than ten seconds only, sweep the actual hull
  vertically through the change in tide. Stop against the bed, a prop
  or a solid obstruction. Keep waves and normal dives out of this
  adjustment. Do not move a dry player or a player supported by ice.
* Two new tests cover both directions of time, an ellipsoid scale
  change, normal ticks and a drop greater than the available column.
  The focused build passed 320 tests. The new `baylanding` test checks
  grounding and health. Under the same clock jump the local tide
  dropped 24.649 m. The player moved down 7.735 m, stood on dry
  ground and kept all 100 health. Checked both the log and the HUD.
  `tidaldock`, `icefall` and `impact` also passed. The impact run
  compared 4,224 CPU and GPU samples at 0.59 mm height RMS.

### Refinement 105. One snow temperature from boots to orbit

* The walking terrain already used the thermal mean. The shader that
  replaced its snow mask in the distance still received the generation
  temperature. On TRAPPIST-1 d, 304.31 K for generation and 225.55 K
  for climate produced a line of bare terrain around the observer.
  Pass the same reference to both snow paths, including a running
  simulation's temperature when supplied. Use the rocky surface
  reference for basin glow too. Keep the original terrain seed,
  classification, rock style and gas giant deck temperature.
* Added `snowline`. First check a local vent. Then approach a dry
  patch at 28.12 S, 167.50 E, walk on the snow and visit the frozen
  ocean. The same warm starlight illuminates the site throughout.
  At 6000, 1650, 350, 45 m and on foot, the former blue to red
  brightness ratios were 0.374, 0.380, 0.635, 0.647 and 0.637.
  The older run fails the new image check. The new run passed at
  0.637, 0.640, 0.638, 0.647 and 0.637, with ground snow 1.000 at
  225.6 K. The nearby vent still glowed in the close view.

### Refinement 106. Remove a bright seam at the far coast

* A narrow cyan rim remained above a generated bay even when water
  faces were hidden. It disappeared when the air path to the ground
  was disabled. The scattering texture holds Rayleigh RGB plus the
  red channel of Mie scattering. Subtracting the two texture samples
  first left almost no red in the difference. Recovering the missing
  channels from that ratio exaggerated blue and green near the horizon.
* For a finite path reconstruct both endpoint colours. Subtract the
  far endpoint using the transmittance in each channel, then blend
  the two neighbouring rays at the horizon. This uses the finite
  segment calculation in [Bruneton's atmosphere reference](https://ebruneton.github.io/precomputed_atmospheric_scattering/atmosphere/functions.glsl.html#GetSkyRadianceToPoint).
  Keep the single lookup for the open sky. A model with a missing
  Rayleigh coefficient falls back to the Mie colour scale.
* The new `glitter` check follows the tangent of the bay. The central
  strip used to overshoot the brighter shoulder by 34.0 and 34.4
  colour levels at 1680 × 840 and 3440 × 1440 respectively. Both
  now read 0.00. The largest cycle in the three sampled reflection
  patches was 1.84% and 0.80%. Both 144 frame motion checks passed.
  Also inspected sun, twilight, night and submerged views. All 18
  shader configurations passed WESL and Naga validation.
* The locked release build finished at 21:14 UTC. A separate test
  package extracted outside the workspace. All 2,305 asset files
  including 126 shaders and 1,957 mod files matched the checkout.
  The executable SHA256 was
  `b78d7a05603712c958ae14041c2f31ce550496e92c6d5ab8e0e39fbad31ce338`.

### Verification 107. An eclipse is not a heat source

* The first `eclipse` flight after the thermal correction failed the old
  boiling check. The 7b moon's mean temperature is 276.49 K and the
  local liquid was 288.15 K, below the 332.59 K boiling point. The
  previous test had depended on the hotter generation temperature.
  Keep the real climate. Check the natural phase, inject a controlled
  heat pulse, cool it and restore the natural solution.
* The flight passed 11 images and 46 measurements. At 288.15, 349 and
  315 K the boiling fractions were 0, 1 and 0 and significant wave
  heights were 0.790, 0.543 and 0.782 m. Returning to natural conditions
  two days later gave 287.48 K and 0.819 m. The lower half of the
  eclipsed views stayed dark, including the steam. The test also
  requires daylight with eclipses off and again two days later.
* The locked release suite on the current source passed 938 core,
  4 engine library, 1,201 game and 209 Skate tests. In total 2,352
  passed, none failed and 202 optional tests were skipped. The installed
  inventory then passed separately, matching the counts at refinement
  100. Among 8,177 bodies checked, 6,787 were below 350 K. None of
  those had widespread molten basins. The search versus arrival
  comparison passed with 21 wet and 3,124 dry bodies. The separate
  1,000 tick Skate oracle matched.

### Verification 108. Keep genuine cold and temperate controls

* The longer lava mask run took 345 seconds of the 400 second limit.
  The last moon was correctly solid but failed an old requirement that
  the temperature of RS 8514-916-6-8246-147 3.2 stay below 350 K.
  Its climate mean is 373.83 K. Keep the solid rock requirement
  on that moon, add a separate cold one and verify the ranges on
  the cold, temperate and warmer worlds independently. Separate the
  catalog flights from the generated ones for both the material test
  and the normal lighting and motion comparisons.
* The repeated mask flights finished in 200 and 139 seconds. At 50 km
  over moons 6.1, 4.3 and 3.2, the means were 127.79, 272.03 and
  373.83 K. Each gave 0 molten pixels out of 441,757. With the same
  sample size, the orbital views over a generated 1,595 K planet and
  the hotter vents on another moon contained 10,092 and 385 molten
  pixels. The 11 catalog checks passed too. TRAPPIST-1 d showed 28
  molten pixels from 4,500 km and none over the former lowland. Io
  retained its mapped pools. Kepler-1415 b retained the molten basin.
  These counts measure the centre of a projected view, not global
  surface coverage.
* The separate Skate checks for holding a push, an ollie and a world
  swap while rolling passed against the unpacked mod data.

### Verification 109. Local glow, animation and city lights

* Retested ordinary ground and molten surfaces using the normal
  materials and a running clock. The former lowland on TRAPPIST-1 d
  and both sites on Kepler-444 A d had no bright cracks in the
  measured region and no change on resuming time. Verified the dark
  ground independently in the material view. At four active pools
  the paused differences were zero. After resuming, mean absolute
  changes were 16.86 and 13.90 colour levels on the two catalog
  bodies and 14.34 and 17.81 on the generated planet and moon.
* All 31 captures in `city_lights` passed on the same release.
  Three former lowlands on 2MASSW J1338261+414034 4.3 showed no
  lava. The western and eastern pools had 89,283 and 85,780 bright
  lava pixels, 24,688 and 41,213 town pixels and no street lights in
  either bank sample. The inlet also had none. The inland buildings,
  Earth at twilight, ringed colony and airless city checks passed.

### Verification 110. Follow a player through several systems

* Added the `travel` check after the report that every landing showed
  lava. Kept a single process and surface materials loaded across the
  whole trip. Each sampled Earth view, before and after the trip, had
  zero molten pixels out of 441,757. The same was true of Ganymede,
  Mars, Venus, the Moon and the red rock on 2MASSW J1338261+414034 4.3.
  Io had 507 in 255,133 mapped samples. On Kepler-1415 b the whole
  sample was molten. This checks the body assignment as well as
  whether the shader retained a previous world's heat.
* The separate weather flight passed its eleven visual checks. It
  included daylight on the sea, snow on Earth, rain, fog and lightning.
  All twelve listener checks passed. The close bolt was scheduled for
  2.418 s with an expected acoustic travel time of 2.427 s. The flight
  through Jupiter, Earth's cloud heights and Io's lava lake passed.

### Refinement 111. Distinguish rain, water ice and other frost

* A distance regression expected snow on RS 8514-1792-4-961-139 3.
  The cloud listener measured rain instead. The mixture freezes at
  191.32 K, boils at 244.62 K and has no liquid H₂O. The climate mean
  is 217.78 K. The revised flight checks the actual solvent and
  rain at the original site, keeps every ground, ascent, descent,
  landing and sound check, then verifies falling snow separately on
  Earth. The measured precipitation strengths were 0.124 and 0.359.
* That test exposed a different mistake. Land treated all oceans as
  water sources. A survey of the generated systems used for the lava
  checks found rocky worlds with nonwater liquids and no H₂O available
  for a snowpack. Use the mass of frozen H₂O per square metre plus the
  water in the liquid column. Retain ice crusts and mapped ice. Without
  a water supply, use the phase and temperature model of the local
  condensate for ground frost. Use the same test for walking, flake
  deposition, distant shading and the underlying material slots.
  This estimates a regional frost line. It omits long range transport
  of individual chemical species.
* Walked a new generated moon, RS 8514-489-8-8290643-206 5.1. The
  `solvent` test measured 0.000, 0.195 and 1.000 on the ground grid at
  631, 2,712 and 6,239 m. The corresponding image brightness was
  72, 122 and 179 at boot height, 77, 124 and 181 from 1.8 km.
  The high latitude lake was partly frozen at 196.93 K.
* Repeated the exact landing at 0°, 0° on RS 8514-489-6-129541-38 3.
  Before the change it had full water snow at 231.94 K. Afterward
  there was none. The rocks and lake were visible from orbit.
  The in game Ocean panel gave sulfur dioxide for the moon and
  99.99998% sulfur dioxide with a trace of hydrogen sulfide for the
  planet. Both gave a freezing point of 197.69 K.
  All 38 focused tests passed. The validator accepted the 18 shader
  configurations and all four planet variants after factoring out
  the shared material correction.

### Verification 112. Check where the hull touches a slope

* Retested the old distance scene after applying the inventory test
  from pass 111. The earlier snow on the ground was a false positive.
  At the original landing, the inventory had 0 kg/m² of water ice.
  The terrain and the step sampler now show bare rock. The atmosphere
  still supplies rain from the local mixture. Keep this as a negative
  control for the snow flight.
* On Enceladus at 34° N, 29° W the player stood 14.40 cm over the
  ground at the centre of the hull. The earlier intersection query
  could miss penetration on the uphill edge. Check the closest ground
  triangle with the same box as the movement solver. The uphill edge
  touched 14.35 cm above the centre sample, with a signed separation
  of 0.6 mm. The triangle and rendered ground differed by 1.1 mm.
  The walking test now requires ground contact, less than 5 mm of gap
  or penetration, and agreement at the edge and centre. A synthetic
  slope test also covers lifting the player and sinking into the slope.

### Verification 113. Check the snowpack and the exposed bed separately

* Sampled 20 high latitude landings on five generated planets at
  1280 × 720. Selected RS 8514-928-8-13173822-223 3, at 67° N, 28° E.
  Its atmospheric mean is 265.13 K, the local ocean is 99.2% H₂O by
  solvent mass and the terrain here is 2,638 m high. The star tints
  the white snow. Check its blue to red ratio throughout the image
  and validate the actual material when landing.
* In a single 1600 × 900 run, the liquid rain site from pass 111
  showed brown rock from 15 m to 6 km. No snow impressions, meshes or
  sounds. The rain strength reached 0.124. On the second planet all
  seven heights, the three clear views and the rapid climb and descent
  retained the snow. The grid read 1.000. Six impressions, six sounds.
  The overflight with weather enabled did not itself have falling snow.
  Snowfall reached 0.359 in the separate cloud test back on Earth.
  The temperate lowland and surface markings on Ganymede both survived.
  Run `bash .optimize/bench/snow_distance.sh`.
* Revisited the coastline from the player's recording with the live
  lava material check. The game calculated 341.73 K and a heat flux of
  0.061561 W/m² on A3. At 15:18:18 UTC on 23 December and again six
  hours later, all 441,757 samples at each time were solid rock.
  The tide moved from +9.986 to −13.589 m. This checks the rock
  beneath the sea. The separate shore tests check where water covers it.
  The `worlds` lava flight now repeats both views after a hot system.

### Release verification 114. Build, automated tests and package

* The locked release build finished at 22:49 UTC. The executable has
  SHA256 `9c5103d10f783c1564642a4fd2156c477457fe98b71b07892182a336d141ccef`.
  Checked the isolated archive under the temporary profile. It held
  2,308 entries including 126 shaders and 1,957 mod files. Checked
  the whole manifest and matched the unpacked executable, licence and
  assets to their sources by SHA256. Nothing uploaded or published.
* `cargo test --release --locked -p se_core -p se_engine -p skate-sim --lib --bins --no-fail-fast`
  passed 2,355 tests across the four targets. 202 opt in tests were
  skipped by this command. The compiler repeated the existing two
  deprecations, unnecessary `mut` and unused `clearance` warnings.
* Ran the installed data tests separately. The climate inventory paired
  the game with 290 catalog objects and 7,887 generated objects.
  No global melt on 91 catalog and 6,696 generated bodies under 350 K.
  On the full set, 81 catalog and 21 generated bodies could sustain
  broad melt. Local heat qualified on 39 and 734 bodies, respectively,
  before checking the terrain at each site. Io has a map. The ocean
  search matched 21 wet and 3,124 dry arrivals. The old search would
  have classified 24 of them differently.

### Release verification 115. Travel and visible lava

* The shader validator accepted all 18 configurations. All five
  flights in `bash .optimize/bench/lava.sh` passed on the release.
  Each of the 11 catalog mask counts matched pass 108 exactly. On the
  generated trip the hot planet and vented moon showed 10,092 and
  385 molten pixels. The three cooler controls showed zero. A3 at
  31.334 km gave zero at high and low tide after visiting those bodies.
  The independent round trip from Earth retained the 507 Io pixels
  and gave zero on Earth before and after the visits. Ganymede, the
  red valley, Mars, Venus and the Moon all gave zero.
* Rechecked the normal shader in seven surface views. No bright cracks
  on the dry ridge or either former lowland. On the four active sites
  the average movement score was zero while paused. Resuming gave
  16.86, 13.90, 14.34 and 17.81 on Kepler-1415 b, TRAPPIST-1 d, the
  generated hot planet and the generated moon. The three close views
  kept for comparison matched the release frames pixel for pixel.

### Refinement 116. Two accidental landings during a terrain update

* The release distance test passed. The separate walk produced 30
  impressions and 26 sounds on the Earth visit. Four of those marks
  and two sounds occurred before the first movement command, all at
  the spawn point. An earlier launch at the same coordinates had none.
  The Enceladus slope itself passed with a 1.9 mm gap and 1.1 mm
  difference between the support triangle and the rendered terrain.
* Require zero footprints and sounds before the first position check
  on each of the seven visits in `snow.sh`. Replaying the log caught
  the first incorrect landing. Keep the separate jump and sprint counts.
* The collision sampler used to read whichever terrain tiles were
  current for a batch of 16 rows. Two consecutive rows could use
  different heights on the same patch. Try holding one set of the
  shared height grids and one impact revision through completion
  of a field. Keep impact seeding on untouched bedrock. A test swaps
  levels by 7.5 m and adds a drained crater during the build. That
  test and 126 related checks passed. Check the release in the game.

### Verification 117. Other systems on the same release

* `snow_distance`, `snow_mods`, `weather_audio`, `weather`,
  `flight_visuals` and `city_lights` passed in the game. Snow, rain on
  the sea and the return to silence in vacuum reached the sound device.
  The nearby flash scheduled thunder at 2.431 s for a 2.427 s trip.
* Io's lake stopped when time paused. The liquid and ejected drops
  moved after resuming. The two volcanic city views had 89,283 and
  85,780 lava pixels and zero street lights on the molten shoreline.
  The upper, lower and valley views of the former false lava all
  had zero lava pixels. This was the release from check 114.

### Refinement 118. Tile boundaries at a landing

* One snapshot per field fixed disagreement across batches of rows.
  It still left a 31.065 m difference between two columns at longitude
  zero on Earth when one terrain branch refined first. The player
  rose 1 m and landed at 4.045 m/s with no input.
* While the tiles load, sample the common level across the hull and
  the grid intervals supporting it. Hold the existing terrain and
  drainage grids by reference. A test on a 24 m detail change keeps
  a real 1 m step when both sides are ready. Four new game starts at
  79° S, 0° E in the development build had no stray marks, lift or
  footstep sounds.
* Checked a warm visit at 1600 × 900. A pending sandbox arrival put
  the camera on Earth during the initial Mars command, so this only
  measures a second landing on Earth. The earlier build
  lifted the player 1.975 m and recorded a landing at 6.065 m/s.
  The aligned field avoided the landing, but the displayed terrain
  still moved 20.77 m ahead of the collision field at one check.
  Verify both during loading as well as after the tiles settle.

### Refinement 119. Keep the drawn terrain and collision mesh together

* Confirmed the camera was over Mars with a separate screenshot.
  The second landing on Earth then had a maximum 35.33 m difference
  during loading. A final check alone measured 0.2 mm.
* Keep neighbouring tiles under the feet at the same level until both
  are ready. This runs after requesting all terrain refinements. The
  original parent stays visible without gaps, duplicate ocean patches
  or stalled child loads. Sample the same level for the first landing.
* A grid of 161 by 161 vertices can span just a few drawn tiles.
  Reuse a displayed height grid inside its exact tile. Off screen,
  still look for deeper data. There are tests for both axes, a cube
  face seam, full replacement of the selected branches, and an absent
  tile between two resident ones.
* Refresh the field when the support vertices underfoot move by more
  than 3 cm. Keep normal batching elsewhere. At 1600 × 900 on the
  Mars return, 25 checks found at most 7 mm of difference between
  support and terrain. A second visit had at most 1.7 mm. Four more
  cold starts each passed three checks, with no extra footstep sounds,
  marks, lifts, falls or corrections for being buried. The largest
  absolute contact gap in those six runs was 3.3 mm.

### Refinement 120. Catch the single frame after movement

* `sbx where` runs during the player tick. The terrain chooses the
  patches to draw afterwards. Check the actual view by recording
  `ocean state` every frame at this dry site. The listener height
  plus the current tide minus the displayed bed gives standing eye
  height. Both visits caught 13 single frame errors from 0.120 m
  to 17.168 m. The final frame was 1.249 m.
* Moved the local check to immediately after terrain selection.
  Carry the player, camera and props together before the frame is
  presented. Rebuild any ice on the new ground. No second physics
  tick. A test raised and lowered the terrain under a stationary
  player without imparting a velocity, then checked a real 2 m/s
  step. All 132 focused tests passed. Recheck both camera routes.

* Retested with the 315 consecutive `ocean state` commands on each
  flight and the regular 120 frame samples. The Mars return had 321
  readings between 1.225 and 1.281 m. The warm Earth landing had
  320 between 1.225 and 1.282 m. Both ended at 1.249 m. Neither
  produced an unwanted sound, step or ground recovery.
* The earlier ten point check passed during the Moon to Earth trip.
  The sprint had 51 alternating impressions and sounds. The two
  jumps had eight impressions and four landing or takeoff sounds.
  Check the camera during this third, separate return in `snow.sh`
  and cover all three game paths in the release.

### Verification 121. On foot between worlds

* The complete walking test in the development build added 350 view
  samples during the return from the Moon to Earth. Eye height stayed
  between 1.225 and 1.283 m above the ground. Ten simultaneous checks
  on the collision field had a maximum gap of 3.3 mm and a maximum
  difference from the terrain of 10.5 mm. All seven visits, the
  sprint and both jumps passed.
* Added `lava.sh boots` for the player's original concern. It uses
  the actual sandbox, not the free camera. Check the current body,
  location and walk state at every stop. To count the Vulkan material
  decision, exclude the crosshair, weapon and edges of the screen.
  A mask with insufficient classified terrain fails.
* In the development build the test sampled 154,340 pixels per visit.
  Earth, TRAPPIST-1 e, the old false lava location on TRAPPIST-1 d,
  generated moons 6.1 and 4.3 and the return to Earth had zero molten
  samples. Kepler-1415 b had 154,338. A local vent elsewhere on
  TRAPPIST-1 d had 154,340. The whole flight used one process.

### Verification 122. Check the same cold planet inside and outside a vent

* Repeated all eight landings in ordinary light with the atmosphere
  and clouds enabled. Confirmed each landing against the actual player
  position. The dry bank on TRAPPIST-1 d was in darkness. Its mask
  showed no melt. Use a lit slope as a second control on the same world.
* With the game clock paused, visited 27.828185° S, 167.118829° E
  and 28.120° S, 167.500° E on foot, in ordinary light and with
  `SE_LAVA_MASK`. Their angular separation of 0.4455° is about
  39 km on this 5,000 km radius body. The first is the centre
  of a 14.23 km vent. It gave 154,340 molten samples out of 154,340.
  The slope gave zero. Added the slope to the repeatable flight,
  bringing it to nine stops. Test the combined route on the release.

### Release verification 123. Player support, package and inventories

* The locked release build finished at 00:19 UTC on December 24.
  The SHA256 of the local executable is
  `934436735cbd11e13a15a3ee34aac365a44611022e7d15807e43aa125770dbf6`.
  The private package had 2,308 files. Its executable, licence and
  all 2,305 assets matched the working files by hash. It included
  126 shaders and 1,957 mod files. All 18 shader variants passed
  WESL and Naga validation.
* The four release suites passed 2,360 tests, with 202 normally
  ignored. The two extra installed data tests passed. Ocean search
  agreed with arrival on 21 ocean worlds and 3,124 dry bodies.
  The lava check examined 290 catalog and 7,887 generated bodies.
  No widespread lava appeared among the 91 catalog bodies and
  6,696 generated bodies below 350 K. A local heat source can
  support individual vents on cold exposed rock.
* Repeated both continuous camera routes with that executable at
  1600 × 900. The Mars return ranged from 1.225 to 1.278 m in
  321 views. The warm landing ranged from 1.225 to 1.282 m in 320.
  No extra landing or sound. Both ended 1.249 m above the ground.
  The 11 catalog surface counts matched release check 115 exactly.

### Release verification 124. Climate, moon positions and visible heat

* The six optional climate tests and five optional moon tests passed
  against the installed data. These cover the temperature display,
  atmospheric gases, cloud layers, ocean formation and the positions
  that feed the tide calculation.
* Checked the changes in both crates with Clippy, including tests.
  The correctness, suspicious code and performance groups gave no
  findings on added or changed lines. The default scan also reported
  style suggestions. The rest of the project has existing warnings.
* Repeated `worlds`, `travel`, `light` and `vents` on the release.
  The generated coast on A3 had zero molten samples at both tides,
  including after a visit to a hot system. All nine travel counts
  matched the previous trip. All 21 ordinary views, including the
  paused and moving frames, exactly matched verification 109. This
  includes the dark side, the lit lowland, the basin and the vents.

### Release verification 125. Same planet, different ground

* All six lava routes passed. The four material runs cover 36 stops,
  with Io and Kepler-1415 b each checked twice. The release returned
  to Earth after visits to two hot sites and two generated moons.
  All nine landings were in one process and started in walking mode.
* The centre of the lit slope 39 km from the vent on TRAPPIST-1 d
  gave zero molten pixels out of 154,340. The vent gave 154,340,
  the other dry bank gave zero. The heat budget for all the vents
  there was 0.003629% of the planet. The earlier calculation treated
  a climate activity of 0.26255 as 26% coverage.
* Kepler-1415 b gave 154,339 molten samples. Earth on departure and
  on return, TRAPPIST-1 e and both generated moons each gave zero.
  These are the areas of the test circle in a rendered view. They
  do not measure the global area of a lava field.

### Release verification 126. Rain, frost and the camera after travel

* `snow.sh` passed. The return to Earth kept the camera from
  1.225 to 1.283 m over the ground in 350 samples. The largest
  checked gap at the feet was 3.3 mm. The difference in terrain
  height between simulation and drawing reached 10.5 mm. The sprint
  gave 51 prints and 51 crunches. Dry rock on Mars and lunar dust
  left none. The Martian polar cap and Enceladus each gave six.
* `snow_distance.sh` passed on the same release. At the rain site
  the mixture had no water and froze at 191.32 K. The climate mean
  was 217.78 K. The surface stayed rocky to 6 km and left no snow
  marks or sounds. At the other site the mixture had 99.2% water
  and froze at 270.92 K. The mean was 265.13 K. Snow survived
  the climb and descent and gave six prints and six crunches.
  Earth showed fresh snowfall. The precipitation reading feeding the
  weather sound reached 0.359.

### Release verification 127. Ground contacts for mods

* The three `snow_mods.sh` flights passed with 24 captures. Crates,
  the drum and the chair left different marks. Checked the physics
  gun release, the weapon strike and the Viltrumite landing and crater.
* The board left wheel tracks and a gap at the ollie. Braking, shoes,
  the Sidewinder gear and its hull passed. The generated snowpack kept
  separate marks from a block and ball. On Mars, the same block left
  bare ground in daylight. This second visit confirms the dry control
  in the dark view from verification 126.

### Refinement 128. Check the measurements at a landing

* The first packaged `solvent` run stopped at an INFO line reporting
  a terrain error of −0.0005 m. The checker mistook the diagnostic
  word “error” for the log level ERROR. It now checks the level and
  looks for specific failures separately. It detected 18 failure
  examples and accepted four controls. Checked 3,223 real log lines.
* Check the actual terrain numbers at every stationary `solvent` and
  `snowline` stop. As in `snow.sh`, require ground contact, less
  than 1 cm of gap at the feet and less than 5 cm of terrain error.
  Two valid examples passed. Seven missing or bad samples failed.
* Reran all five checks on the intact packaged captures. All passed.
  The four `solvent` landings had a maximum contact gap of 1.9 mm
  and a maximum terrain difference of 13 mm. The fraction of the
  ground covered in powder was 0, 0.195 and 1 on the first world
  and 0 on the second. This required no changes to the game.

### Release verification 129. Travel from a dive to molten ground

* The private package ran outside the checkout. Five routes produced
  45 pictures. The Earth tide chart matched five simulated water
  levels to within 0.048 mm. The A3 telescope matched 88 sites.
  The Titan route, which starts at Earth, compared 9,920 samples
  with the GPU. Height RMS was 0.49 mm with a 3.23 mm peak. On
  `measure` the corresponding values over 11,296 samples were
  1.46 and 8.50 mm. The largest significant wave height was 24.83 m.
* Added `transfer` to the ocean suite after a separate trip in
  that package. Jump from a dive on Earth to Mars, then from a dive
  on Titan to Kepler-1415 b and back to Earth. The water sounds stopped
  at both dry landings and the right liquid returned. The Earth dive
  reached 2.279 m and added 22,868 Pa. Titan reached 2.171 m and added
  1,853 Pa. Both rises agreed within 1% with the measured density
  times local gravity times depth. The player kept 100 health.
  Seven deliberately altered copies of the telemetry failed as intended.
* The package also passed `presets` with a simulated 2,048 MiB graphics
  budget. The wave grids switched to 256 × 256 and all eight views
  passed. This still used the RTX 5080.

### Release verification 130. Normal startup outside the checkout

* Launched the new executable beside its own assets from the unpacked
  directory. Used temporary player profiles for all five windows.
  Fresh settings, recovery with a backup, restarting after recovery,
  manual safe graphics mode and the older crash log case all passed.
  Each reached the first view once and closed normally.
* The ocean runner now has 105 different scenarios including
  `transfer`. Run the four timing scenarios with a visible window
  and a clear machine. The other 101 can use hidden captures.

### Release verification 131. Temperature, travel and shoreline

* A fresh `solvent` flight passed all four landings. On TRAPPIST-1 d
  the Ocean tab uses the local liquid at sea level. Its water fraction
  was 0.987. The measured column under the sea ice was 82.4 m.
  On the snowy slope the gap at the player's feet was 0.4 mm and
  terrain error was 3.7 mm. The blue to red ratio over snow stayed
  between 0.637 and 0.647 from 6 km down to standing height.
* The generated world in `survey` had 4.889 m/s² gravity. At 34.331° S
  and 57.197° E the liquid read 217.97 K with a water fraction of
  0.000. Significant wave height was 4.346 m. `glitter` passed the
  144 frame flight. The bright rim measured 0.01 colour levels.
* `phases` and `nightsea` passed. The mean red, green and blue
  levels over the lower half of the night view were 0.0, 1.0 and 2.8.
  At dusk they were 5.7, 4.1 and 2.4.
* At the fixed A3 viewpoint the tide read +9.9863 m at 15:18:18 UTC
  and −13.5885 m six hours later. The release matched 38 projected
  sites and 1,520 samples in the continuous zoom. The 12 telescope
  images matched the package byte for byte. The live player dived
  1.85 m over the land bridge and landed safely on the exposed bed.
* The repeat of `transfer` gave pressure increases of 22,867 Pa
  and 1,856 Pa with 100 health. The recorded stereo water mix had
  zero signal during the second before each of the four dry views,
  including the molten surface. In the two listening excerpts the
  crossing comes three seconds in. Each keeps the game's gain with
  a 16 ms fade at the ends.

### Release verification 132. Follow the coastline between the surveyed points

* In the six hour A3 replay, the eight surveyed positions changed
  sides of the waterline 26 times. The normal view passed the
  ordering check for all 360 frames. In the separate diagnostic
  flight the water mask agreed with 2,878 of 2,880 comparisons
  with the close bed survey. Both differences occurred at the edge.
  The largest vertical difference was 0.0324 m at the inlet.
* Added a second check for gaps between these stations. At 1920 × 960
  it follows 28,800 fixed image locations. For each location compare
  the highest level classified as dry with the lowest classified as
  wet. Use the frame's tidal tensor and a fit to the directions of
  the eight sites. The fit estimates only the variation of the local
  tide across the image. The eight ground measurements remain the
  independent check of absolute elevation. A change in colour over
  transparent sand can occur later than the first wetting.
* Rechecked both runs with the new test. Each covered 10,368,000
  samples. The greatest reversal was 0.0233 m in the mask and
  0.0776 m in the normal view. As negative controls, changing a
  single sample in memory at pixel (1156, 140) caused the tests
  to reject reversals of 0.5061 m and 0.3497 m respectively.
  None of the game images were changed.
* The 360 tide frames have the same clock and water levels as
  the comparison recording. The mean absolute colour difference
  at 640 × 320 was 0.105 on a scale of 0 to 255.
* Repeated the A3 landing and the flight through the waterline.
  The largest patch of exposed sediment at the camera occupied
  0.0001% of the view. At the same tide the bank brightened from
  126.12 to 129.96 after 88 minutes and returned to 126.12 on rewind.
  The wading test on Earth compared 16,928 samples with the rendered
  field. Height error was 0.12 mm RMS and 1.76 mm peak. In the
  separate wave test up to 24.83 m significant height the values
  were 1.44 mm RMS and 8.50 mm peak.

### Release verification 133. Gameplay and the final recording

* The locked release build preserved the tested executable. Its SHA256 is
  `934436735cbd11e13a15a3ee34aac365a44611022e7d15807e43aa125770dbf6`.
  The 60 visual and gameplay routes through `storms` passed. This group
  produced 342 stills, 5,002 motion frames and 2,255 logged samples.
* One flight visited six different liquid inventories. The selected
  seas ranged from 71.12 K to 408.99 K. Under about 964 bar the
  liquid at Wolf 1453 5 stayed mobile. EGGR 290 2 had a closed
  ice cover at 175.71 K and zero significant wave height.
  On Earth the crate and sealed drum floated. The block was sinking
  at 1.89 m/s at 24.31 m depth at the last sample. The Skate 3,
  Viltrumite and Sidewinder checks passed.
* The 15 chapter recording uses 3,366 actual game frames at 1920 × 960
  and 30 fps, with 5,385,600 stereo samples at 48 kHz. Verified the
  full decode, chapter boundaries and audio duration. All 15 raw
  sequences had motion between successive frames. A brightness
  change around frame 95 in `plummet` repeated with lightning enabled.
  At the same spot in the repeat with lightning off the flash was gone.
* In the six second dives, the share of signal power above 2 kHz
  dropped from 4.75% to 0.08% on Earth and from 15.63% to 0.13%
  on Titan. Compared the intervals 0.25 to 2.50 s and 3.75 to 5.75 s
  with 50 ms Hann windows. These measure the game's water mix.

### Release verification 134. Final timings and handoff

* Stopped the full batch at the player's request to wrap up. All 60
  completed gameplay routes passed. The three separate timing routes
  also passed, for 63 of 105 on this build. The combined run returned
  356 stills, 5,002 captured frames and 2,403 logged samples.
* At 3440 × 1440 on the RTX 5080, the paused clock produced 13.18 ms
  at sea and 13.61 ms underwater. With time running, the five water
  views averaged 14.12 ms per frame over 2,786 frames (71 fps).
  The reef had the highest 99th percentile in this group at 19.96 ms.
  The three flybys averaged 25.78 ms over 1,377 frames (39 fps).
  Following the wake averaged 31.18 ms at the coast and 29.68 ms at
  high speed. The side view averaged 15.46 ms. The coast had the
  highest 99th percentile at 48.87 ms. Other Cargo processes were
  open during the runs. Repeat on an idle machine before attributing
  the slowdown. Profile the forward view and terrain streaming first.
* Open `Documents/Work/Sandbox Engine/Oceans/Oceans.html` locally.
  Keep Views, Dives, the CSV files, videos and sound next to the page.
  Checked 14 comparisons, 34 material measurements, all eight tide
  markers, chapter playback, both dive clips and both desktop and
  phone layouts. The movie is 30 fps. No 60 fps movie was made.
* The tide is an equilibrium approximation and breaking is local.
  The long stability run remains open. The public release is unchanged.
* Verified removal of all 19 private test folders. The playable build,
  original recordings, player files, shared tools and release archive
  remain in place. The report and its media are outside the checkout.

The initial local pass covered 63 of the 105 routes. These 42 still needed a release run then.
To finish the full set later, use a new folder in Git Bash with the
same release. Keep save and restore together. Run timing on an idle
machine.

```bash
bash .audit/tools/proof/oceans.sh "$TEMP/ocean-rest" \
  onshore crossing strike echo icefield eclipse lakes \
  presets sunset save restore rollers canyon ribbon \
  camera clap gun wood drift delta mineral \
  dunk bubbles bend incoming caps altitude climb \
  spindrift pole dateline face polarice polarwind forecast \
  shorttide longtide titaninfo worldinfo icebreak icerock
bash .audit/tools/proof/oceans.sh "$TEMP/ocean-endurance" endurance
```

## Research and design decisions

* [Tessendorf, Simulating Ocean Water](https://people.computing.clemson.edu/~jtessen/reports/papers_files/coursenotes2004.pdf),
  [Bruneton, Neyret and Holzschuch](https://doi.org/10.1111/j.1467-8659.2009.01618.x),
  [Crest at SIGGRAPH](https://advances.realtimerendering.com/s2019/) and
  [NVIDIA, Effective Water Simulation](https://developer.nvidia.com/gpugems/gpugems/part-i-natural-effects/chapter-1-effective-water-simulation-physical-models).
  Use separate bands for displacement, normals and unresolved slope variance. A periodic FFT
  gives many modes per tile but repeating tiles and CPU or GPU readback for the moving collision
  frame are poor fits here. Instead integrate a directional spectrum by stratified sampling.
  Evaluate those same modes on GPU grids at four scales and directly at CPU contact points.
* [MIT notes on interfacial phenomena](https://ocw.mit.edu/courses/18-357-interfacial-phenomena-fall-2010/04759cfc15c79928ca9f72a18b3864dd_MIT18_357F10_lec_all.pdf),
  [SWAN wave energy dissipation](https://swanmodel.sourceforge.io/online_doc/swantech/node16.html).
  Use finite depth gravity and capillary dispersion. Estimate shoaling by energy flux and
  limit the breaking height using the local depth. Dissipated energy drives foam and sound.
  Full ocean volume CFD would spend most of its cost away from the viewer. Surface waves and
  a bounded near field capture the important work for this scale.
* [Equilibrium tides](https://courses.seas.harvard.edu/climate/eli/Courses/EPS131/Sources/more/Tides/equilibrium-tides.pdf)
  and [NOAA tides](https://oceanservice.noaa.gov/education/tutorial_tides/lessons/ups_downs.html).
  Sum degree two gravitational potentials in rotating body coordinates. This predicts spring
  and neap cycles, not resonances of individual inlets. Derive transport from wind, spin and tides.
* [Anguelova and Webster on whitecap observations](https://doi.org/10.1029/2005JC003158).
  Account for the strong wind dependence of coverage while also requiring local compression
  or shoreline breaking. Treat a coverage model as an approximation with wide natural scatter.
* [Wave Particles](https://www.cemyuksel.com/research/waveparticles/),
  [Rare at SIGGRAPH](https://history.siggraph.org/wp-content/uploads/2022/09/2018-Talks-Ang_The-Technical-Art-of-Sea-of-Thieves.pdf)
  and [Guerrilla's water presentation](https://advances.realtimerendering.com/s2022/SIGGRAPH2022-Advances-Water-Malan.pdf).
  Carry moving disturbances in body space with a finite energy budget. Use collapsing crests,
  foam, displaced spray and light transmission. A fixed baked beach would fail on an unknown coast.
  Restrict detail to the current body. Keep the distant sea in the terrain pass.

* 07:07 UTC. Captured the 1.8.1 comparison at 3440 × 1440, High with volumetric clouds 2,
  no VSync, real frame time, paused world. The mean times in ms were 11.58 sea, 7.14 submerged,
  10.48 shore, 7.17 orbit and 8.05 dry ground. Visible issues included streaked wave slopes
  and a flat waterline. This was one run and has no statistical confidence interval.
