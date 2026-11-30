// The light on the sandbox's props, the weapon in the player's hands and the Skate 3 mod's skater (sandbox_prop.wesl,
// sandbox_viewmodel.wesl, skate_skater.wesl): one function, so the three can't drift apart. A surface lit as the ground is
// (ground_light.wesl `lit_surface`) from the light worked out at the player's place this frame (hero_light.wesl writes it
// before the main pass: daylight, cloud shadow, night, haze). Like the other shared modules this one has no bindings: the
// caller passes what it reads from its own. It takes the frame record's three values, never the record: that holds arrays,
// and a record passed by value is copied whole for every pixel.

import super::ground_light::{PointLight, lit_surface};
import super::hero_frame::HeroLight;

// The lit colour of a surface of `albedo` facing `n`. `light`: the light record (`HeroLight`); `sun_dir`, `up_dir`, `town`:
// the frame record's `light.sun_dir.xyz`, `up.xyz` and `town.rgb` (`HeroFrame`); `glow`: x light of its own, as a share of
// full daylight on white (a muzzle flash, a beam, a screen), z the least that daylight counts as.
fn sandbox_lit(light: HeroLight, sun_dir: vec3<f32>, up_dir: vec3<f32>, town: vec3<f32>, glow: vec4<f32>, albedo: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    let pl = PointLight(light.sun.rgb, light.sky.rgb, light.flat_e.rgb, light.haze_t.rgb, light.haze_a.rgb);
    var c = lit_surface(pl, normalize(sun_dir), albedo, n, normalize(up_dir), 0.0, 0.0);
    // By night the street lamps light it from above, as they do the road, the cars and the hero (hero.wesl).
    let up = normalize(up_dir);
    let night = 1.0 - smoothstep(-0.12, 0.03, dot(up, normalize(sun_dir)));
    c += albedo * town * night * (0.25 + 0.2 * max(dot(n, up), 0.0));
    // (Its own light, in the ground's scale: the Sun's light on a white ground facing it, times the share asked for.)
    if glow.x > 0.0 {
        let day = max(max(light.sun.r, light.sun.g), max(light.sun.b, 1.0e-6));
        c += albedo * (glow.x * max(day, glow.z) / 3.14159);
    }
    return c;
}
