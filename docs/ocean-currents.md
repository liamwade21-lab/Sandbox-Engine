# Near-surface currents

`ocean/currents.rs` estimates the mean velocity around the active ocean patch
in body coordinates. The game updates it after the tide and spectrum and
before pack ice and the [coastal grid](ocean-coast.md). Objects, swimmers,
spray, disturbances and the renderer share this velocity. The spectrum
supplies instantaneous orbital velocities. The coastal grid resolves local
swash and return shear, so there is no extra prescribed undertow.

## Open water

* The weather wind stands in for neutral wind at 10 m. The stress divided
  by liquid density is `Cd U² ρair/ρliquid`. The drag coefficient follows
  [Large and Pond](https://journals.ametsoc.org/view/journals/phoc/11/3/1520-0485_1981_011_0324_oomfmi_2_0_co_2.xml)
  with the low and high wind coefficients held at their 10 and 26 m/s values.
  The model limits effective wind speed to 65 m/s.
* A wind-mixed layer balances that stress against drag and the signed
  Coriolis parameter `f = 2 Ω sin(latitude)`. A retrograde day reverses
  the deflection. At zero spin or on the equator the wind term runs downwind.
  A three-hour momentum exchange time keeps the equatorial solution finite.
  Mixed depth is `0.14 u* / hypot(f, exchange rate)` with water friction
  velocity `u*`, limited to 0.5 to 80 m and the available column. Molecular
  shear contributes `3 ν / D²` to the layer's damping rate. Quadratic
  bottom drag grows as the layer fills the column. Three Newton steps solve
  the scalar speed balance. These closure constants are approximations.
* A useful Earth comparison is the upper metre quasi-Eulerian current in
  [Ardhuin and colleagues](https://arxiv.org/abs/0810.3537). Their larger
  surface drift includes wave transport. No second empirical percentage
  of wind speed is added for waves here. Wind drift is limited to 5.5% of
  the wind and 2.1 m/s to bound extrapolation in dense atmospheres.
* The existing astronomical tide supplies the basin current and local water
  level. Shallow viscous water resists flow. Ice progressively cuts wind
  coupling, with 10% residual tidal motion beneath a closed cover. Total
  target speed is limited to `0.32 sqrt(g h)` and 6 m/s.

## Beach transport

The survey measures terrain at the centre and, within 80 m of sea level,
at four offsets up to 20 m away. Paired differences estimate the uphill
direction. Missing pairs contribute zero slope. Missing centre data falls
back to the liquid's basin depth. The survey refreshes every quarter second,
every eighth paused frame, or after one eighth of a transect radius of
travel. It transports its axes over the poles. Between surveys, the local
plane predicts bed elevation. Relief across a few metres gives a smooth
representative wet depth when standing on the waterline.

The bank suppresses normal flow as the water shallows. Each incident
spectral component contributes its squared amplitude and direction to the
cross-shore and alongshore radiation stress. For significant height Hs, mean
wave energy per unit area is `ρ g Hs² / 16`. Offshore of breaking, the
[Longuet-Higgins and Stewart setdown](https://pordlabs.ucsd.edu/wryoung/theorySeminar/pdf15/LonguetHigginsStewart1964a.pdf)
reduces the effective depth used by the current model only. It leaves the
rendered, collision and tide datums in agreement. Within breaking surf,
depth-limited energy decreases as depth squared. Its alongshore momentum
loss drives a current resisted by wave-enhanced bed drag and viscosity.
This is a local approximation to
[Longuet-Higgins' longshore balance](https://doi.org/10.1029/JC075i033p06790).
Opposite oblique trains can cancel. A head-on train supplies no lateral bias.

Near a cliff the slope limit and 1.8 m/s longshore cap
prevent unrealistic acceleration. Changes relax over 1.8 seconds or 9 m
of travel to suppress visual jumps as the terrain streams. These are
presentation scales. Teleports, time reversal and large time steps reset
history. A stationary pause holds a partially completed transition unless
the forcing changes.

## Shoals, channels and depth

Within 80 m of the tidal datum, a second survey estimates variation across
the shelf. Eleven rows of eleven bed soundings yield nine rows of nine
current profiles. The interval is 24 m, reduced to 1.2% of the body radius
on tiny worlds. The window shifts by whole intervals and retains its axes
and overlapping samples. It fills one row per frame, then revisits three
soundings per frame plus newly exposed edges. At rest the model refreshes
velocity targets every 0.2 seconds or eight paused frames. Moving faster
than one interval per frame drops this map. No prop triggers a terrain
survey or a new spectral integration.

Each profile uses its own tide, depth and bottom gradient. The tide loses
momentum crossing a shoal. Integrating quadratic bed drag along one interval
gives a factor `exp(-0.0025 L max(1/h - 1/H, 0))`, where H is the reference
depth used by the tidal model. The coefficient is a roughness assumption,
and L represents the local crossing distance. Field observations by
[Ralston and Stacey](https://www2.whoi.edu/staff/dralston/wp-content/uploads/sites/147/2022/11/RalstonStacey_JGR_2005_tidalFlatsLongLateral.pdf)
describe how bathymetry and drag produce lateral shear. This approximation
cannot predict a coherent rip current, flow through a narrow inlet,
stratified circulation, basin resonance or the history of a tidal front.

At depth the wind component decays over the mixed-layer scale. The tide
continues beneath it, approaching the true deep-column long-wave speed
ratio beyond the 150 m surface reference layer. The near-bed profile
interpolates from laminar parabolic shear to the turbulent one-seventh
power fit measured at two tidal sites by
[Lewis and colleagues](https://digitalcommons.uri.edu/oce_facpubs/222/).
The Reynolds number transition between 500 and 4000 is an estimate. Both
profiles reach zero velocity at the bed. The orbital motion of waves
already has its own depth response.

Point queries interpolate the four surrounding profiles. The fresh central
survey controls the inner half interval, with a smooth transition to the
local estimate. The outer 2.5 to 3.5 intervals fade back to regional drift.
The caller adds the difference from the central drift before the shoreline
blend. With complete coastal coverage, the grid replaces the entire result
with its own velocity and return shear. This avoids subtracting a second
depth correction. The GPU receives 81 surface offsets at 24 m spacing in
the observer's east and north axes. Resolved coastal coverage attenuates
the offsets because the coastal solver already transports its own foam.

## Checks

Eleven unit tests cover signed rotation, forcing, viscosity, ice, oblique
and opposing waves, tidal inundation, survey cost, pauses, travel, time
steps, speed limits, vertical shear, channel flow, fixed contacts across
window shifts, foam data and rest over changing terrain. An isolated
optimized Rust harness also exercised the spectrum, coastal solver and
equilibrium tide with a synthetic terrain sampler.
Earth-like water at 45° north under 10 m/s wind gave 0.084 m/s at 48°
to the right. At 45° to the tide source, lunar and solar amplitudes of
0.356 and 0.164 m gave 0.199 m/s at spring tide and 0.074 m/s at neap.
On a 5.5% beach at 0.7 m depth, oblique wind gave 0.437 m/s alongshore
for Earth-like inputs and 0.241 m/s for Titan-like gravity, air and density.
Those cases used 60 km fetch and winds of 10 and 3.717 m/s respectively.

On a 5.5% slope under 10 m/s alongshore wind, surface speeds at depths
of 7.64, 5 and 2.36 m were 0.117, 0.136 and 0.160 m/s. Two metres below
the surface the same samples gave 0.100, 0.113 and 0.109 m/s. With full
coast coverage an independent check removed a 0.049 m/s background
offset with zero measured residual. The harness measured 2.6 to 3.1 μs
per mean update over 100,000 iterations per beach case, 1.63 μs per foam
array and about 60 ns per submerged contact offset. These measurements
exclude game terrain queries, the rest of contact sampling and rendering.

## Correcting flow that points into walls

A wind or tide estimate over a large area does not resolve both walls
of a narrow channel. Before using it in the shallow solver, project the
horizontal current onto the connected wet grid. Each face has a shared
rest depth H. A dry sill has zero conductance. The grid solves

```text
div(H grad p) = div(H U)
target transport = H (U − grad p)
```

The two components of p store the pressure corrections for unit currents
along each local axis. This lets a new wind or reversed tide use the same
solutions immediately. The outside boundary has zero pressure correction.
Red and black sweeps use successive overrelaxation. Moving the grid carries
the interior pressure along, with new edges open. Relaxation is amortized
after the initial adjustment. The target has a Froude cap in a constriction.
It is an approximate steady boundary condition. The live finite volume
update retains its own mass balance, transient velocities, breaking and
wetting. There is no pressure solve for the whole planet.

For background, see [Haley, Agarwal and Lermusiaux on velocity adjustment](https://mseas.mit.edu/publications/PDF/HaleyAgarwalLermusiaux_OptVels_OM2015.pdf).
Repeat the `canyon` route and inspect `deg0` and `deg315`. A band of
water should not stand upright against a still cliff. Run `ocean transect
21 43` to sample a section every metre for 43 metres on both sides of the
camera. The first number is a bearing in degrees. Bed and eta are relative
to the local tide. Across is along the section and along is perpendicular.
`grid` is the share of the shallow field in the final gameplay sample.
