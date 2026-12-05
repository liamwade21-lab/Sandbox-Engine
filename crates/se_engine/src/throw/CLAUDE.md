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
- Every override ends when the active star system changes to another one (or to none) or a catalog record is changed
  in place (`Catalog::edits()`; `end_overrides`). Not on `revision()`: it changes whenever records are only added (the
  procedural stars round the camera, every few seconds while it moves, and at start-up), and a record's index never moves,
  so an override still names the same body. The first system of a run is not a change either: a script's first commands
  may set overrides. (architecture-throw.md B2/B3 still say `revision()`: the orchestrator's to settle.)
- The dev command (it stays in the game): `throw override NAME scale S`, `ramp S0 S1 SECS` (the scale going from S0 to S1
  over that many real seconds, then holding: a size that changes every frame), `offset X Y Z` (km from the orbit's place),
  `gone`, `star LUM_SUNS TEMP_K`, `throw override off`. Arms for one body add up (a scale replaces a ramp). A command
  with bad arguments is refused before anything is set. The log says `throw: override ...`. `throw camera` logs where the
  camera is on the nearest body to the centimetre (for round trips of size).

## Who honours it (keep this list current)

- Gone: `update_projected_size` sets its `px_radius` to 0, so everything shown by size on screen hides by itself (the
  ground, sea and clouds, the sky shell, the star sphere, rings, models). Besides that it is skipped by the lighting (a
  gone star lights nothing; a gone planet reflects nothing; the ships', the hero's and the sandbox's light too), the star
  and point sprites (the glare), the lens flares and the corona, the star tint's occluders, eclipses (`eclipse.rs`,
  terrain's `update_eclipses`), the markers, labels and orbit lines, the selection pointer, `update_nearest`, the
  scatter, the volumetric clouds, the aurora, `keep_camera_above_ground`, the ship's camera, ship and hero gravity (a gone
  body is not in their lists: the hero attached to it goes on in free fall), the orbital stations and traffic (hidden,
  and none to or from it), and the sandbox (the player on a gone body is put in free flight where he was). Go To, Land,
  Center and Horizon to a gone body are refused with a centre message.
- Scale: what was built once from the catalog radius is drawn `scale()` times about the body's centre. The ground's
  nodes, cloud shells and sea (`terrain.rs` placement and `update_node_transforms`: position by `to_drawn`, `MeterScale`
  by `drawn_shape`), body models (`BodyAttached::model_m`), the aurora, the scatter (its body matrix and pages), the
  volumetric clouds (`sphere_from_world`), a star's corona (`MeterScale` by `drawn_shape`, written only on a change),
  the hero's and the sandbox's light record (`viltrumite/light.rs` `body_light`: `drawn_shape`). The shaders work in the
  node's own units and take the size from the model matrix, so depth is true and the atmosphere, geomorph and haze stay
  right without shader changes. The sky shell follows `radius_m` by itself.
- Buildings and trees are drawn at their own true size on the scaled ground (the scatter's instances carry metres), so
  the probe's list (`scatter/probe.rs`) is in the drawn body frame. A list comes back 3-5 frames after its ask, and a
  planet growing over 20 s moves its ground tens of km a second: `BuildingProbe::list_on(b)` carries the feet from the
  size of the ask (`list_drawn`) to the size now. The sandbox's and the hero's solids take it so.
- The camera, LOD and culling go the other way: the camera into the terrain's units by `from_drawn`.
- Heights: `Terrain`'s heights (`surface_height`, `ground_height`, `surface_sample`) stay in catalog metres. Code that
  adds them to the drawn radius scales them (`ship::ground_on` by `radius / Terrain::radius`, which also serves the
  sandbox, the hero and the Sidewinder; `keep_camera_above_ground` and Land by `scale()`).
- Place and size now: camera follow, Go To, Land, Track, the mouse's orbit and zoom round the pivot, Shift+F / Shift+R
  and the dev commands `surface`, `bodypos`, `look`, `orbit`, `bind` take the target from its `SystemBody` while any
  override is set (`camera.rs` `target_now`; with none, the ephemeris exactly as before). The selection pointer too
  (`overlay.rs`). Stations and traffic follow the planet's place (they never scale).
- Star light: `system::star_light` (the planets' lighting, the ships', the hero's and sandbox's free light), the lens
  flare's brightness, the star's own sprite and its sphere: those two are redrawn only when the light differs from what
  they SHOW by over 2 % of luminosity or 1 % of temperature (`StarLight::differs_visibly`, `star_redraw`; the log says
  `throw: the sprite of ... redrawn`), so a light that changes every frame rewrites them rarely.
- Rings do not scale (`rings3d.rs` keeps the catalog radius as its unit) but the planet's shadow on them is the planet
  as drawn: `rings.wesl` takes `params.w` (the drawn radius over the catalog's, 1 without an override), `rings3d.rs`
  `u.planet.x/y` the drawn radius.
- Mass: `ship::body_mass_now` (ship gravity, the hero's, the sandbox, the ship trajectories); the info panel shows the
  override's radius and mass.
- A free camera near a body whose size changes is carried with it (`carry_camera_with_scale`, which runs before
  `update_bodies` so it sees the old size and the new): over the same place of the ground, as many METRES over it as
  before, so a round trip of sizes brings it back (in proportion it was floored at 1.5 m on a small planet and came back
  higher). `agl` and the walker are put on the ground by their own code.
- The sandbox's walker (`sandbox/mod.rs` `resize_world`, `world.rs` `SandboxWorld::resize`): when the body's drawn
  ellipsoid differs from the one his world stands on (`Sandbox::world_drawn`), the frame's anchor goes to its own place on
  the body as drawn now, and he, the props and the ground field (and a field being sampled: `Build::cell`) are carried by
  the same map about it, each keeping its height over the ground in metres. On a body that keeps its shape that map is a
  plain scale about the anchor, so his direction from the centre (latitude and longitude) is kept exactly and the anchor
  stays by him. A waiting set-down (`Pending::drawn`) is carried the same way. `sbx where` logs his place to 9 decimals.

## Gotchas

- With the resource empty nothing may change: same pictures bit for bit. `scale()` is then exactly 1, and every scaled
  expression multiplies or divides by it (exact), never re-associates. Gone is a plain bool on `SystemBody`; lookups in
  the resource only happen while it is not empty (`BodyOverrides::get` does not hash an empty map).
- Never write a material or mesh every frame for an override: the sprite and sphere remember what they show
  (`BodySprite::shown`, `StarSphere::shown_teff`) and are written only on a visible change. Careful with `if let (Some(a),
  Some(m)) = (want, assets.get_mut(..))`: the tuple calls `get_mut` every frame and marks the asset changed.
- A size change moves the ground fast: 0.9 of Earth is 637 km lower, and a 20-second ramp from 0.9 to 1.1 moves it 64 km
  a second. Anything kept in body-frame metres across frames (the walker's frame, a waiting set-down, the probe's list,
  the hero's `Frame::Attached` place) must be carried with the size, or it ends far over or under the ground.
- The camera's `Follow` stores where its target was last frame. `Follow::new` takes the ephemeris (the orbit's place);
  `Follow::at` takes a place you give it. Binding to a body moved by an override must use `Follow::at` with its
  `SystemBody` place, or the first frame jumps by the override's offset (`camera.rs` does; see "Not honoured yet").
- Not honoured yet (files outside this work): the Viltrumite hero walking or attached on a planet whose size changes
  (`Frame::Attached` keeps body-frame metres: he ends over or under the ground; his light and gravity follow), the Skate 3
  mod's own ground on a resizing planet (it is told `ground_moved`, but its collision is remade off-thread, too slow for
  a ramp), the Sidewinder (`sidewinder/pilot.rs`: star heat and gravity read gone stars and catalog masses), a camera bound
  by `hud.rs`, `session.rs`, `scripting.rs` or `viltrumite/mod.rs` (they use `Follow::new`: one frame's jump by the
  override's offset), script waypoints on a body (`waypoints.rs`, the ephemeris), the corona's colour under a star
  light (the catalog's temperature), the moons' eclipses on a scaled planet's flat rings (in catalog radii).
