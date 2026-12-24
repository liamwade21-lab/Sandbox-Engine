# Local surf and shore flow

`ocean/coast.rs` runs only on the active sea near a wet shoreline or shallow shelf.
A 96 by 96 grid has one metre cells in a body-fixed tangent plane. The grid moves
in four-metre increments, preserving overlapping cells. Its transported axes avoid
a global east-axis flip at a pole. Body-frame positions stay in double precision
until the solver has removed the local origin.

## Evolution

* Probe the drawn terrain, including impact dents. Seed new strips four metres
  apart. Refresh 96 individual heights each step, visiting every cell in 96
  updates. Missing terrain and impact-dried cells close the flow path. The
  activation probes may miss narrow channels. A ridge smaller than the initial
  spacing can leak until refinement catches it. Submetre barriers are unresolved.
* A flood fill marks open water below the tidal datum. Only connected water
  receives the incident sea, including during initialization. A connected deep
  shelf and the wet outer ten metres relax toward the actual low-frequency
  spectral train and the current. Separable phase evaluation and a look-up of
  `spectrum::shoal` avoid trigonometry per wet cell. The short, unresolved waves
  stay in the detail shading. The relaxation band follows the principle in
  [Jacobsen, Fuhrman and Fredsøe](https://onlinelibrary.wiley.com/doi/10.1002/fld.2726).
* The [staggered grid](https://agupubs.onlinelibrary.wiley.com/doi/full/10.1029/2011WR011570)
  stores column depth at the centre and two discharges on the faces. Each open
  face accelerates under the surface gradient above its higher bed. A level
  free surface stays still. Bed drag, molecular viscosity and partial ice
  resist motion. A [draining limit](https://www.math.umd.edu/~tadmor/centpack/publications/files/Bollermann-Kurganov-Noelle-centpack.pdf)
  protects dry fronts by scaling outgoing water at the donor. The receiver gets
  that same flux. The closed-volume guarantee excludes the spectral reservoirs,
  moving tide, terrain changes and newly exposed strips.
* A second conservative update moves horizontal momentum. For each velocity
  component, the control volume straddles its face. Average the two adjacent
  limited mass fluxes at each boundary and multiply by the upwind velocity.
  Each neighbour receives the outgoing flux exactly once. Outer walls take
  the normal reaction. Allow shallow water to run downhill after the lower
  surface drops below the sill. The exposed drop used for acceleration is
  bounded at 35 cm per metre and the Courant number at 0.45 on each axis.
  See [Stelling and Duinmeijer](https://onlinelibrary.wiley.com/doi/10.1002/fld.537)
  for conservation on staggered grids. The local solver is explicit.
* Local convergence and Froude number produce foam. Limited discharge carries
  it down-current. Sand retains a separate wetness history after drawdown.
  Wetness decays over 24 seconds. Both the CPU and GPU estimate foam residence
  time from the depth of a bubble plume, the carrier's capillary rise speed,
  gravity, viscosity and film persistence. Smaller bubbles in salt water help
  foam persist. The characteristic time is limited to 0.38 to 7.5 seconds. These
  are estimates, especially for exotic liquids. Neither injects water. See
  [Callaghan et al. on two decay regimes](https://journals.ametsoc.org/view/journals/phoc/43/6/jpo-d-12-0148.1.xml)
  and [The role of salt in whitecap persistence](https://www.sciencedirect.com/science/article/abs/pii/0011747175900029).
* Following the [wave transport and return flow mechanism](https://www.usgs.gov/publications/observations-and-a-model-undertow-over-inner-continental-shelf),
  a four-second moving covariance of orbital velocity and depth estimates wave
  transport. The shear profile is proportional to `3(1-z)^2 - 1` for normalized
  downward depth `z`. Its vertical integral is zero. This is an approximation
  to the shear, with no second layer or additional source of water.

## Rendering and sampling

Apply the solver after analytical shoaling and before contact pulses. For local
metres `(x,y)`, `transform()` returns `t`. Compute normalized coordinates as
`t.xy + (t.z*x - t.w*y, t.w*x + t.z*y)`. Zero rotation coefficients disable the
grid. CPU and shader reconstruct the same continuous field from the 16
surrounding cell centres with a positive cubic B spline. The last cell of
the perimeter has no outer neighbour and uses bilinear interpolation.
Normals use central differences one metre to either side in the solver's
own coordinate frame, rotated just like the flow. Layer 6 holds an extra
square of slope samples below the heights. Differencing at the grid points
lets each pixel reconstruct one pair of slopes instead of four shifted heights.
The stored volumes and face fluxes remain intact.
A texel holds elevation relative to the tide,
foam fraction, weighted wetness and interpolation weight, in order. Use the
weight to blend height, slope and foam. Wetness already includes the weight.
A second set of texels contains the horizontal flow, rate of rise and fresh
bubble source. The compute shader rotates the flow into the view's tangent
axes and substitutes it for offshore flow over the active coastal patch.
The CPU also samples vertical shear when it applies forces below the surface.

## A beach after the tide falls

A landing can happen hours after the last high water, with no active patch
during that interval. Near the ground, keep the last twelve hours of
equilibrium tide tensors in a moving five minute history. Look them up by
Julian date and project toward the local coast. One new sample is needed
at each time step of the history. Rebuild on a long jump or reverse time.
Skip the projection during direct orbit edits or on a runtime body.

An estimate of saturation falls to half after a characteristic exposure
time. Invert this relation at eight steps from saturated to dry. For each,
store the greatest tidal height since that time relative to the current
datum. This gives the time since the liquid last reached the sand as a
function of bank height. The shader interpolates these eight values. They
share the near view's exposure history while following the local tide at
each fragment. Capillary rise broadens the edge by a height proportional
to surface tension and inversely proportional to liquid weight per volume
and pore size. A viscous liquid drains more slowly. Give heat, air movement
and evaporation a separate part in the drying time. Particle load supplies
a proxy for grain size. The resulting darkening affects exposed soil. It
adds no reflections, no flood depth and no additional collision surface.

The 9,000 s half time for the reference case and a capillary height around
15 cm are based on [observations on a sandy beach](https://doi.org/10.1002/esp.4493).
See also the [measurements of sand reflectance](https://pmc.ncbi.nlm.nih.gov/articles/PMC4226492/).
Different climates, grains and liquids are estimates. Local exposure does
not solve a porous ground flow network or reconstruct an earlier storm.
In the swash, the shallow water solver still supplies the short lived
wet sheen, runup and pools.

## Limits and checks

The six metre depth cap is in the outer relaxation zone. One depth per cell
cannot resolve a plunging jet or water turning over itself. Thin sheets and fast bores are approximate. The time step follows a
gravity-wave speed bound with at most five substeps. Extreme time acceleration
can slow the local response. A jump over 0.2 seconds, reverse time, a teleport
over 12 metres in one update, full ice or a change to the impact terrain
invalidates the grid. A pause freezes its evolution.

Run `cargo test --release --locked -p se_engine --bin spaceengine-rs ocean::coast` with the
project's external temporary directory. The tests cover conservation, lake at
rest, a blocked basin, tide, runup and retreat, wetness, foam, shear, a moving
origin and texture interpolation. For the manual synthetic CPU benchmark
append `::tests::coast_cpu_timing -- --ignored --nocapture` to that filter.
The benchmark includes 720 updates per wind speed at 60 Hz over a 10.5%
planar slope. It excludes real terrain lookups, atlas upload, shader execution
and the rest of the engine.

An isolated optimized Rust test harness with the actual spectrum and Bevy
math passed all ten numerical tests. Its synthetic slope benchmark averaged
0.322, 0.359 and 0.379 ms at 4, 18 and 36 m/s wind in the final run. Other
runs on the same machine were faster. The interpolation test checks numerical
agreement with the shader formula. It does not read the GPU output.
