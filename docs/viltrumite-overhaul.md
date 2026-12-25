# Viltrumite overhaul: work log (started 2026-12-25)

The user's brief: a generational upgrade of the mod's effects, sound, animation and camera. At least five refinement passes, each
playtested with pictures and sound measurements. Keep the gameplay, stay fast at 3440 x 1440 (RTX 5080).

**To resume:** read this file, then `crates/se_engine/src/viltrumite/CLAUDE.md`. The version before is commit 3085cf0; to compare, build it, and
give its exe a folder of its own under `.optimize/scratch` with its own `assets/shaders` beside it (an old exe can't read the new shaders).

## What was weak (baseline 1.9.0)

* Sonic boom: one flat white ring sprite, 25 m, growing at 32 m/s. The cone: six flat bands.
* Trails: none under 5,000 K. An ordinary flight leaves nothing in the sky.
* Nothing bends the air. No motion blur. Speed lines are straight 2D lines drawn by the interface.
* Craters look like a pile of rock, not a hole. No flying debris. Dust is 16-64 sprites.
* Camera shake is two sine waves. No lag, no roll, no weight. His body never banks in flight.
* Sound: four loops and dry one-shots, no space, no echo, no layers.

## Plan

1. `hero film` test recorder (a picture every n frames).
2. `aero.rs`, `hero_aero.wesl`: raymarched vapour (cone, boom rings), contrails (twin vortices that wobble and break into rings), wind
   streaks in the world, plasma. `hero_refract.wesl`: shock fronts that bend the scene, motion blur from the depth.
3. `debris.rs`, `hero_debris.wesl`: lit rock chunks thrown and bouncing; craters with cracks, a real bowl, a heat glow; layered dust.
4. `feel.rs`: camera weight (lag, roll, noise shake, kicks). Banking, braking and float in the animation. Cape flutter.
5. `synth/`: a live stereo mixer: wind made from noise by speed, Mach and density; layered booms and impacts with echoes.
6. The world answers: trees bend, clouds part, windows break, ground dust under a low pass.

## Log
* 2026-12-25, what was built: `film` recorder (`film.rs`, `.optimize/bench/hero_vfx.sh`, `sheet.py`);
  `aero.rs` + `hero_aero*.wesl`, `hero_refract.wesl`; `feel.rs` (camera spring, noise shake, banking, flare, float, cape flap);
  `synth.rs` + `roar.rs` (live sound; `hero_mix.py` draws its spectrogram); `terrain/pits.rs` + `pits.wesl` (craters are real holes, in
  the ground, the plants and every height); `debris.rs` + `hero_debris.wesl`; dust, crater decal and heat glow rewritten in `hero_fx.wesl`.
* Pass 1 (boom, first look): vapour cone hid him, rings began ahead of him, colour fringes too strong. Fixed.
* Pass 2: cone cleared round the line of sight, thinner, breaks into arcs in steady flight; two-strand trail.
* Pass 3: camera hangs on a spring; the launch tears him away from it. Wind was all bass and drowned the boom: moved up, turned down.
* Pass 4 (impacts): real craters. The stones were drawn inside out (left-handed frame), so they looked like dark tents. Fixed; the lip's slabs are
  now plates of the ground with its turf on top and its own soil on their sides. Cracks jagged and thin, with hairlines. Grass goes with the hole.
* Pass 5 (dust): the sprite's own outline showed as hard edges; now each puff is worn by 3D noise. Thinner in front of him.
* Pass 6 (clap, charged punch): the flat white band of vapour on the ground is gone; dust is torn up along the ground as the front passes.
* Pass 7 (super run, dive): no wing-tip trails or steady cone on foot; dust veers off both sides so he stays in view.
* Pass 8 (plasma): fire, not steam. It hides what is behind it, runs from white-hot to orange, and no contrail forms in it.
* Pass 9 (planets): Moon, Mars, sea, snow, city, forest and cloud. Dust takes each ground's own colour. Low passes raise dust and spray.
* Pass 10 (sound): steady wind past Mach 1 turned down and brought back slowly after the boom; what no speaker plays (under 34 Hz) taken off.
* Pass 11 (camera): looking up from the ground he stays in view, seen from low down as he launches.
* Pass 12 (speed): empty vapour and crater pixels skipped; fewer march steps.
* Pass 13 (the user's find): the bending copied parts of him, so he looked doubled past Mach 1. Nothing takes his pixels now; the colour split is
  halved. The plain punch throws the air further and scuffs the ground. Low dust no longer looks darker than the ground it came from.
* Pass 14 (the checker's review): the blur still copied his boots into the ground in the super run; bent trees and parted clouds stayed for good
  when the mod was turned off; on a hillside the crater he walked in was not quite the one drawn; old echoes came back after silence; a hole past
  the 16th could be fallen into but not seen; a grown crater jumped. All fixed. Not tried in the game: giants, time x1000 and a clap on a beach.
* Pass 15 (the user, after playing): the stones trickling down after a hard landing are gone from the sound. A small move of the mouse no longer
  throws him across the view: the camera, his bank and his cape went by the pull of a turn, which grows with his speed (a 2 degree nudge at
  21 km/s moved him 8 degrees; now 0.3 at any speed). The camera backs out of the fire, which also thins out near the lens. Past light, a faint
  version of the ships' warp. On the way: his edges were copied into the bent sky (a red outline), the Sun was drawn twice, and (the checker's find) he was smeared along the star lines; all fixed.
* Pass 16 (the user: the water is loud over an ocean and doesn't fade): the spray under a low pass played as an explosion 18 times a second. It
  jumped in by 17 dB at 30 m up and by 16 dB at 150 m/s, and stayed there. Now it's a wash that goes by his height and speed. Recorded at 250 m/s:
  -50 dB 100 m up, -45 at 31 m, -41 at 20 m, -35 at 10 m, -31 at 4 m; 10 m up it falls to -44 dB at 5 km/s.
* Pass 17 (the user's video): S at speed popped him upright and sat him back, as if he backed up at Mach 18: the mod's `bf_break` clip, and pass
  4's nose-up flare on top. Both out. He slows lying along his way and comes upright only into the hover (`bf_fast_to_idle`).
