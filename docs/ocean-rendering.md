# Planetary water guide

## Try it in the game

Launch `target\release\spaceengine-rs.exe` after a locked release build.
Keep water visible in the normal rendering options. The world supplies
the liquid, weather, light and local time. There is no biome menu to set
up before landing. The existing Steam data is read in place.

In free flight, enter the water directly or use V near the surface to
switch to the walking camera. Walk through shoaling water with the
usual movement keys. In a deep column hold Ctrl to dive, Space to
rise and Shift to swim faster. Look along the direction of travel to
steer a swim. Stop moving near the surface to tread water. Swimmers
need to work harder to stay up in light liquids. A sufficiently deep
dive in them can continue down to the bottom. The sandbox has no new
oxygen or pressure damage rule. Use the usual spawn menu to compare a
crate, a drum and a solid block.

In free flight, select an ocean world. Press I and choose Ocean in its Wiki.
Fly close for local readings. Expand Liquid properties to inspect the
whole mixture, phase limits, optics, viscosity and surface pressure.
The percentages give the solvent mass before dissolved salts. Local
temperature refers to liquid at sea level. Over dry land the panel
says No sample for the water below you. A mountain there can carry
frost because the ground cools with elevation. Current direction
is the compass bearing the flow travels toward. A water column is the
distance from the bed to the surface. Diving adds the camera's depth
and pressure. The tide chart uses the current geographic location.
Choose 6, 24 or 72 hours and hover to read a point. Direct orbital edits
can invalidate future positions, so only the live tide is shown during
that kind of simulation.

For a reproducible visit from Git Bash at the repository root, choose
a fresh output directory on each run.

```bash
bash .audit/tools/proof/oceans.sh "$TEMP/ocean-visit" titan survey wade impact
bash .audit/tools/proof/oceans.sh "$TEMP/ocean-buoyancy" wood drift delta mineral
bash .audit/tools/proof/oceans.sh "$TEMP/ocean-travel" transfer
bash .audit/tools/proof/oceans.sh "$TEMP/ocean-timings" performance live flyby
```

The `transfer` trip starts in the Indian Ocean. Dive there and in the
hydrocarbons on Titan. Compare each rise in pressure with density times
gravity times the change in depth. Dry Mars and the molten ground on
Kepler-1415 b must both stop swimming and clear water sounds. The player
returns to Earth in the same process. This also checks ground contact,
the selected lava source and the liquid mixture after travel.

The runner expects the release executable, Git Bash and the local Python
interpreter described in AGENTS.md. The checks for whitecaps, coordinate
boundaries, coastal towns, the split waterline and the projected coast
need Pillow. For `glitter` also install NumPy. It measures the strongest
repeated feature in a low sun reflection on a generated coast, then
checks the moving view at normal speed. Run it at 1680 × 840 and
3440 × 1440 to compare the same patches of water.
Set `OCEAN_PYTHON` to select another interpreter or `PORT_BIN` for a
different executable with matching shaders. To record scripted scenes
without taking over the desktop, set `SE_CAPTURE_HIDDEN=1`. The window
stays invisible and the renderer keeps its requested size. A minimized
window may return an empty image. The proof runner rejects a screenshot
or sequence with the wrong size. Only use one game at a time.
It uses isolated settings, a fresh log for each launch and fresh capture
paths. Supply `all` for the complete set. Request `save restore` together,
in order. Long movie runs generate many PNG files. Keep the photos and
sound you want before removing the chosen output directory.

Use `eclipse` to see the same moon with and without the parent blocking
the star. The native sea on RS 8514-928-8-5906587-54 7b stays liquid.
The test heats it to 349 K, then cools it to 315 K and returns to the
local conditions for the dive. It also checks for glowing spray during
the eclipse. These two temperatures apply only to the test.

Use `solvent` for a valley, a frost line and high ground on a generated
moon with a nonwater sea. The second world has a different air pressure
and temperature but the same dominant solvent. The route checks frozen
material at boot height, the view from 1,800 m and the partly frozen lake.
Use `snowline` for the cold plateau, dry rock, walk and ocean ice on
TRAPPIST‑1 d. It measures the same ground at four heights from 6 km
down to 45 m and compares it with the snow on the walking surface.
Use `forecast shorttide longtide titaninfo worldinfo` for the Wiki and
`icebreak icewalk icefall` for impacts that break the ice. The `icerock`
route watches a crate bob inside an opening as the disturbed liquid
settles. Use `coast harbour` to check the Seychelles waterline, including
clear space for wading, and the lights and buildings on dry ground in
Manhattan by day and at night. The `shelf` test visits Lake Tahoe, the
Caspian and the Seychelles. It checks the mapped upland shore and the
deep side of the bay.

The `tidalplain` route revisits a very flat, strongly tidal planet in another galaxy.
It compares the visible coast from multiple distances with the local
column over eight sites. It also returns at low tide. Use the default
3440 × 1440 window for this test. `bayzoom` follows the neck of the
peninsula through the continuous zoom in both directions. The zoom
stays more than 8 km above the surface, so its ocean mix must be silent.
`baylanding` sets down at the moving shoreline. It checks swimming,
diving, the exposed ground and full health after a six hour clock jump. `tidaldock` spawns the
Sidewinder over this bank at high water and checks the starting height,
the draft and the gear clearance above the bed. `dome` takes the eye
through a wave at this site. It checks that no raw sediment appears
above the meniscus. `tidefilm` holds the
view fixed through six simulated hours. It checks that all eight sites
flood and drain in the order of their measured heights. `tidemask`
compares the red and blue coverage at every site in every frame with the
tide tensor and surveyed bed. `orbital` narrows the field of view to
keep the same sites in frame between 31 and 24,500 km. At a vertical
view the surface command still uses the specified heading. The `drying`
test comes back to the land bridge at matching water heights. It checks
the darkening of recently exposed sand after the ebb. See the
[beach moisture model](ocean-coast.md#a-beach-after-the-tide-falls).
For distance transitions use `cloudrange foamzoom surfzoom`. The first follows
the clouds over southeast Australia to 12,500 km and back. The other two
fly over a breaking wave in the Seychelles and approach a paused crest.
One records foam coverage and the other records the view in daylight.

For the rock under that same bay, run `bash .optimize/bench/lava.sh worlds`.
The diagnostic hides the water surface to check the bed at both tides.
For the ground under the player use `bash .optimize/bench/lava.sh boots`.
The route checks Earth before and after a hot planet, a cold plain,
three solid sites on TRAPPIST-1 d and two generated moons.
It checks the body and coordinates under the player's feet. It excludes the weapon and crosshair
when counting solid and molten pixels in the Vulkan view.

The test site is 16.483 N, 38.784 E on RS 0-6-88941-1144-1826-8-2231489-66 A3.
At 15:18:18 UTC on December 23, 2026 its local tide is almost 10 m
above the mean. Six hours later it is over 13 m below. This is a very
flat shore. A large change of the visible coastline with time here
is intentional. A second outline appearing during a zoom is a bug.

To check coordinate boundaries, request `pole polarwind polarice dateline face`.
These fly through the North Pole under natural wind, a forced gale and
partial ice, then cross the Pacific date line and the boundary between
two terrain faces. The North Pole routes temporarily raise the surface
temperature to expose open water or moving ice. They restore the cold
climate for the last view. Each flight records 192 consecutive frames.
The check compares changes in water detail near the crossing with the
surrounding motion, excluding a uniform change of exposure. It also
compares the heights, derivatives and whitecaps on both processors.
This catches visible jumps even if both computations agree.

The `endurance` run visits open sea, a storm, a reef, a dive and
moving ice four times in one process. It uses real time at 3440 × 1440,
logs 20 timing windows and prints memory and graphics allocations on
each return to the ice. It shares the 400 second timeout in `runport.sh`.
A slower GPU may need a lower `SIZE`. Keep size and settings constant
when comparing runs.

## What a surface query means

* `se_core/src/liquid.rs` and its submodules turn the catalog or generated
  inventory, climate and body parameters into a stable mixture. The
  terrain owns the base material. A nearby body gets a local state for
  weather, freezing, boiling, wind shelter, ice, waves, tides and currents.
  See [chemistry](ocean-liquid.md) and [weather](ocean-weather.md).
* `ocean::sample` takes a point in the drawn body's rotating frame, in
  metres. A positive depth places the point below the surface. Column
  height measures the space between bed and surface. The game can also
  read the normal, pressure, fluid velocity, aeration and liquid properties.
  Missing terrain, dry ground and drained basins can return no sample.
  A logged positive `ocean state` eye height means air. The sandbox
  `sbx water` eye depth uses the opposite sign.
* The CPU evaluates the long and middle waves directly. The large wave
  band has 128 directional modes from 970 m down to 15 m. Three shorter
  bands have 32 modes each, with boundaries at 1.9 m, 23.5 cm and 2.8 cm.
  The longest two bands move geometry and gameplay. Shorter waves
  perturb the normal and unresolved slope variance. This avoids kicking
  a heavy object to follow every centimetre ripple. Group speed, shoaling,
  breaking and propagation change with the local environment.
  See [wind fetch](ocean-fetch.md) and [currents](ocean-currents.md).
* The long waves share a second harmonic. The squared complex sum in
  `spectrum/bound.rs` follows the narrow band approximation described by
  [Fedele](https://www.fedele.gatech.edu/REC2008_FEDELEfinal.pdf).
  Taper the component weights by log wavenumber, directional alignment
  and steepness. This is a compact approximation for sea states with
  multiple peaks. Each component keeps the part of its own Stokes
  correction left outside the shared group. The point query evaluates
  the analytic slope and vertical speed. The same weights feed the
  GPU displacement, aerial glints and incident boundary of the surf
  solver. This avoids evaluating every wave pair at every sample. It
  omits a full difference frequency interaction kernel and feedback
  on the free wave amplitudes. Hs remains the significant height of
  the free wave spectrum.
* Tides use a sum of rotating quadrupole potentials. They move the water
  surface and the coast. This models the direct equilibrium response,
  without predicting real port schedules, inlet resonance or a time
  varying global ocean circulation. The [near shore solver](ocean-coast.md)
  supplies local runup, backwash, breaking fronts and wetting.
* Land use depends on the highest routine tide. A bank of 96 equilibrium
  solutions at fixed dates is shared by roads, lots, traffic, trees and
  the queries for light and echoes. It is evaluated for the region being
  visited. The minimum height is the greater of 2 m above the mean and
  45 cm above this tide. A storm can still flood a street. A tide does
  not move the town. On mapped worlds the land must also pass the map
  tests. The authored water layer still locates lakes above the shelf.
  Those high lake markings do not supply a second physical water level.
  The ocean simulation uses the body datum plus tides. Only the uphill
  side of the tidal shelf returns to the lake mask. Submerged channels
  stay wet all the way into deep water.
* Disturbances in broken ice can set up three damped standing modes in
  a pool. They move the liquid and objects floating in it. Their height
  and slope drop to zero at the rim. Underneath, sunlight enters through
  both faces of the opening. The beam uses a circular approximation and
  the surface keeps the jagged edge. See [ice and impacts](ocean-contacts.md).
* Global position and history live in body space. Astronomical positions,
  axes and the time used for phase reduction are double precision until
  the camera frame is known. Changing the render origin never resets the
  wave clock. A time jump, teleport or world change can clear transient
  spray and wash. There is no global fluid volume or cross planet memory
  of individual splashes.

## Rendering

The render world binds a common `OceanFrame` and a layered half float
atlas. Vertex displacement, seabed light and the local water fragment use
`ocean_sampling.wesl`. The compute passes and the CPU contacts share the
spectrum and the pressure shapes. A moving local atlas can sample the
same modes at new positions without wrapping a baked water tile.

| Layers | Contents |
| --- | --- |
| 0 to 3 | Wave grids with spans of 1728, 216, 27 and 3.375 m |
| 4, 16, 8, 5 | Pressure windows from near to far, spanning 11.5, 84, 216 and 1280 m |
| 6 | Shallow water, coverage, wetness, rotated flow and slope |
| 7 | Transported foam, turbulence and surface velocity across 192 m |
| 9 and 10 | Drifting ice structure |
| 11 | Refracted light at four receiver depths across 24 m |
| 12 | Coarser slopes over 11264 m and 912 m for flight |
| 13 and 14 | Directional strain and orbital motion |
| 15 | Shelter from low sunlight and transmission through crests |
| 17 | Breaking crests in the two extended wave windows |
| 18 | Windborne fine drops, height distribution and vertical motion |

At 512² the 19 RGBA16F layers occupy 38 MiB. Other textures and buffers,
such as the prewater image, particle parameters, foam scratch and light
bins, are additional. `SE_OCEAN_GRID` accepts 256, 384, 512, 768 or 1024.
The automatic selection is 256 below a 3072 MiB GPU budget and 512
otherwise. Increase it only after checking both performance and
`measure` on the target hardware.

At a surf front the simulator keeps water volume and momentum on its
metre grid. A cubic B spline between the cell averages lets the camera,
boats and surface cross each cell smoothly. The filter is positive, so a
sharp wet edge cannot give a foam fraction above one or below zero.
In an active wake or breaker the water can use shared meshes with 64,
128 or 256 cells along a terrain patch. The finer vertices project onto
the sphere and follow the same bed triangles as contact queries. They
merge into the next coarser grid as the player pulls away. Quiet water
uses the original grid. `breaker` also checks for an artificial sawtooth
edge on the crest in a fixed view.

Height and slope come from the same local cubic interpolant on the long
bands and pressure grids. The wave windows, contact pool, shore, spray
and light bins are bounded. Local detail fades between 980 and 3700 m of
eye height. The coarser aerial field fades between 6.35 and 16 km.
From orbit the ocean shares terrain coverage, illumination, an optical
material and integrated slope statistics. No transfer of the rendered
surface to the CPU is needed for ordinary play.

The tide remains in a magnified view from space. The camera's active
body has its own gravitational field. Up to eight other oceans share a
small table of tide coefficients, selected by apparent size. The visible
contribution reduces between radii of 24 and 3 screen pixels. On ocean
bodies, zooming in from orbit requests extra terrain samples within
the view, starting at 16 km and reaching full strength at 80 km.
The same change in distance drives the terrain morph. Cloud layers keep
their previous detail.

The transparent pass reads a copy of the opaque HDR scene with linear
depth before drawing the water. Nearby reflections trace the visible
bank, hulls and props. Off screen or occluded objects are missing from
that copy. A missed ray falls back to atmospheric sky radiance and cloud
light. Refraction, absorption, scattering, a Fresnel term and directional
sun glint depend on the liquid. Underneath, the renderer handles total
internal reflection, transmitted sky, the ice keel, caustics and volume
attenuation. A small optical aperture at the eye softens partial immersion.
With half the lens underwater, refraction is limited to the dry part
of the scene copy. The wet half still needs its volume lighting.
The held item and the listener also use the local eye depth for immersion.

The caustic pass refracts sunlight, accumulates rays at 0.85, 2.1, 4.8
and 11 m and filters their density. The floor and the underwater light
integral sample these channels. Reflections and transmitted light are
real time approximations. A single valued wave surface cannot turn over
on itself. Throwing sheets, spray and returning drops supply the part of
a breaker or a cavity that rises in front of that surface.

See [contacts](ocean-contacts.md), [spray](ocean-spray.md) and
[sound](ocean-audio.md) for physical and audio consumers.


### Short wave and reflection filtering

Short slopes and crest strain come from the same 64 spherical modes
as the two short compute grids. For a point two metres above a swell,
one of those windows can lie completely outside the view. Sum the
visible terms directly out to 250 m. Measure phase change along each
screen axis and roll off the mode between 0.88 and 3.42 radians per
pixel. A glancing look can still resolve waves that move across the
view. The missing mean square slope goes to the directional reflection
lobe. The height calculation for the mesh and the player stays the same.

A sampled short wave stands for a narrow set of directions. Integrate
its projected footprint along the wave and partly along its crest.
Bend the short crests with two scales of noise carried by the current.
The sample positions are in body metres and both periods divide the
origin wrap. Keep the shorter waves from accumulating too much phase.
Filter the last visible facets at the horizon using the unresolved
slope spread. A binary cutoff there gave long dark strips above the
reflection of the sun.

The sky in that reflection uses the same light sources as the
atmosphere, including additional stars, planet light and airglow.
Each additional source tests its own eclipse and ring shadow.

A flat interface uses the two Fresnel powers averaged over unpolarised
light. At glancing angles we see more of the facets that tilt towards
us. `visible_return` approximates an integral over a Gaussian slope
distribution weighted by the projected visible area. The approximation
changes the incidence cosine before evaluating Fresnel. This is a
single bounce sky term. Screen rays still determine whether a nearby
bank or hull blocks the sky. See [Bruneton, Neyret and Holzschuh on
wave filtering](https://doi.org/10.1111/j.1467-8659.2009.01618.x),
[Heitz on visible normals](https://jcgt.org/published/0003/02/03/) and
[dielectric reflection in PBRT](https://pbr-book.org/4ed/Reflection_Models/Specular_Reflection_and_Transmission).

The fit used 32 point Legendre integration along the view and 10 point
Hermite integration across it. It sampled seven indices from 1.16 to
1.94, slopes from 0.012 to 0.496 RMS, incidence cosines near 0 through
1 and three wind directions. A separate jittered set gave 0.24
percentage points mean absolute error. The independent game check
integrates a 40 by 12 midpoint grid using symmetry across the view.
At the current liquid index it compares eight viewing angles and
four roughnesses on the GPU. Limits for the 32 probes are 1.2
percentage points RMS and 4 points peak. This measures agreement with
the mathematical model. No observations of a real sea enter that test.

## Reproducing a view

The built in `--run` script accepts these commands. Separate commands
with a semicolon. Omit the brackets around optional values.

| Command | Effect |
| --- | --- |
| `ocean state` | Log a sample and the selected world's seed, fluid, tide, wind, spectrum, current, contact and shoreline state. |
| `ocean discover [count]` | Survey up to 512 nearby generated star systems for bodies with oceans. This uses the same completed generator as the browser. |
| `ocean seek here [metres pitch heading]` | Stay at the same latitude and longitude. Height is above the local tide. Negative values go underwater. |
| `ocean seek sun`, `opposite` | Move to the sunlit or dark hemisphere for a survey. |
| `ocean seek sea`, `shore` | Search loaded terrain for a deep column or shoreline. Repeat after the terrain refines to follow a small lake. |
| `ocean transect [heading radius]` | Query the sea, current, ground and solver coverage every metre along a section. |
| `ocean glide frames forward height pitch [turn right]` | Travel along a great circle in free flight. Distances are metres, angles degrees. Height and pitch are the final values. |
| `ocean glide off` | Cancel a path early. |
| `ocean wind speed [heading]` | Override local wind in m/s, initially towards a heading clockwise from north. Wind follows the flight by parallel transport until a jump or a new setting. Incoming swell still uses offshore weather. |
| `ocean rain fraction`, `ocean kelvin K` | Control local rain intensity or surface temperature. These affect the water simulation. The rain visibility switch still applies. |
| `ocean impact speed [distance]` | Inject a controlled test impact ahead of the camera. For live events see `clap`, `plummet`, `gun`, `dunk` and `rebound`. |
| `ocean natural` | Clear wind, temperature, rain and scripted motion overrides. |
| `ocean sequence count stride new_folder` | Capture numbered PNGs using the engine screenshot path. Up to 3600 samples per sequence. Allow enough frames for asynchronous saves to finish. |

Use `phases` with the ocean test runner to compare Earth, Titan, TRAPPIST-1 d
and 2MASSW J1338261+414034 4.3. The readings include the body's mean temperature,
the local surface temperature, freezing and boiling points, ice cover, wave
height and the water column. This route leaves the info panel visible.

For a five second, 30 fps clip set `timing frame 60` before the test.
Start a sequence with `ocean sequence 150 2 NEW_FOLDER` and allow at
least 300 simulation frames plus time for saving. Avoid a `shot` command
on those same frames. Bevy only saves one shot of a given view per frame.
This is a way to inspect motion and sound. Use the normal clock, no
image sequence and no background build for real performance measurements.

For the A3 shoreline run `tidalplain bayzoom orbital tidefilm tidemask`
as a group. The first three tests check visible water against the bed
at known points. The two tide sequences cover the same six hours.
They also check the order in which 28,800 locations flood and drain
at 1920 × 960. This uses NumPy and Pillow. On a normal image, sand
can show through shallow water. The check compares each location
with its own appearance at high and low tide. The diagnostic run
tests the actual water mask separately.

### Diagnostics for a scripted process

* `SE_OCEAN_TRACE=1` records periodic state, real contacts, spray budgets
  and submerged shots. A sequence logs the Julian date, tide tensor,
  mesh detail and other readings at the time of each screenshot. `SE_OCEAN_AUDIO_TRACE=1` adds the listener mix.
* `SE_OCEAN_VERIFY=12` compares 32 wave samples, airborne columns
  and 32 reflection probes with Rust every twelfth frame using an
  asynchronous readback. Check final pixels, spray sheets and ice
  separately in the screenshot and sequence tests.
* `SE_OCEAN_MASK=1` shows ground coverage. Red is dry, blue is wet.
  Water faces are hidden for this test. Use it from above the sea.
* `SE_OCEAN_CAPS=1` is a diagnostic view of the rendered foam. Red,
  green and blue channels light at fractions of 0.082, 0.20 and 0.46.
  `caps` uses the green channel. An overhead view samples inside 60 m
  and outside 117 m separately. Do not enable this for normal play.
* `SE_OCEAN_WAV` writes the ocean mixer on the audio clock.
  `SE_OCEAN_FRAME_WAV` writes the sequence mix on the game clock.
  Use fresh absolute paths. Both capture the ocean bus. For the other
  game sounds and live filters, listen in the game. See
  [the audio guide](ocean-audio.md) for the mix and test cases.

For test history, decisions, limitations and measurements see
[the development log](ocean-development.md).
