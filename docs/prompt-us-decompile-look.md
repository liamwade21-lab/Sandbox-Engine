# Prompt for the Universe Sandbox decompile session (2026-12-05)

Paste everything below the line into the session that works in `C:\Users\liamw\Desktop\us decomp`.
It asks for what the "Throw" feature still needs (`docs/spec-throw.md` in Sandbox Engine).

---

More decompiling is needed for Sandbox Engine's "Throw" feature (throw a rock or a star at a planet in free flight, run
by a port of Universe Sandbox's physics). The spec is `C:\Users\liamw\Desktop\Sandbox Engine\docs\spec-throw.md`: read
its "Decisions" and "What the decompile still owes" sections first. Your physics specs are complete for what they
cover; this is about what they don't cover. Same standards as before (your `CLAUDE.md` and `.rea/tickets/RULES.md`):
every finding cited to `file:line` and marked [confirmed] or [assumed], each new doc verified by a second agent,
nothing implemented, the install read only, nothing changed in Sandbox Engine.

What I decided, so you know what matters:
- All three tiers are in the first version (tides, surface grid, stars, black holes, atmospheres).
- Only the target and the thrown bodies are simulated (plus fragments). The system's suns only light and heat them.
- It must look and sound like Universe Sandbox. The textures and sounds it needs are copied into Sandbox Engine and
  shipped, so I need the exact list of files.
- The obvious bugs are fixed by default (each fix is a switch, so the port can still be checked 1:1 with them off).
- The thrown things are rocks by size (rock, iron, ice) and stars and dead stars. The ground a player walks on really
  changes with the craters.

## A. The look (highest priority; nothing of this is documented yet)

Extract the render shaders the way you extracted the compute shaders (compiled variants to SPIR-V/WGSL plus the DXBC
`.asm`, bindings and constants in a `meta.json`), and document, with formulas, constants, textures and timings:

1. **Fragments and particles**, for each `Particle.Type` (None, Ice, Material, Collision, Dust, Fireworks, Cloud, Star):
   how one is drawn (mesh, billboard, instancing, batch size), its drawn size from `Radius`, its colour from temperature
   and material (`ColorSet` and the exact temperature-to-colour ramp), glow and bloom, how it fades with the lifetime
   energy, trails (length, width, fade, the "dead trail" hand-over), and any level-of-detail rule.
2. **A planet's surface from the atlas.** The render-only kernels `GeneratePhaseColors` and `GenerateNormals`, and the
   planet shader that reads the datamap, the material maps and the render maps: temperature to glow, lava, water, ice,
   snow and vapour colours, crater shading, what the `mark` channel shows, how these blend over the body's own texture,
   what happens to city lights and vegetation, and how clouds and the atmosphere react to temperature, impacts and a
   changing atmosphere mass.
3. **Impact effects**: flash, shockwave, ejecta plume, any light the impact casts on other bodies, any screen effect,
   each tied to the `ImpactEvent` / `ImpactFragmentationEvent` fields that drive it.
4. **Two bodies while they merge**: how both are drawn during the overlap, how the deformation tensor shapes the mesh
   (how the eigenvectors and eigenvalues are applied), and how a body without a surface grid glows from
   `Temperature.Surface`.
5. **Total break-up, explosions, supernovae**: the shell, its light and colours over time, the remnant, the light on
   other bodies.
6. **Stars**: surface, glow, corona and flare shaders, colour from temperature, drawn size against `Radius` and
   `Luminosity`, how a merged or disturbed star changes, and how stars light planets (intensity law, colour). Also the
   post-processing that decides how hot things look (bloom threshold and strength, exposure, tone mapping): it was
   skipped before.
7. **Black holes, neutron stars, white dwarfs**: the lensing shader, any disc, jets or pulsar beams, and what a body
   being shredded by a black hole looks like.
8. **Gas fragments** (`Cloud` type, volatilization) and an atmosphere being stripped.
9. **A freshly made rock**: how the game draws a new rocky, icy or iron body from 10 km to Earth size (which textures,
   procedural or picked at random, any asteroid meshes, the seed).

## B. Sound

The FMOD events for collisions, fragments hitting, break-up, explosions, supernovae and launching a body: what triggers
each, its parameters (energy, mass, distance, speed), volume and pitch rules, attenuation with distance, and which bank
files and event paths hold them.

## C. The files to copy

For every texture, mesh and sound that A and B use: where it is in the install (file, bundle or bank, object id), its
format and size, and a script in `tools/` that extracts it to a folder. Sandbox Engine's copy tool will be written from
that list, so it must be complete and exact.

## D. Making bodies (a gap in the physics docs)

1. **The full creation path** for a new body from a type plus a radius, and from a type plus a mass: `DatabaseToBody`,
   `PropertyEstimate.Mass`, `EstimateCompositionAndMassFromRadius`, `EstimateCompositionAndRadiusFromMass`,
   `EstimateCompositionFromMassAndRadius`, `SetKnownComposition`, `LikelyHasOcean` (mat §5.11 names them without their
   formulas), with every default (temperature, albedo, spin, age, cohesion, flags, `ElevationToRadiusRatio`). Worked
   examples: bodies of radius 5 km, 50 km, 475 km, 1,737 km, 3,390 km and 6,371 km, each of pure silicate, pure iron and
   pure water.
2. **The game's own list of things to add**: the database entries behind the Add panel (name, type, mass, radius,
   composition string, temperature, age, spin) for its rocks, asteroids, ice and iron bodies, the Solar System's bodies,
   its star types, white dwarfs, neutron stars and black holes. Say where the data is and decode it into `data/`.
3. **Making a star, white dwarf, neutron star or black hole from a mass**: the defaults (age, `Realistic`, type), and
   which masses and ages are safe given the quirk that realistic stars above about 12 solar masses die on their first
   frame (stars §7).
4. **Launching**: `Equations.Physics.Gravity.DistanceAndInitialVelocity`, `DistanceFromFreeFallTimeWithNoAcceleration`,
   `Utilities.FindOrbit`, and `AddBodyTool`'s launch mode (`AddBodyTool.cs:370-391`, `:454-478`).
5. **Seeding a surface tile from outside height data** (`CopyFromArray`, SI §5.3): exactly how metres become the
   normalized elevation channel with `ElevationRange`, how the starting sea level and water amount are chosen, and the
   starting temperature. Sandbox Engine will seed each target's tile from its own terrain and sea level, and the
   planet must not visibly change when the simulation starts.

## E. Review the fix list

The port fixes these by default. For each one give the exact corrected code or formula (`file:line` of the original),
everything else that reads the changed value, whether the shipped tuning looks built around the bug, and a worked
example with the fix. Say plainly if a fix is not as local as the port guide's one-liner suggests.

- Tier 1: the radius-0 NaN (grav §5.4); the torque kick's `all` (grav §5.11); negative tiny masses and missing finite
  guards (arch §5.7); `CantorHash` overflow (coll §5.1); `MaxFragmentCount = 0` giving NaN (frag §5.1); the
  total-fragmentation masses summing to M(1.005 + 0.995/n) (frag §5.5); no recoil on the parent (frag §5.8); RNG seed 0
  and the negative floor (frag §7); the T⁴ overflow (therm §7); `StartEnergy = 0` particles that never die (expl §5.10).
- Tier 2: the surface-shedding budget passed by value (frag §5.4); the centre texel's `atan2(0,0)` (SI §7); records with
  atlas index −1 writing into tile 0 (SI §5.5); `ElevationRange = 1` m on eligibility-granted surfaces (SI §5.1);
  craters deepening past `MaxDuration` (SI §7); negative layer heights (SI §5.8); the boiling-point bug and the phase
  cap that creates liquid (STF §5.5.1); impact events re-applying while paused (SI §4); the flow limiter creating mass
  when `dt < 1` s (STF §5.4.2).
- Tier 3: radiation pressure's missing π (therm §5.2); `NovaFlux` only growing and counted twice (therm §5.9);
  volatilization fragments copying the whole mix with no recoil (frag §5.10); radiation force piling up while paused
  and `StellarFlux` kept with no star (therm §7); neutron-star luminosity raised to the power twice and the 1 W nova
  progenitor (stars §7); black-hole mass gain undone by the bucket rebuild (stars §5.7); the sticky
  `AffectedByCollision` and the `>` against `>=` star test (stars §7).

Also name any quirk I did not list whose effect a player would plainly see in a two-body collision.

## F. Suns that only shine

The port simulates the target and the thrown bodies only. Each sun of the star system is added as a light-only body:
`Luminosity` + `RadiationSource` + `NBodyMember`, `LockPosition`, no `Attractor`, no `CanCollide`, its position
rewritten every frame. From the code, list every system that would still touch such a body (the timestep choice,
collision detection, the tidal tensor, radiation pressure, `StarSystem`, `StellarEvolutionSystem`, the surface
kernels' star list) and the smallest set of components with which it lights and heats the others and does nothing
else.

## G. If the game can be run again (optional)

- Reference pictures: the golden scenes R3a to R3f, R4a, R8 and one supernova, a screenshot every 30th frame from the
  scene's own camera, and for each frame the sound events fired (name and parameters).
- The two physics items still open: whether a black hole's victim really vanishes, and how much entity IDs alone change
  a collision.

## What to hand back

New docs under `docs/systems/` (for example `rendering-fragments.md`, `rendering-surface.md`, `rendering-stars.md`,
`audio.md`, `body-creation.md`), the extraction scripts and decoded data, a "Look and sound" section in
`docs/sandbox-engine-port.md` that maps each piece onto Sandbox Engine, the fix-list review, and `docs/REPORT.md`
updated. Finish with a short list of the new files and of anything you could not settle.
