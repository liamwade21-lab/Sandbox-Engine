# Sandbox Engine

![A planet in front of a magenta nebula, in Sandbox Engine](docs/media/cover.jpg)

**SpaceEngine rebuilt from the ground up in Rust, with a sandbox and mods built in.** Start on foot on Earth's real
ground with Garry's Mod-style props, physics and weapons, skate it as a Skate 3 skater, climb into Elite Dangerous's
Sidewinder, then fly off into the whole universe.

Unofficial fan project. You need your own copy of
[SpaceEngine](https://store.steampowered.com/app/314650/SpaceEngine/) on Steam to play.

## Download and play

1. Get the latest zip from **[Releases](https://github.com/liamwade21-lab/Sandbox-Engine/releases/latest)**
   (also on [Wadeball's Mod Collection](https://liamwade21-lab.github.io/wadeball-mod-collection/)).
2. Unzip all of it and keep the `assets` folder next to `spaceengine-rs.exe`.
3. Run `spaceengine-rs.exe`. It finds SpaceEngine through Steam by itself, or asks once where `SpaceEngine.exe` is.

You need a Windows PC that can run SpaceEngine.

## What's in it

- **A sandbox on Earth.** Walk on Earth's real ground, spawn thousands of props with real physics, and use the
  crowbar, gravity gun, physics gun, pistol, SMG and shotgun.
- **The whole universe.** Fly from a planet's surface out past moons, stars and nebulae to other galaxies.
- **[Planetary oceans](docs/ocean-rendering.md).** Walk into the surf, dive under a breaking wave or
  skim the water at speed. Wind, gravity, tides and the liquid on each world shape the waves.
- **Clouds and weather.** Fly through 3D clouds and nebulae. Hear distant thunder arrive after the flash and echo off the terrain.
- **Snow.** Boots, props, skate wheels and landing gear leave marks that fill in as fresh snow falls.
- **Alien civilizations.** Inhabited worlds with city lights from orbit and megacities on the ground.
- **Universe Sandbox's collisions.** In free flight, the Universe Sandbox button lets you throw rocks, stars and black
  holes at any planet, moon or star, run by Universe Sandbox's own physics.
- **Mods.** Three come with the game. The [modding guide](crates/se_engine/assets/mods/README.md) explains how to add your own.

<p>
  <img src="docs/media/sandbox.jpg" width="49%" alt="The sandbox: a gravity gun and props on Earth's ground">
  <img src="docs/media/sidewinder.jpg" width="49%" alt="The Sidewinder mod: Elite Dangerous's starter ship parked in a field">
</p>

## Mods

Hold **Q** and open the **Mods** tab.

| Mod | What it is |
|---|---|
| **Viltrumite powers** | Play as Omni-Man: fly past light speed, fall, walk, punch and break things. |
| **Skate 3 physics** | Play as Skate 3's skater anywhere on the planet, with its own physics, tricks, camera and scoring. |
| **Faulcon DeLacy Sidewinder** | Spawn Elite Dangerous's starter ship, press **E** to climb in, and fly it by Elite's rules: boost, supercruise and hyperspace jumps between stars. |

Want to add one? Read **[How to add a mod](crates/se_engine/assets/mods/README.md)**.

## The main keys

| Key | What it does |
|---|---|
| W A S D, mouse | Walk and look |
| Hold **Q** | The spawn menu: props, weapons and mods |
| **V** | Free flight on and off |
| **I** in free flight | Open the selected world's information and choose **Ocean** to see its liquids and tides |
| **Ctrl**, **Space**, **Shift** in water | Dive, rise or swim faster |
| **E** | Pick up a prop; climb into the ship |
| **Z** | Undo the last thing you spawned |
| **B** | Photo mode; in the ship, get out |
| Esc | The main menu |

Every key, feature and command-line option is in **[the full manual](docs/manual.md)**.

## Build it yourself

You need [Rust](https://rustup.rs) (stable, 1.97 or newer) and SpaceEngine 0.991 installed from Steam.

```bash
cargo run --release -p se_engine
```

## More to read

- [The full manual](docs/manual.md): every feature, key and option.
- [How to add a mod](crates/se_engine/assets/mods/README.md).
- [What still differs from SpaceEngine](docs/missing_features.md).
- [What changed lately](PROGRESS.md).

## Credits and licence

Sandbox Engine is free software under the [GNU GPL v3.0](LICENSE). It is not affiliated with or endorsed by
SpaceEngine or Cosmographic Software, Valve, Electronic Arts or Frontier Developments.

- Props, weapons and sounds from Garry's Mod and Half-Life 2 by Valve, and the Omni-Man mod's walking and running
  animations from Garry's Mod's player animations.
- Trees, cars and street props from Megaton Rainfall by Pentadimensional Games.
- The Omni-Man mod's sounds and animations from the GTA V mod "Superman V2.2" by JulioNIB (NIB Mods).
- The Skate 3 skater, animations, data and sounds from Skate 3 by Electronic Arts. The mod is built on the
  [Skate 3 Rust Engine](https://github.com/SK8-ENGINE/skate-3-rust-engine) (GPL-3.0), building on dumbad's and Chasm's
  Skate 3 research.
- The Sidewinder's model, cockpit, animations, screens and sounds from Elite Dangerous by Frontier Developments. Its
  cockpit screens are run by [Ruffle](https://ruffle.rs), the open-source Flash player.
