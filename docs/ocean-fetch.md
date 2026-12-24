# Wind, fetch and incoming swell

`Spectrum::sample_fetch` estimates the length of open water upwind. Call it once
before the main `Spectrum::update` for the active body. Recentring for the final
eye position reuses the estimate. The dev report shows effective fetch in metres
and exposure from zero to one.

## Basin geometry

* Sixteen great-circle rays follow a transported tangent frame. The first survey
  waits for local ground to load and can retry even on pause. Normal surface
  views can lack one or more of the six root tiles indefinitely. Subsequent
  surveys refresh one ray per 0.1 simulated seconds or 12 m of travel. While
  paused, the terrain can still finish streaming. The solver checks one ray per
  six paused frames, immediately rebuilds after a dry-to-wet transition or a
  substantial local bed correction, and reweights changes in wind heading.
* Soundings start at 2 m. Their spacing grows geometrically to at most 2,000 km
  or one quarter of the planet's circumference. The first dry crossing of the
  tidal datum ends that ray. A short dry lead lets a beach observer see the sea.
  The first kilometre uses the same drawn triangles as the player collision
  solver. Farther out, probes use a distance-based tile level. When an ancestor
  is missing the sampler can use a resident child.
  Generated bodies without a bump map can estimate distant relief with their
  band-limited surface function. Each later pass retries the actual tiles.
* Upwind weights follow the positive eighth power of the directional cosine.
  The average is in square-root distance, the growth scale for wave height.
  A 1.8 second response time softens changing wind direction and map refinement.
  Sixteen rays can miss small islands or narrow channels. This is a local estimate,
  with no global map or wave history cache.
* Long paths from 120 to 850 km also contribute to a weak background swell.
  These are spatial filters chosen for this engine. Its direction follows open
  sectors of the horizon. Local wind can fall calm while swell continues to arrive
  from offshore. An unsurveyed body initially uses at most 60 km and zero remote
  exposure. The provisional value is replaced when local ground is available.

## Physics

The local wind speed represents wind at ten metres. Thresholds balance wind input
and viscous dissipation using equations 2.3 through 2.6 in
[Hayes et al.](https://web.gps.caltech.edu/~wfischer/pubs/Hayesetal2013.pdf).
We test seven capillary-gravity wavenumbers. A neutral wind profile converts each
threshold to ten metres using a Charnock term and a smooth surface term.
[Sutherland's air law](https://www.grc.nasa.gov/www/k-12/airplane/viscosity.html)
is an approximation for the gas viscosity of other atmospheres.

The growing sea uses the [JONSWAP measurements](https://repository.tudelft.nl/record/uuid%3Af204e188-13b9-49d8-a6dc-4fb7c20562fc)
and [dimensionless growth equations](https://cosefm.cee.wisc.edu/CEE514_Coastal_Engineering/2008_Students_web/Khan_Hoilai/appendix.html).
With wind speed `U`, gravity `g` and fetch `F`, the dimensionless distance
`X = g F / U²` is scaled by the local gas to liquid density ratio relative to
terrestrial seawater. This approximates how the same wind stress accelerates a
lighter or heavier liquid. The growth laws are `g Hs / U² = 0.0016 sqrt(X)`
and `g Tp / U = 0.286 cbrt(X)`. A smooth cap approaches 0.22 and 7.69 respectively.
[Wind speed and gravity set the developed height](https://www.jhuapl.edu/sites/default/files/2024-09/33-02-Lorenz.pdf).
The peak wavenumber follows finite-depth dispersion. The existing spectral mode
limits, ice cover and viscosity still apply. Swell statistics and the stress
scaling are estimates. Duration of storms and refraction along the whole
path are unresolved.

## Earlier weather and arriving waves

`ocean/spectrum/swell.rs` traces each open bearing to two representative
source distances, 255 and 1090 km. Water beyond a source gives that
source its own upwind development length. The 16 bearings are shared
with the terrain survey. A blocked bearing supplies no swell from the
other side of the obstruction. The cache smooths changes of measured
range as more detailed coast data arrive.

At each source, sample three wavelengths. On Earth these are 57, 145
and 369 m. Other gravities shift the intervals within the range covered
by the longest wave grid. Compute travel time from distance and the
group velocity, using the derivative of the same gravity, capillarity
and finite depth dispersion relation as the moving water. The distinction
between wave crests and energy transport is described in the
[SWAN technical manual](https://swanmodel.sourceforge.io/online_doc/swantech/node12.html).
Backtracking follows a great circle and uses the direction *at the
source* to test whether the wind blew towards the observer.

Query the existing seeded weather at each departure time, rotating
the subsolar point by the body's signed spin. This retains the weather
model's approximation of no change in the seasonal solar angle during
transport. A local wind override does not rewrite the remote weather.
The generation law includes ice, temperature, air density, viscosity
and the available length of open water. Attenuation includes both
viscous loss and an estimated decay in wave periods. We chose the
latter using the range of decay lengths in
[Ardhuin, Chapron and Collard](https://doi.org/10.1029/2008GL037030).
The weights for the source rings, spectral spread and the 26% transfer
factor are engineering estimates. The rings represent broad weather
systems. A fast, narrow storm between bearings can be missed.

Sum the resulting variances within each band before distributing energy
over the procedural wave directions. This preserves the incoming variance
even on a projection with few modes aligned to the source. Combine it
with the local wave energy, then cap amplitudes at the available depth
and steepness. The same modes feed buoyancy, the GPU, shoaling and audio.

Use the `incoming` scenario to check a seven date sweep in the North
Pacific with the local wind turned off. It repeats the starting date and
reverses an 18 m/s local wind. `arriving` is the offshore significant height
in metres before attenuation in local ice and shallows. `age_h`, `path_km`
and `bearing` report energy weighted travel time, range and mean direction
of travel. `coherence` runs from zero for balanced opposing trains to one
for energy arriving on one bearing. A small value makes the mean bearing
a poor description of the sea.

## Validation

Run `cargo test --release --locked -p se_engine --bin spaceengine-rs ocean::`
using the project's external temporary directory. The synthetic tests cover
sampling cost, delayed terrain, tidal crossings, wind reversal, tiny radii,
capillary onset, finite depth, exposure, calm lakes and offshore storms.

[Detelich et al.](https://www.usgs.gov/publications/modeling-seasonality-wind-driven-hydrocarbon-waves-titans-polar-lakes)
model 0.15 to 0.48 m waves with 6 to 10.5 s periods at 1.5 m/s winds on Titan.
An isolated 100-seed test using a 610 kg/m³ hydrocarbon mixture, 4.8 kg/m³
gas, 1.354 m/s² gravity and 40 km fetch averaged 0.365 m with an 8.5 s peak.
At 4 m/s over 100 km it gave 2.58 m, slightly below their strongest storm
range of 2.7 to 3.2 m. These are synthetic spectra, independent of the lake
geometry encountered in a game capture.

An early development capture over Earth at latitude −5.62°, longitude 49.38°
showed the provisional value while ground was unavailable. Once the bed
loaded, fetch reached about 2,000 km, exposure 0.999 and significant height
0.799 m in 5.082 m/s wind. A separate isolated test reproduced the startup
with child height grids and no root tiles. With the historical source
model enabled, the repeated test gave 0.836 m total including a 0.477 m
arrival with an estimated mean age of 42 hours.
