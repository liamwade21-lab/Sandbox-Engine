//! Every number of the throw feature's game side that is ours and not Universe Sandbox's, each with its reason. US's own
//! numbers live in `se_core::usim`.

/// How many collisions may run at once (the spec's Summary and "The click": a fifth target is refused).
pub const MAX_COLLISIONS: usize = 4;

/// The message a fifth target gets (the spec's "The click").
pub const FIFTH_REFUSED: &str = "Four collisions are running. Reset one first.";

/// A thrown body starts this many of its own radii ahead of the camera, on the line to the aimed point (the spec's
/// "The click": far enough that the camera is never inside it, near enough to start where the player looks).
pub const SPAWN_RADII: f64 = 3.0;

/// A throw from the camera must start clear of what it is aimed at: [`SPAWN_RADII`] ahead of the camera, the body may
/// not touch the target, lie inside it or beyond the aimed point. A refused throw says how far to back away: to where its
/// start is this many of its own radii clear of the target (one: room to see it start).
pub const SPAWN_CLEAR_RADII: f64 = 1.0;

/// A thrown body or a fragment that is unbound from the collision's main body, moving away from it and further than
/// this many of its radii is removed from its world (the spec's "Reset, and the end of a collision": a miss stops
/// costing). Moving away matters: a rock thrown from further than this and still on its way in is not a miss.
pub const FAR_RADII: f64 = 1000.0;

/// The ranges every `throw` number is checked against (refused outside them, so no number the physics cannot hold ever
/// reaches a world): a thrown body's diameter (km; a billion km is past any star), its speed (m/s; light's), and its
/// start's distance from the target (m; 1e13 is about 67 AU, past the planets).
pub const MAX_DIAMETER_KM: f64 = 1.0e9;
pub const MAX_SPEED_MS: f64 = 299_792_458.0;
pub const MAX_PLACE_M: f64 = 1.0e13;

/// A gas fragment's stand-in is a dot at most this many pixels in radius (4 px wide) until the real look draws puffs
/// (P8): at their true size, opaque, a few dozen clouds of 16,000-31,000 km covered the screen.
pub const GAS_MAX_PX_RADIUS: f64 = 2.0;

/// The tick count a world's seeds read, in a test run's fixed-frame timing: the collision's frame count times this
/// (about a 60 fps frame's milliseconds), so runs repeat; the wall clock's milliseconds otherwise.
pub const FIXED_TICKS_PER_FRAME: i32 = 16;

/// A fragment at or below this density (kg/m³) is drawn as gas (the brief's split; US's own `IsGas` is below 2,000).
pub const GAS_DENSITY: f64 = 2000.0;

/// The stand-ins' fixed pools (`draw.rs`): made once on the first throw, never grown. Enough for four full collisions:
/// US's fragment budget is 2,048 non-attracting bodies each (`Settings::max_non_attracting`), with room for the
/// attracting ones a collision may carry besides (its thrown bodies and big fragments, `max_attracting` is 64).
pub const THROWN_POOL: usize = MAX_COLLISIONS * 64;
pub const FRAGMENT_POOL: usize = MAX_COLLISIONS * (2048 + 64);

/// A stand-in smaller than this many pixels of radius is drawn this large, so a fragment stays visible (2 px wide).
pub const MIN_PX_RADIUS: f64 = 1.0;

/// The stand-ins' colours (linear, unlit: the port draws no Bevy lights, so a lit material would be black). Grey for
/// what was thrown; a warm orange for fragments, bright enough to show against a sunlit planet.
pub const THROWN_RGB: [f32; 3] = [0.08, 0.08, 0.08];
pub const FRAGMENT_RGB: [f32; 3] = [2.0, 0.6, 0.12];

/// The frame rate passed to the worlds until the game has measured one (US's own `FPSCounter` starts at 60; a 0 or NaN
/// breaks the fragment budget's `FPS / 60`, frag §5.11).
pub const FPS_UNTIL_READING: f32 = 60.0;

/// How much of each new frame's rate goes into the smoothed frame rate the worlds get (about a second's memory at 60
/// fps, as US's `FPSCounter` averages `smoothDeltaTime`).
pub const FPS_SMOOTHING: f32 = 0.05;

/// The same for the speed a collision really runs at (`throw state`).
pub const SPEED_SMOOTHING: f64 = 0.05;

/// The step (s) over which a catalog body's spin is taken from its orientation (`frames::body_spin`): long enough that
/// the Julian date's rounding (about 40 µs) is negligible, short enough for any body spinning slower than once in
/// two minutes (faster spinners are stars, which the core does not make yet).
pub const SPIN_STEP_S: f64 = 60.0;

/// The panel (the spec's "The button and the panel"): its width (logical px, "about 260"), docked to the right edge left
/// of the filters toolbar with this gap.
pub const PANEL_WIDTH: f32 = 260.0;
pub const PANEL_GAP: f32 = 8.0;

/// The panel's rock presets: name and diameter (km). The sizes are the bodies' mean diameters (the Moon's 3,474.8 km is
/// the spec's mock-up's "3,474 km"); "Dwarf planet" is Pluto, the best known.
pub const ROCK_PRESETS: [(&str, f64); 6] =
    [("10 km", 10.0), ("100 km", 100.0), ("Dwarf planet", 2376.6), ("Moon", 3474.8), ("Mars", 6779.0), ("Earth", 12742.0)];

/// The Size and Speed sliders' ranges (the spec: diameter 1 to 40,000 km; speed 0.1 to 1,000 km/s on the slider, a typed
/// value up to light's 299,792 km/s).
pub const SIZE_KM: (f64, f64) = (1.0, 40_000.0);
pub const SPEED_SLIDER_KMS: (f64, f64) = (0.1, 1000.0);
pub const SPEED_TYPED_MAX_KMS: f64 = 299_792.0;

/// A refusal of the click (a fifth target, a star) stays in the panel this many real seconds (the spec: "for a few
/// seconds").
pub const MESSAGE_SECS: f64 = 5.0;

/// A body drawn smaller than this radius (logical px) is aimed at by its marker, not its disc (the spec's "Aiming": "3 px
/// or more" are hit as ellipsoids)...
pub const SOLID_MIN_PX: f64 = 3.0;
/// ... within this distance of the cursor (logical px: `overlay.rs` `pick_on_click`'s 14).
pub const MARKER_PICK_PX: f32 = 14.0;

/// A ray that meets no body but passes within this many radii of one's centre aims past it, at the ray's point nearest
/// the centre (`aim.rs`): out to one radius off the limb, so a throw can be made to miss or to bend down onto it.
pub const BESIDE_RADII: f64 = 2.0;

/// A collision lags (the panel shows the speed it really runs at) when its world is behind the game by more than this
/// many real seconds' worth of the time speed: under it, a frame or two of the clock's normal catching up.
pub const LAG_REAL_S: f64 = 0.5;

/// A body's starting surface temperature when SE has none for it (stars' other bodies, minor bodies): a fast-rotating
/// black body's equilibrium under the star's heating `heat` (L/d², the Sun's luminosity per AU², `BodyLighting::heat`),
/// `(L / (16 π σ d²))^¼` = 278.6 K at 1 AU from the Sun, and never below the cosmic background. A thrown rock gets
/// the same: it is in the same starlight as its target, and US's starting temperature is the equilibrium too.
pub fn equilibrium_temperature(heat: f64) -> f32 {
    (EQUILIBRIUM_AT_1_AU * heat.max(0.0).powf(0.25)).max(BACKGROUND_K) as f32
}

const EQUILIBRIUM_AT_1_AU: f64 = 278.6;
/// The cosmic microwave background (US's `_cmbTemperature`, `Settings::cmb_temperature`).
const BACKGROUND_K: f64 = 2.725;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equilibrium() {
        assert!((equilibrium_temperature(1.0) - 278.6).abs() < 1e-3);
        // Mars at 1.524 AU: about 226 K.
        assert!((equilibrium_temperature(1.0 / (1.524 * 1.524)) - 225.7).abs() < 0.2);
        assert_eq!(equilibrium_temperature(0.0), 2.725);
        assert_eq!(equilibrium_temperature(f64::NAN), 2.725);
    }
}
