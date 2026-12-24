# Swimming, props and water contact

The player and props collide with the seabed. The camera, the terrain grid and the ocean
sampler all use the same body in its rotating frame. Physics runs in metres locally and the
walker converts to Source units at the boundary. Skate 3 has its own riding surface. Solid
ice has a separate collision surface that blocks movement from either side.

## Using the water

Walk into shallow water. WASD works on foot and in water. When the water reaches
about 1 m up the player's hull the controls change to swimming. They change back
around 0.83 m to keep a small wave from interrupting every stroke.

| Action | Control |
| --- | --- |
| Swim up and tread near the surface | Hold Space. Release it to drift with the water. |
| Dive | Hold Ctrl. Combine with W for a forward dive. |
| Steer a stroke up or down | Look up or down while swimming forward without Space or Ctrl. |
| Change pace | Shift for a stronger stroke, Alt for a relaxed pace. |
| Switch between the free camera and a swimmer | Tap V without Ctrl or Alt. This also works underwater. |
| Spawn a prop | Hold Q to open the sandbox menu. |
| Choose a weapon | Use the wheel or cycle a number slot, then left click. Slot 1 contains the crowbar, gravity gun and physics gun. Slots 2 through 4 select pistol, SMG and shotgun. |
| Move a prop with the physics gun | Hold left to carry, use the wheel for distance and E to turn. Right freezes the prop. R unfreezes it. |

Near the surface, treading aims to hold the eyes 13 cm above the water. Deeper down,
density and pressure affect whether you rise or sink when you let go. There is no new
health penalty or oxygen meter.

If you skip time while swimming in open water, the game follows the
change in tide. A long jump can drain a bay. The swimmer stops at the
first solid surface instead of falling through the air left behind.
The normal fall and dive rules still apply when playing in real time.

Thin frazil impedes swimming. At 59 percent ice, consolidated plates can carry a
person and a prop. They lose that strength below 54 percent. The same Voronoi cells
produce drifting plates in the shader and openings between two Rapier height
fields. A mesh joins the upper surface to the submerged base around openings.
A solid fraction of at least 93.5 percent closes the natural gaps in collision. An eye
clear of the water before the freeze can climb out. Divers can swim below the lid.
The collision grid samples the tide at its deepest eligible point and the openings at
75 cm spacing. Its reference height follows the planet's curvature below exposed sand.
A high tide can therefore freeze over a flat that was above mean sea. Only the water
level can flood a cell. The extra height of the ice above the water cannot extend the
sheet across dry land. The board keeps its own riding mesh. When a floe catches part
of the swimmer, clearance uses the whole footprint. A diver stays below it if the
seabed leaves room. The bed recovery routine ignores the lid.

The height above the liquid is 0.014 + 0.116 times the square of ice fraction,
in metres. The submerged fraction follows the estimated solid to liquid density
ratio with bounds of 0.84 and 0.94. The base lies one thickness below the top.
This uses [hydrostatic balance](https://agupubs.onlinelibrary.wiley.com/doi/full/10.1029/2007JC004284).
Floating methane and ethane ice assume enough entrained gas to float.
[Other mixtures may sink](https://www.sciencedirect.com/science/article/pii/S0019103512004824).
The renderer draws the side of the slab facing the camera and estimates light
loss from thickness and snow cover. Compare
[measurements of light through sea ice](https://agupubs.onlinelibrary.wiley.com/doi/10.1002/2015JC010914).

The grid updates after the pack drifts a fraction of a cell, the top changes
by 1.5 cm, the thickness changes by 2.4 cm or an opening changes the ice mask.
Thin ridges, slush and surface detail below the cell spacing are visual.

### Breaking the ice

A normal entry, exit or blast can break a plate. Skimming leaves it intact.
The opening uses energy transferred across the surface and an estimate of
the work needed to bend the slab, crush it and lift the debris. A thicker
slab costs more energy per square metre. The estimated fraction of salt
retained in ice is 16 percent of the parent liquid's salt concentration.
The [brine volume relation](https://www.cambridge.org/core/services/aop-cambridge-core/content/view/CACD408E7342AB87C879996D57B39246/S0022143000020244a.pdf/equations_for_determining_the_brine_volume_of_sea_ice_from_05_to_229c.pdf#page=2)
sets the input to [Timco and O'Brien's strength curve](https://www.sciencedirect.com/science/article/pii/0165232X9490006X/pdf).
They describe water ice. For a different solvent the model estimates
strength from composition, density and ice cover. The energy fractions,
strain, hole shape, size limits and marginal growth rule are game choices.

The model keeps eight openings with radii from 1.15 to 48 m. They travel
with the plate. The shared rim removes cells in both collision surfaces
and the intervening edges and admits water at the eye. The pressure pulse
and its surface derivative approach zero against consolidated material.
The broken area remains after the spray subsides. Cold water can close
it again over time using a [Stefan growth estimate](https://tc.copernicus.org/articles/16/4403/2022/tc-16-4403-2022.html).
Thawing, rewinding or unloading the ocean clears the openings. Fine cracks
and rubble are visual. The solver does not simulate independent tumbling
ice blocks.

## Physics

* The walker's tick is 0.015 seconds. In shallow water stride, jump power, resistance and
  effective weight follow the submerged portion of the legs. Swimming uses a force per
  stroke, the fluid velocity, drag proportional to squared relative speed, buoyancy
  and a balancing kick. Only the gas fraction of the body compresses with pressure.
  Near the surface, treading damps movement relative to the waves and lifts the eyes
  clear. Underwater movement still uses the player's hull and slide tests.
* A prop only builds buoyancy geometry on approaching the water. Each convex collider
  is clipped against a plane tangent to the water at its centre of mass. Signed tetrahedra
  measure volume and first moment. Spheres use the exact cap formula. The lift at the
  submerged centroid can turn a prop. Gravity, added mass, projected area, form drag,
  viscous drag and energy loss to waves affect how it settles. Open frames can admit
  water, so mass and material bound the amount excluded. A crate or a sealed drum
  can trap air. A held prop still makes waves but follows the gun. A frozen prop stays put.
  During fast entries the lowest point of the hull sets the wet part of the tick. A late
  entry keeps its airborne travel before drag acts. Lift is applied continuously through
  Rapier's gravity substeps, so a stationary float can really settle.
* This approximates a rolling wave by a plane across one prop. It treats a compound shape
  as the sum of its parts and cannot infer flooded compartments or leaks from a model.
  Material limits and swimmer thrust are engineering estimates.
* Shots trace successive wet and dry intervals up to the nearest solid. Bullets lose
  speed according to density, viscosity, mass, area and submerged path length. An underwater
  round cannot splash above the surface unless it reaches it with energy remaining.
  A submerged hit can still leave a [trail of bubbles](ocean-spray.md#bubbles-left-by-a-shot)
  and a short collapse sound. The hitscan approximation omits projectile
  spin, rifling and deflection.
* All reported events use body coordinates at contact, body relative velocities in m/s,
  mass in kg and a radius in metres. They share the ocean impulse queue. Entry, exit,
  paddle, wading, skimming, prop and weapon events come from actual physics ticks or hits.

## Arrival and immersion

A direct walk placement can reach a lake before the terrain tiles have
settled. The initial level follows the local tide when the water and
collision bed become available. The correction expires on player input.
Switching from the free camera with V keeps the original height, including
a real fall above the water. The entry state stays armed for an exit only
after the body clears the surface while moving outward. This prevents
a new splash cavity uncovering the feet of a falling player from
triggering several more impacts.

Each collision grid samples a single snapshot of the terrain tiles,
crater depths and drainage. On foot the tiles supporting the player
advance together as finer data arrives. A change over 3 cm in the
vertices near the feet refreshes the collision grid before display.
The old height above ground travels with the hull, props and camera.
This avoids a spurious fall or splash when the shape of the beach
first loads. Deeper beds and more distant edits can update in batches.

To check the transition, run `bash .optimize/bench/snow.sh`. Its return
to 79° S, 0° E crosses a tile boundary. `sbx where` measures the hull
against the supporting triangle. Over dry land the ocean listener
reports height above the local tide. Adding the tide and subtracting
the bed gives eye height over the ground the game is about to draw.

The routes `wood`, `drift`, `delta` and `mineral` compare the same three
props on Earth, Titan and two generated planets. The final four fractions
times the density should average about 69 kg/m³ for the crate and
160 kg/m³ for the sealed drum. The concrete block should be descending.
`bend` follows the current into the shallow part of the hydrocarbon
canyon. `dunk` starts high above Titan's lake and tests a single entry
followed by recovery.

## First person lighting

The hands and weapon share the ocean camera's depth and the liquid's optical properties.
Their skinned positions give the distance to each surface in metres before the weapon's
narrower field of view and special depth range are applied. Direct sunlight bends at the
surface, loses energy with depth and picks up caustics from the same map as the seabed.
Diffuse light varies with the colour of the sky, ice cover, absorption and scattering.
A separate return path attenuates the light reaching the eyes, accounting for the short
distance the camera's volume pass already covers. A self lit detail only loses light on
the return path.

The transition starts as the eyes submerge and reaches full strength 20 cm below the
water. At arm's length the shader assumes a flat surface at the listener's level.
It leaves the dry view unchanged even if the tip of the weapon dips into the water
first. This applies to the animated first person models. Missing model fallbacks
use the usual prop material. Controls, muzzle effects and HUD cues retain their usual
behaviour.

## Powered flight and vehicles

The local flight controllers use the moving height of the water above the loaded
seabed. If a trough or a falling tide exposes the bed, it takes the load. A continuous
ice sheet at 93.5 percent ice or higher uses the tide plus the height of the ice above
water. Flight and board controllers follow the wave level in partial ice. They do
not test individual openings like the walker's collision grid. Outside an active
ocean they use the original terrain queries.

* **Viltrumite.** A water landing ends in a hover. The soles follow the local waterline
  with a target clearance of 1.5 m. Small waves are smoothed over 0.18 seconds. A steep
  crest can lift the soles immediately. This tracking only starts after a water landing.
  The ordinary free hover still holds position. Solid ice supports walking. Hold Shift
  and tap W twice on land to start a super run. The hero can keep running on water at
  60 m/s or faster. A slow step into open water returns him to a hover.
* **Flying and impacts.** Tap Space to rise from land. Tap it in a hover or press X
  to drop. Hold Space to charge and release it to launch. Press W twice from a hover
  for fast flight. Hold Ctrl in fast flight for a dive and release early to pull up.
  A dive ends at the surface. The mod does not allow free swimming in powered flight.
  The sweep records the path of the soles before landing cancels the velocity.
  A fast slide gets a second sweep. Punches and thunderclaps apply pressure on contact.
  The model uses a mass of 95 kg and a flight radius of 0.34 m. The ocean handles live
  splash sound and spray. The mod retains its camera shake, boom and fallback effects.
* **Skate 3.** A vertical offset carries the board, rider, camera and sandbox contact
  with the moving surface. The board skims the water and sends wakes into it. The
  native simulation still uses its own fixed mesh at mean sea level for tricks and
  collisions. It does not tilt the board with every wave or sink it like a loose prop.
* **Sidewinder.** The lowest deployed leg or hull probe supplies the sweep, including
  rotation, ship mass and fuel. Spawning and leaving the seat check each leg against
  the ice, the current wave or the exposed bed. The spawn check turns the clearance
  box with the hull. A parked ship is a Rapier prop with buoyancy. A piloted
  ship retains its landing and damage rules. Landing needs the gear down, tilt at most
  20 degrees, no more than 0.5 m of spread between feet and speed at most 15 m/s.
  Rough water can prevent touchdown. Once landed, the highest contact lifts or lowers
  the craft while preserving its attitude. Pulse lasers stop at the wave. Only a shot
  makes a splash, using an estimated 1 percent of capacitor energy. E boards a nearby
  ship with empty hands. B disembarks. Outside stepping distance it abandons the ship.
* **Stock ships.** The sweep uses hull clearance, design mass and velocity relative to
  the rotating planet. A piloted ship that has landed on water follows the local level.
  The ship controller still owns landing, warp, time rate and the collision cheat.
  Warps, teleports and inactive ships make no trail.

A sweep splits at closest approach on the ellipsoid. This can catch a chord through
water even when both ends are in air. Each half uses up to eight intervals, then
refines crossings against the sampled surface. It can miss a short crest between
two probes. An airborne low pass transfers some momentum through the atmosphere.
Wake packets represent the swept mass along each part of the path. Their reach grows
with dynamic pressure and shrinks in thin air. This approximation does not solve
compressible air flow or add drag to the powered flight controllers.

## Reproduction

Use an isolated profile and `SE_SANDBOX=1` with the capture runner in the root AGENTS.md.
Set `SE_OCEAN_TRACE=1` for ocean logs. Start each run with a fresh scratch profile.
Use `timing frame 60; vclouds 2; photo 0; date 2026-03-21 11:00:00; select Earth; wait 250`.
The commands below use frame counts for `wait` and seconds for held input. `hero keys`
sends the indicated keys to the current controller even with Viltrumite disabled.
The heading for `sbx walk` is a compass bearing. For `sbx look`, yaw zero faces east,
positive yaw turns north and positive pitch looks up.

Read `sbx water` for swimming state, feet and eye depth, column, absolute pressure,
speed and vertical velocity. Positive depth means underwater. `ocean state` reports
eye **height**, with the opposite sign. A prop over water reports centre depth,
fraction submerged and speed. `sbx props` identifies the model. Log more than one
sample as a crest, a trough and a stationary surface can give different readings.

### Shore, dive and first person weapon

Use this route on Earth with the date above. Use `wait 530` after selection in place
of the initial 250 frames. Take captures on each `sbx water` line with a distinct
`shot` path in your own scratch folder.

```text
sbx walk -4.639676 55.479027 99; wait 1620; sbx look -8 -16; sbx water
wait 28; hero keys w 13; wait 170; sbx water
wait 190; sbx water
wait 194; sbx water
sbx look 36 1; wait 180; hero keys w+shift 23; sbx water
wait 351; sbx water
wait 655; sbx water
hero keys w+ctrl 2.5; wait 146; sbx look 0 -16; sbx water
wait 90; sbx look 198 15; hero keys space+w 4; wait 265; sbx water
wait 30; sbx look 198 3; hero keys w+shift 30; wait 655; sbx water
wait 515; sbx water
wait 505; sbx water
```

In an earlier game capture, feet at 0.687 m depth still gave a walking stride.
At 1.072 m the player swam. The dive put the eyes at 1.710 m depth and pressure
at 118,497 Pa. On surfacing the eyes were 0.134 m above the water. The walk back
ended dry. Exact values depend on tide, waves, input timing and terrain loading.

To isolate a model, add `sbx weapon N` during the initial wait. Scripts use a list
index rather than number slots. Indices 1 to 6 are crowbar, gravity gun, physics gun,
pistol, SMG and shotgun. Check `sbx arsenal` after the draw. Compare the same skin
in air, on the dive and after surfacing. Look for less red on the submerged gravity
gun in clear water, no new light in the dark and no colour change left on dry land.
Compare aiming down with aiming up through the surface.

Two 1680 × 840 captures of the route above provide a colour check for the gravity gun.
Sample the housing every two pixels from (1010, 660) through (1178, 804). Before the
lighting change, mean screenshot RGB was (125, 121, 106) at 1.710 m eye depth. With
the change, it was (68, 115, 96) at 1.674 m. The initial sand and resurfacing frames
agreed within one value per channel between runs. This comparison uses the displayed
image. Small changes in pose, sun and waves affect the sample.

### Props, shots and ice

Start in deep water with `sbx walk -5.62 49.38 100; wait 1575; ocean wind 2 210; sbx water`.
For another mapped control use `sbx walk 0 -150 90; wait 1600; sbx water`. Restore the
baseline between cases.

1. Try `hero keys ctrl 2; wait 145; sbx water`, then `hero keys space 3; wait 225; sbx water`.
   Check that pressure rises as the eyes go under.
2. Look nearly level. Run `sbx look 0 -6; sbx spawn wood_crate001a; wait 300; sbx water; sbx props`.
   Repeat for `oildrum001`, `trashbin01a`, `cinderblock01a` and `metalbucket01a` with
   their installed models. Lift and release with the physics gun. Check frozen props stay put.
3. Try `sbx look 0 -22; sbx weapon 4; wait 95; hero keys lmb 0.24; wait 15; ocean state`.
   Repeat underwater and with `sbx weapon 6`. Check for a surface response on entry
   and no underwater dust. Compare with `ocean impact 150 12; wait 12; ocean state`.
   This injects a test blast 12 m ahead. For a gameplay blast use the thunderclap.
4. Start with `ocean kelvin 271.4; wait 230; ocean state; sbx water` for partial ice.
   Freeze with `ocean kelvin 245; wait 220; sbx water; hero keys w 3; wait 185; sbx water`.
   Thaw and dive with `ocean kelvin 292; wait 225; hero keys ctrl 2; wait 142; sbx water`.
   Repeat the freeze under the lid with `ocean kelvin 245; wait 60; hero keys space 2; wait 163; sbx water`.
   The ice distance below the feet should now be negative. An earlier game run logged
   0.002 m while standing and −1.372 m beneath the ice. Restore with `ocean natural`.
5. For a dry control try `select Mars; sbx walk 0 30 90; wait 1300; sbx water`.
   Check walking, landing, crouching, weapons and prop behaviour.

The Rust test filter `ocean_` covers equilibrium with a Rapier rigid body, entry
90 percent through a tick, rotated hull cuts, spherical caps, board and bed separation,
drag, pressure and ice transitions. In particular, `ocean_frozen_tide` checks a
flooded flat beside dry land and a drained basin, and `ocean_diver` checks a floe
covering one shoulder while the swimmer's centre is still in a gap.

An isolated 15 second test in a flat 8 m column with installed prop geometry put the
33 kg cinderblock and 8 kg open bucket at rest on the bottom. The 20 kg trash bin,
30 kg wood crate and 30 kg oil drum stayed afloat. All three floats finished below
0.000002 m/s vertical speed in still water. The planet test adds currents and waves,
so use centre depth and immersion over several seconds to judge buoyancy.

## Flight and board checks

Use the same Earth setup. Skip the sandbox walk before Viltrumite flight. The samples
below illustrate earlier captures, not fixed thresholds for a later build.

1. Launch over open water with
   `surface -5.62 49.38 0.008 -9 180; wait 1400; mods on viltrumite; wait 280`.
   Run `hero aim 0 -18; hero dist 30; hero cruise 118 2.1; wait 135; ocean state; hero state`.
   Increase speed with `hero cruise 580 2.3; wait 90; hero state; ocean state`. The cruise
   height targets the centre, 1.1 m above the soles. The earlier run logged sole gaps
   of 0.982 m and 1.305 m. Try `hero cruise 580 150; wait 250; ocean state` to check
   that new wakes stop. Use `hero cruise off` to restore control.
2. For a steep dive use `surface -5.62 49.38 0.35 -6 180; wait 1400; mods on viltrumite; wait 300`.
   Run `hero aim 0 -78; hero dist 30; hero keys space 2; wait 127; hero keys ctrl 1.8; wait 40; hero state; ocean state`.
   Sample again after 5, 8, 18 and 65 more frames. Look for impact and expanding rings,
   then `Sea hover true`. From a low hover try `hero keys rmb 1.5; wait 140` for a
   thunderclap. In another pass after the dive use `ocean wind 16; wait 180; hero state`
   and then `ocean kelvin 245; wait 180; hero keys x 0.12; wait 140; hero state`.
   On continuous ice expect soles near zero clearance and `Sea hover false`.
3. From the deep water sandbox setup run
   `mods on skate3; wait 270; skate pad a 3; wait 120; skate state; ocean state`.
   Follow with `wait 85; skate flick ollie; wait 35; skate state; ocean state` and
   `wait 30; mods off; wait 160; sbx water`. Compare deck clearance and sea lift.
   A previous run logged 0.09 m clearance while riding and 0.62 m during an ollie.
4. From the same sandbox setup use
   `sbx look 0 -6; sw spawn; wait 850; sbx water; wait 23; sw board; wait 270; sw thrust 0 0.4 0 0.8; wait 155`.
   If no ship is parked yet allow more time for the installed assets to load.
   Check `sw aim -25; sw hardpoints; wait 100; sw fire 1; wait 80; ocean state`.
   Descend with `sw aim 0; sw thrust 0 -0.12 0 4; wait 340; sw state; ocean state; wait 25; sw feet`.
   An earlier run ended seated, landed at 0 m/s with the gear down. Confirm touchdown
   before `sw leave; wait 220; sbx water` to keep the parked prop.
5. Repeat the low pass over loaded dry ground and verify no liquid event. The Rust
   filter `ocean_` covers the plunge, a chord starting and ending in air, height falloff,
   an unloaded coast, a trough, hover clearance, beam reach and a deep bed.

## Research

* [Shallow Water Equations in Real Time, Abertay doctoral thesis](https://rke.abertay.ac.uk/ws/portalfiles/portal/65237873/Parna_ShallowWaterEquations_PhD_2020_Redacted.pdf#page=133)
  describes signed volume and centroid integration for immersed geometry.
* [Water interaction model for boats in video games](https://www.gamedeveloper.com/programming/water-interaction-model-for-boats-in-video-games)
  discusses the distinction between buoyant volume and an actual wetted surface.
* [Planimetric frontal area in the four swimming strokes](https://www.sciencedirect.com/science/article/pii/S0167945714001754)
  motivates a varying frontal area and quadratic drag for swimmers.
* [Water entry dynamics of spheres with heterogeneous wetting properties](https://journals.aps.org/prfluids/abstract/10.1103/PhysRevFluids.6.044003)
  documents how entry speed and surface conditions affect real cavities and splash.
  The game passes contact velocity, size, direction and mass to the ocean and does
  not infer microscopic wetting angles from model materials.
