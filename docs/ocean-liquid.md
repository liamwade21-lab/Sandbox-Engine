# Ocean chemistry

## Inputs and units

`se_core::liquid::Liquid::for_body` reads the existing surface, atmosphere and climate
completion once when the engine creates the body. An explicit `Ocean.Composition` wins.
Otherwise it reads the liquid inventory from the planet generator. These are treated as
relative masses. The code normalizes them before computing mole and volume fractions.
This matters on Titan, where the listed chemicals sum to 98. `NoOcean`, dry ground and
gas giants cannot gain a sea. An unspecified ocean with no inventory uses water.

The generator's formation temperature still determines dissolved material and
the seeded terrain. For the surface phase, use the mean from the planet's
thermal model (`t_class`) within any catalog climate limits. A seasonal reading
on the info panel can differ from this mean. A moon facing the same way toward
its parent can still have a day and a night. Only a lock to the star gives the
sea a permanent day side.

The returned values use SI units. The RGB coefficients are inverse metres. Salt is a
mass fraction in the aqueous component. The reference depth is a basin scale in metres.
Use the terrain to get actual local depth. `pressure_at` includes atmospheric pressure.
Use `at_temperature` on the original material for each local temperature in kelvin.
It returns a sample with thermal expansion, viscosity, sound, tension, refraction, air
density and partial phase cover. The seed and optical load stay attached to the body.
The ice fraction estimates surface cover. The liquid column below it remains mobile.

For tides, `physical_mass_kg` reads the resolved body mass plus explicit `MassKg`
and `MassEarth` values omitted by the orbit loader. These aliases occur in the
installed catalog or the system generator's list of explicit mass keys. The usual
[`Mass` and `MassSol` units](https://spaceengine.org/manual/making-addons/creating-a-planet)
stay unchanged. This read leaves orbit generation, climate inputs and seeds alone.
`surface_gravity` takes a radius in metres. A missing mass gives no additional tide
and leaves the caller's gravity fallback in place. Titan's catalog mass and radius
give 1.3541 m/s², close to the 1.3543 m/s² from [JPL's GM and mean radius](https://ssd.jpl.nasa.gov/sats/phys_par/).

## Physical basis and approximations

* Water density and the onset of freezing use [UNESCO Technical Paper 44](https://www.jodc.go.jp/info/ioc_doc120810/UNESCO_tech/059832eb.pdf).
  For hot water, density follows a short form of the [IAPWS saturation curve](https://iapws.org/public/documents/6dGkr/Supp-sat.pdf).
  Viscosity and surface tension use equations 22, 23, 27 and 28 of [Sharqawy, Lienhard and Zubair](https://web.mit.edu/lienhard/www/papers/journal/Thermophysical_properties_of_seawater-DWT-16-354-2010.pdf).
  The model limits temperature inputs to these fits to keep the behavior bounded on exotic planets.
* Solvent anchors cover the climate solver's 21 active species. The engine's phase
  tables supply compatible molar masses, triple and critical temperatures and latent
  heats. [NIST fluid properties](https://webbook.nist.gov/chemistry/fluid/)
  and [Hayes and colleagues](https://web.gps.caltech.edu/~wfischer/pubs/Hayesetal2013.pdf)
  provide reference ranges. At 94 K, methane, ethane and nitrogen use the tensions in
  [Yu and colleagues, table 5](https://iopscience.iop.org/article/10.3847/PSJ/ac3d27).
  Other transport coefficients, especially for rare solvents, are engineering estimates.
* The model adds specific volumes, blends refractivity by volume, and takes
  [logarithmic viscosity](https://www.nature.com/articles/164799b0) by mole fraction.
  Sound speed uses the [Mackenzie surface terms](https://resource.npl.co.uk/acoustics/techguides/soundseawater/underlying-phys.html)
  for brine and [volume weighted compressibility](https://pure.tudelft.nl/ws/portalfiles/portal/212823658/1-s2.0-S0021999124004169-main.pdf)
  for mixtures. Hydrostatic pressure uses constant local density over diving depths.
* Freezing uses approximate liquidus curves through measured minima for
  [methane with ethane](https://iopscience.iop.org/article/10.3847/PSJ/abf7d0)
  and [ammonia with water](https://agupubs.onlinelibrary.wiley.com/doi/full/10.1029/2018JE005781).
  The bubble point uses a pressure search with salt activity and ideal partial pressures.
  A smooth temperature band approximates unresolved ice and boiling patches. This
  cannot predict the evolution of a closed lake as components evaporate, separate or
  precipitate. The existing climate solver retains ownership of the inventory.
* Refraction uses [Quan and Fry](https://pubmed.ncbi.nlm.nih.gov/21052163/) at 550 nm
  and [cryogenic hydrocarbon indices](https://iopscience.iop.org/article/10.1088/0004-637X/777/2/161).
  RGB absorption starts from [Pope and Fry](https://pubmed.ncbi.nlm.nih.gov/18264420/)
  at 650, 550 and 450 nm. [Colored dissolved organics](https://ntrs.nasa.gov/api/citations/20190000946/downloads/20190000946.pdf)
  absorb short wavelengths. Particles scatter light. Sediment, organic loading and
  dissolved salts absent from a generated inventory are estimates driven by depth,
  rock fraction, gravity, relief, temperature, life and independent seed streams.
  Alien liquid colors are estimates. No texture or lookup uses a planet name.

## Suspensions and cold surface layers

* `Ocean.Composition` can carry suspended quartz (`SiO2`) or calcite (`CaCO3`).
  Relative masses become volume fractions using the [grain densities and bulk moduli](https://academic.oup.com/view-large/447784719).
  The same particle loading affects density, sound, opacity and the
  [Krieger and Dougherty viscosity](https://doi.org/10.1122/1.548848).
  We cap mobile grains at 60% by volume, below spherical close packing. Without
  explicit solids, terrain and climate drive optical turbidity. The derived suspended
  mass uses [Babin et al.'s coastal scattering measurement](https://aslopubs.onlinelibrary.wiley.com/doi/10.4319/lo.2003.48.2.0843)
  of 0.5 m²/g at 555 nm. This is normally a dilute correction to water viscosity.
  The calibration does not extend to dense mud, so optical scattering is bounded.
  The model holds the mineral loading fixed during local temperature changes.
  It does not track settling, dissolution, flocculation, yield stress or bed transport.
* Near freezing, `viscosity_pa_s` includes the apparent viscosity of suspended
  crystals. We map thermal cover to relative packing in [Herman et al., equation 20](https://tc.copernicus.org/articles/14/3707/2020/tc-14-3707-2020.html).
  The exponential term starts at zero increment in open water. In the aqueous limit
  viscosity reaches about 16 times the carrier at half packing and 44,000 times at
  full packing. Other crystals use a weaker grain estimate with a 0.28 upper volume
  fraction based on [grease ice packing](https://www.cambridge.org/core/journals/journal-of-glaciology/article/salinity-and-solid-fraction-of-frazil-and-grease-ice/23982FA2936EFBDBBB0A586DD51446F3).
  This extrapolation to alien crystals is uncertain. A separate [collision model](ocean-contacts.md)
  handles consolidated floating ice.
* Apply `at_depth` to the local surface sample for submerged drag. A smooth layer
  centered on [10 cm, typical of Arctic field measurements](https://www.sciencedirect.com/science/article/abs/pii/S0165232X05001813),
  restores the carrier viscosity below 18 cm. Use surface viscosity for wave damping.
  Pressure and buoyancy retain the bulk density across the thin crystal layer.

### Hot surfaces

A boiling surface can stay mobile while heat and inflow replenish it. The phase
signal damps short waves more strongly than swell. The spectrum adds motion
over a band of lengths related to the capillary length, the square root of
surface tension divided by the product of carrier density and gravity. The
amount above the local boiling temperature sets a target scale for overturning.
Depth limits its amplitude. This model approximates an active interface on
a body with an existing liquid inventory. It does not deplete that inventory
or run a global heat budget.

## Checks

Run `cargo test --release --locked -p se_core --lib liquid` using the external
temporary directory described in AGENTS.md. The tests exercise catalog and generated
chemistry, fresh and salt water, cryogenic mixtures, phase transitions, hydrostatic
pressure, gravity, catalog mass units, slush depth, mineral loading, determinism and
extreme temperatures across the complete inventory.
