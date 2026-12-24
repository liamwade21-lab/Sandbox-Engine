# Ocean precipitation

The weather simulation decides where clouds and precipitation occur.
The [liquid model](ocean-liquid.md) supplies the ocean mixture, surface
pressure, freezing point and pressure-dependent bubble point. The cloud
pass uses these properties to decide what reaches the ground. A wet ocean
alone does not create rain.

## Near the spin axis

The east and north components in a weather sample refer to the
geographic compass. At a pole the local wind needs to remain a
continuous vector as the compass turns around. Within the same 5% of
a body radius used to limit angular advection, the model reduces the
velocity of the latitude belts toward zero and carries the eddies
across the axis in a local tangent plane. The daily precipitation
and fog factors lose their dependence on longitude there. These are
changes to the common weather field, so both clouds and the local and
distant swell sources use the same weather. Spin, seasonal heating
and distant storms stay active.

## Phase and movement

* Worlds without an ocean mixture retain the existing weather parameters.
  For water dominated seas the condensate freezes at 273.15 K because
  dissolved salts stay in the ocean. The adjustment fades between 95%
  and 99.9% water. Other mixtures use the computed liquidus.
* The same reference climate drives water, cloud temperature and ground snow.
  Seasonal changes and elevation adjust the local air temperature.
  A runtime body temperature override replaces the baseline. The ocean
  probe's local temperature override is separate. It would be misleading
  to move a whole planet's cloud freezing level with the observer.
* Nonwater climates scale the existing seasonal temperature variation by
  the baseline temperature, solvent fraction and air density. The lapse
  rate scales with surface gravity. The water limit retains Earth's
  existing seasonal range and 6.5 K/km lapse rate.
* Below the cloud, precipitation fades across the warmest 45% of the
  stable liquid range and vanishes at the bubble point. For nonwater
  mixtures a hydrostatic pressure scale height `P/(ρair g)` lowers the
  bubble point aloft. A first-order Clausius–Clapeyron approximation uses
  Trouton's estimate of 10.5 R for the molar entropy of vaporization. The
  correction is bounded to one third of the surface temperature threshold.
  This is a survival estimate. The engine has no resolved atmospheric
  humidity profile, species-by-species cloud inventory or drop evaporation
  history.
* An ocean with no useful atmosphere, a molten surface, an unstable
  pressure range or a body baseline at or above boiling supplies no
  precipitation. The simulation does not synthesize water from lava or
  steam. Frozen nonwater particles can cover footprints in deposits of
  their own solvent. They do not refill tracks in a water snowpack.
* The ground checks the available mass separately. Frozen H₂O in the
  climate inventory is divided by surface area, then added to the water
  fraction of the local liquid column. Ice crusts and ice maps remain
  independent sources. On a rocky ocean world with less than 15 kg/m² of
  H₂O, a typical 15 cm pack of light snow at 100 kg/m³ would run out of
  water. Use the solvent's freezing point, temperature contrast and
  lapse rate there. This is a long term estimate. Cold traps or patches
  of buried ice can have much larger local inventories.
* The contact grid and distant shader use the same frost model. On
  a world with an independent frozen water supply, water snow can
  remain on the ground in rain from a much colder liquid. The site on
  RS 8514-1792-4-961-139 3 in `bash .optimize/bench/snow_distance.sh`
  lacks that independent supply. The liquid falls as rain on bare rock
  even at a mean of 217.78 K. The same flight checks snowfall on Earth.
* For nonwater drops, the representative diameter scales with capillary
  length `sqrt(surface tension / (g Δρ))`. Weight less buoyancy balanced
  against quadratic air drag then gives fall speed proportional to
  `sqrt(g Δρ diameter / ρair)`. The model limits diameter to 0.4 to 2.5
  times the reference and speed to 0.1 to 3 times the reference.
  All six particle populations and the wind displacement of a rain shaft
  use that speed scale. Frozen particles use the same relative change on
  their slower reference speeds. The calculation is a compact approximation
  informed by [Loftus and Wordsworth](https://arxiv.org/abs/2102.09570).

The surface splash pass, particles, cloud shafts and weather listener share
`precip_at` in `volumetric_clouds.wesl`. The existing asynchronous listener
continues to feed `RainAtSea`. It skips frozen precipitation, submerged
observers and views at least 120 m above the datum. Cloud and listener
data come from the same `CloudView` uniform. No new GPU readback is needed.

## Repeating the checks

Use `ocean natural`, `switch ShowRain on` and `vclouds 2`. Select the world,
set the date and surface coordinates, and let the terrain and clouds settle.
Resume time for the weather listener before running `ocean state`. A paused
listener holds the last result. The logged ocean rain value measures liquid
reaching the eye after cloud cover, shafts, evaporation, snow and ice. The
derived precipitation below is an input to that calculation.

| Body | UTC date and time | Latitude, east longitude | Derived precipitation | Wind driving waves |
| --- | --- | --- | --- | --- |
| Earth | 2026-10-13 00:00:00 | 7, −152 | 0.190 | 12.09 m/s |
| Earth | 2026-11-13 00:00:00 | −17, −152 | 0.238 | 9.64 m/s |
| Earth, winter storm | 2026-01-17 00:00:00 | 41.4, 169.4 | 0.793 | 18.57 m/s |
| Titan | 2047-01-11 00:00:00 | 68.57563, 45.97436 | 0.075 | 3.53 m/s |

These candidates come from the local catalog, DE436 and `weather_at`.
Earth's winter storm has an estimated surface air temperature of 266.5 K,
so it tests snow. The Titan lake has a model freezing point of 83.68 K
and a bubble point of 123.60 K. Estimated air temperature there is 95 K,
and a reference 7 m/s drop falls at about 1.51 m/s. These are game model
values. [Huygens](https://www.nature.com/articles/nature04314) measured
93.65 K and 1,467 hPa at its own landing site. Surface rain on a specific
route still depends on actual cloud coverage and GPU simulation state.

Isolated Rust checks passed for brine, hydrocarbon and generated ammonia
mixtures, evaporation limits, gravity, atmospheric density, particle
movement and the Rust and shader records. The modified shader functions
also passed isolated Naga validation with the surrounding inputs stubbed.
