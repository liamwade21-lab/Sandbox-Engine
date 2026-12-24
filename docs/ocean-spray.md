# Ocean spray

## A breaking wave

The CPU looks for local peaks in the downhill slope of the moving shelf.
It rejects dry faces, weak flows, unbroken waves and backwash moving away
from a crest. A quadratic fit across three faces lets the source move between
cells. Width is measured along the crest. Local depth, speed, slope, new
bubbles and old foam govern the amount of falling water. The closest and
most energetic fronts share a limit of 96 strips. The limit applies across
the entire view.

Gravity, drop height, ice cover and viscosity give each strip an initial
speed and a landing time. The GPU projects 12 by 8 connected quads for
the curling sheet and 96 smaller parcels for airborne spray near its lip
and foot. The underlying moving water, its pressure, return current and
wet edge still come from the shallow solver. The sheet does not add a
second volume to those cells or create a second collision surface.

The design draws on [Thürey et al. on breaking waves](https://cgl.ethz.ch/Downloads/Publications/Papers/2007/Thue07b/Thue07b.pdf).
Run the `rollers` route and inspect the crest, spill, lip, forward and
return shots. `ocean state` reports the visible front count, largest
vertical drop in metres and the local foam lifetime in seconds.

## Repeating a shot

The reference view is 24 metres above the sea on Earth. Use the same wind
settings for each run, let the terrain load and start the impact.

```text
date 2026-03-21 11:00:00
select Earth
surface -5.62 49.38 0.024 -26 190
wait 1220
timing frame 60
ocean impact 645 48
```

Take a shot after each of these successive waits.

| Wait in ticks | What to inspect |
| --- | --- |
| 6 | The first low skirt leaves the displaced rim. The cavity should be visible. |
| 14 | A few rising lobes lead, with thinner spray between them. |
| 31 | The sheet tears into clusters of drops as the centre rebounds. |
| 45 | The rising jet should stay connected to the water. |
| 51 | The jet breaks up and begins to fall. Mist drifts downwind. |
| 39 | The sheet is gone. Look for falling drops, small splashes and surface foam. |

An overhead view shows whether the launch directions follow the incoming
object. Test a shallow pass above the sea, a small projectile and a submerged
camera as well. The GPU timer is `ocean_spray`. Compare it with a quiet coast
on the same display and render scale.

## How it works

An impact uses the existing pulse's coupled lift, radius, age and propagation
speed. The shader places the foot of the outward spray just inside the advancing
rim. Individual fingers and their droplets share seeded directions. The centre
rises later, on the cavity's gravity time scale. Mist leaves a moving finger or
the central jet and follows the wind. Drops that return through the launch level
produce a smaller secondary splash.

The approximation integrates constant gravity with linear air drag analytically.
It uses the surface height at launch for returning drops. Camera depth hides
spray behind terrain or the moving water surface. The pass does not create new
collision events for individual visual droplets. Underwater bubbles rise more
slowly in viscous liquid.

A fast object can travel farther than the splash width between frames. When the
wave solver links two consecutive wake packets, spray spans that same length
back along the travel direction. The oldest end has had more time to rise and
spread. The shader estimates the Froude number by dividing travel speed by
`sqrt(gravity * wake width)`. Faster passes throw wider fans of spray.
A separate seeded variation on each side breaks up the two sheets. A new or
disconnected wake emits locally.

Each event receives 192 candidate particles. A nearby, high energy impact can
receive 30 further groups. The detail budget across all impacts is 96 groups.
Crests and wakes use only the base group. One draw processes the selected groups
without per-particle entities or a GPU readback.

The gravity and surface tension scaling follows the dimensionless groups used
in [Aristoff et al. on water entry](https://thales.mit.edu/bush/wp-content/uploads/2012/04/Aristoff-PoF.pdf).
The visual breakup into fingers and droplets draws on [crown splash experiments](https://public.websites.umich.edu/~rddeegan/PDF/CrownSplash.pdf).
These are visual models of the processes, with artist selected breakup rates
and particle scales.

## Spray after a high speed pass

The live surface keeps 48 pressure sources. A long skim fills those slots
quickly. If a linked packet leaves the pool before its spray has landed,
its launch point, seed, current drift and age survive. Those airborne
parcels use up to 96 free breaker slots, with a gradual fade near the
limit. New impacts and nearby shorelines have priority. A time jump
or a change of body clears that history. This is a bounded visual tail.
The older surface foam has its own advection and decay on the GPU.

Run the `ribbon` scenario and look back at the high speed pass. The
distance between the shoulders should grow more slowly with travel
distance on the faster approach. This follows the high Froude trend
reported by [Rabaud and Moisy](https://arxiv.org/abs/1304.2653).
The actual pressure packets use their own group travel and transport.
There is no fixed wake angle. With `SE_OCEAN_TRACE=1` the log reports
active, detached and total emitter counts. Each draw can use at most
208 emitters and 304 groups, in addition to the separate 24³ cells for
steam or suspended particles. Only the 16 submerged shot chords can use
the last 16 source slots. The other slots allow up to 48 wind torn
crests while a wake and a beach compete for the remaining 144.
Without the shot chords the limit is 192 sources and 288 groups.

## Wind above a breaking wave

The system separates visible drops, spray torn from the lip and a finer
suspended cloud. See [Veron, Ocean Spray](https://cpb-us-w2.wpmucdn.com/sites.udel.edu/dist/b/10612/files/2020/12/Veron-2015-spray-annurev.pdf)
for the physical regimes and [Troitskaya et al.](https://old.ipfran.ru/staff/img/Troitskaia/1/1-1/Nature_Sci-Rep_2016.pdf)
for the increase in fragmentation near gale force in the laboratory.
The game estimates aerodynamic stress on a capillary scale, with an
Ohnesorge correction for viscosity. The response is calibrated around
terrestrial water and continued to other solvents by similarity. It is
an appearance model. It does not predict measured aerosol emissions.

* Air density, gravity, surface tension, viscosity, ice and wind set how
  readily a crest sheds droplets. The same response drives the gust
  contribution to the sound. Turbulent swash and wakes also inject spray.
* A separate 192 m GPU field carries fine spray with the wind. The field
  stores an optical weight and its first two vertical moments, plus the
  upward velocity weighted the same way. This lets two plumes mix without
  pulling an almost empty cell towards zero elevation. Gravity, drag,
  turbulent dispersion and capture by the next crest remove the cloud.
  Settling uses a representative diameter with a finite Reynolds drag
  correction. The temperature law for gas viscosity is approximate.
* The view integrates a Gaussian vertical distribution to the first
  depth sample on the sea, terrain or prop. The calibrated scattering
  weight and forward lobe stand in for resolving a full drop size
  distribution. The integration stops outside the local volume. A
  submerged eye sees the water column instead.
* The `spindrift` route starts in 36 m/s winds and drops to 5.5 m/s.
  The optional GPU check reads the suspended moments as well as surface
  heights. Look for upwind launch, downwind dispersal, a clear underwater
  view on the wave crossing and a clear sky after the last drop settles.

## Bubbles left by a shot

A wet chord is the piece of a shot path inside one patch of liquid.
The weapons trace and the emitter use the same drag coefficients. A
submerged projectile releases a short gas trail where its speed can
sustain a cavity. The calculation includes hydrostatic head, liquid
vapour, surface tension and viscous losses. A separate air term accounts
for entry from the atmosphere. A solid, an exit or slowing below the
threshold ends that part of the trail. The stored start and end depths
let the particles rise and stop below the local surface. Travel along
the chord takes time even though target selection is by ray cast.

This is a reduced model of entrainment and collapse. See
[Brennen on cavitation](https://media.library.caltech.edu/CaltechBOOK%3A1995.001/chap1.htm)
and [Aristoff and Bush on entry cavities](https://thales.mit.edu/bush/wp-content/uploads/2012/09/aristoff-splash.pdf).
It does not track the gas interface or compute each bubble's pressure.
Use the `bubbles` route for three deep shots and `gun` for repeated
entries and exits.
