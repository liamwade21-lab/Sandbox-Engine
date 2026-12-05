# Notes: Throw (the game side)

What the feature is: `docs/spec-throw.md`; how its code is organised: `docs/architecture-throw.md` (B2 is this folder's
first part). This file: what is here, who must honour it, and the gotchas.

## What it is

- `BodyOverrides` (`body_override.rs`) is the one way anything changes a catalog body of the active system for a while:
  where it is, how it is turned, its size and shape, its mass, whether it is there at all (`gone`), a star's light
  (`StarLight`). Whoever runs a simulation writes it every frame before `system.rs` `update_bodies` (order against
  `system::SystemSteps`: after `Select`, before `Bodies`). Today only the dev command does (`dev.rs`).
- `update_bodies` puts an override on the body's `SystemBody` after the orbits are solved, so a body's moons keep
  following its orbit, not its override. `SystemBody` keeps the catalog's radius and shape (`catalog_radius_m`,
  `catalog_shape`): when an override ends the body goes back to them. `scale()` is the drawn radius over the catalog's.
- Every override ends when the active star system or the catalog changes (`end_overrides`).
- The dev command (it stays in the game): `throw override NAME scale S`, `offset X Y Z` (km from the orbit's place),
  `gone`, `star LUM_SUNS TEMP_K`, `throw override off`. Arms for one body add up. The log says `throw: override ...`.

## Who honours it (keep this list current)

- Gone: `update_projected_size` sets its `px_radius` to 0, so everything shown by size on screen hides by itself (the
  ground, sea and clouds, the sky shell, the star sphere, the corona, rings, models). Besides that it is skipped by the
  lighting (a gone star lights nothing; a gone planet reflects nothing), the star and point sprites, the star tint's
  occluders, eclipses (`eclipse.rs`, terrain's `update_eclipses`), the markers and labels, orbit lines, the scatter, the
  volumetric clouds, the aurora, `keep_camera_above_ground`, the ship's camera, ship gravity, and the sandbox (the
  player on a gone body is put in free flight where he was).
- Scale: what was built once from the catalog radius is drawn `scale()` times about the body's centre. The ground's
  nodes, cloud shells and sea (`terrain.rs` placement and `update_node_transforms`: position by `to_drawn`, `MeterScale`
  by `drawn_shape`), body models (`BodyAttached::model_m`), the aurora, the scatter (its body matrix and pages), the
  volumetric clouds (`sphere_from_world`). The shaders work in the node's own units and take the size from the model
  matrix, so depth is true and the atmosphere, geomorph and haze stay right without shader changes. The sky shell
  follows `radius_m` by itself (everything in it is relative to the radius).
- The camera, LOD and culling go the other way: the camera into the terrain's units by `from_drawn`.
- Heights: `Terrain`'s heights (`surface_height`, `ground_height`, `surface_sample`) stay in catalog metres. Code that
  adds them to the drawn radius scales them (`ship::ground_on` by `radius / Terrain::radius`, which also serves the
  sandbox, the hero and the Sidewinder; `keep_camera_above_ground` by `scale()`).
- Star light: `system::star_light` (lighting), the star's own sprite (its mesh rebuilt once when the light changes) and
  its sphere (`StarSurfaceUniform::with_teff`, written once on a change).
- Mass: `ship::body_mass_now` (ship gravity, the sandbox, the ship trajectories); the info panel shows the override's
  radius and mass.
- A free camera near a body whose size changes is carried with it (`carry_camera_with_scale`, which runs before
  `update_bodies` so it sees the old size and the new); `agl` and the walker are put on the ground by their own code.

## Gotchas

- With the resource empty nothing may change: same pictures bit for bit. `scale()` is then exactly 1, and every scaled
  expression multiplies or divides by it (exact), never re-associates. Gone is a plain bool on `SystemBody`; lookups in
  the resource only happen while it is not empty (`BodyOverrides::get` does not hash an empty map).
- Never write a material or mesh every frame for an override: the sprite and sphere remember what they show
  (`BodySprite::shown`, `StarSphere::shown_teff`) and are written only on a change.
- Rings do not scale (`rings3d.rs` reads `catalog_radius_m`); their shadow of the planet stays the catalog size.
- Not honoured yet (files outside this work): the camera's follow and Go To / Land use the ephemeris (the orbit's place
  and catalog radius), lens flares of a gone star, the orbital stations and traffic, the Viltrumite hero's gravity mass
  (`viltrumite/hero.rs` builds its own `BodyInfo` with `ship::body_mass`), the Sidewinder's, the scatter probe's building
  list (in the terrain's units), `camera.rs` `update_nearest` with a gone body, the selection pointer (catalog radius,
  drawn on a gone body), and the props', weapon's and hero's light probe (`viltrumite/light.rs` builds its body frame with
  `shape` and `from_shape`, not `drawn_shape` / `from_drawn`: on a scaled body the weapon in hand is drawn flat).
