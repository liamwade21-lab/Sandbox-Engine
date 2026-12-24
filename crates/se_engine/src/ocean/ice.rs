//! The same body-fixed fracture cells as planet.wesl. The Rapier mask
//! samples cell centres without the sub-cell bevel noise. Compression
//! and drift matter only in pack ice, not on a continuous frozen sheet.

mod fracture;
pub(crate) use fracture::Fractures;
pub(super) use fracture::MAX;
use super::{DVec3, IVec3, Vec3, smooth};

#[derive(Clone, Copy, Debug)]
pub(crate) struct Cover {
    pub fraction: f32,
    pub drift: DVec3,
    /// Ratio of porous solid density to the parent liquid density.
    pub submerged_fraction: f32,
}

impl Default for Cover {
    fn default() -> Self {
        Self { fraction: 0., drift: DVec3::ZERO, submerged_fraction: 0.90 }
    }
}

fn hash(p: IVec3) -> f32 {
    let mut h = (p.x as u32).wrapping_mul(0x8da6b343)
        ^ (p.y as u32).wrapping_mul(0xd8163841)
        ^ (p.z as u32).wrapping_mul(0xcb1ab31f);
    h = (h ^ (h >> 16)).wrapping_mul(0x7feb352d);
    h = (h ^ (h >> 15)).wrapping_mul(0x846ca68b);
    ((h ^ (h >> 16)) as f32) * (1.0 / u32::MAX as f32)
}

// Multi-scale bending of the ice leads, shared with ocean_field.wesl.
// One field in 3D, periodic over 32 metres, deforms the coarser random
// plate cells. Integer harmonics match on both sides of a floating wrap.
fn deform(space: Vec3) -> Vec3 {
    use bevy::math::Vec3Swizzles;
    let p = space - (space * 0.03125).floor() * 32.;
    let phase = (2.0 * p.yzx() + p.zxy() - p) * (std::f32::consts::TAU / 32.);
    let sin = |v: Vec3| Vec3::new(v.x.sin(), v.y.sin(), v.z.sin());
    space + sin(phase) * 1.18 + sin(2. * phase.yzx() + phase) * 0.48
        + sin(5. * phase.zxy() - phase.yzx()) * 0.16
}

impl Cover {
    pub(super) fn from_liquid(l: super::Liquid, drift: DVec3) -> Self {
        // A floating slab displaces its own mass. Use the carrier density
        // at this location, allowing a modest gas fraction in older pack.
        // Methane and ethane need entrained gas for buoyancy in some
        // mixtures. The nonaqueous solid ratios are effective estimates.
        let water = (917.0 - 17.0 * l.ice) / l.density_kg_m3.max(1.0);
        let mixed = water * l.water + 0.929 * l.hydrocarbon
            + 0.904 * (1.0 - l.water - l.hydrocarbon).max(0.);
        Self { fraction: l.ice, drift, submerged_fraction: mixed.clamp(0.84, 0.94) }
    }

    // Freeboard relative to the liquid datum. A metre of consolidated
    // ice projects roughly a decimetre above the supporting liquid.
    pub fn freeboard(self) -> f32 {
        0.014 + 0.116 * self.fraction * self.fraction
    }

    pub fn thickness(self) -> f32 {
        self.freeboard() / (1. - self.submerged_fraction)
    }

    pub fn solid(self, p: DVec3) -> bool {
        if self.fraction >= 0.935 { return true; }
        if self.fraction <= 0.0 { return false; }
        let q = deform((p - self.drift).rem_euclid(DVec3::splat(16384.)).as_vec3()) * 0.0625;
        let cell = q.floor().as_ivec3();
        let local = q - q.floor();
        let shift = IVec3::new(41, 139, 379);
        let mut d1 = f32::MAX;
        let mut d2 = f32::MAX;
        let mut a = Vec3::ZERO;
        let mut b = Vec3::ZERO;
        let mut nearest = IVec3::ZERO;
        for z in -1..=1 {
            for y in -1..=1 {
                for x in -1..=1 {
                    let offset = IVec3::new(x, y, z);
                    let key = (cell + offset) & IVec3::splat(1023);
                    let centre = Vec3::new(hash(key), hash(key + shift), hash(key - shift)) * 0.72 + Vec3::splat(0.14);
                    let delta = offset.as_vec3() + centre - local;
                    let r2 = delta.length_squared();
                    if r2 < d1 {
                        (d1, d2) = (r2, d1);
                        (a, b) = (delta, a);
                        nearest = key;
                    } else if r2 < d2 {
                        d2 = r2;
                        b = delta;
                    }
                }
            }
        }
        let d = (d2 - d1) * 8. / (b - a).length().max(0.001);
        let frozen = smooth(0.78, 0.985, self.fraction);
        let opening = (1. - frozen) * (0.18 + 1.57 * (1. - self.fraction));
        // Only carry weight on a solid plate. The fractured translucent
        // fringe is too thin. Keep the pressure ridges of a joined sheet.
        let rank = hash(nearest + shift * 2);
        self.fraction > rank * 0.75 + 0.09 && d > opening
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draft_displaces_the_mass_of_the_floating_slab() {
        for (rho, water, hc) in [(998., 1., 0.), (1028., 1., 0.), (476., 0., 1.), (821., 0.2, 0.)] {
            let liquid = super::super::Liquid { ice: 1., density_kg_m3: rho, water, hydrocarbon: hc, ..Default::default() };
            let cover = Cover::from_liquid(liquid, DVec3::ZERO);
            let draft = cover.thickness() - cover.freeboard();
            let lifted = draft * rho;
            let mass = cover.thickness() * cover.submerged_fraction * rho;
            assert!((lifted - mass).abs() < 0.0005);
            assert!(draft > 0.67 && draft < 2.1);
        }
    }

    #[test]
    fn ice_edges_bend_without_opening_a_wrap_seam() {
        let p = Vec3::new(32., -7., 0.25);
        let shift = Vec3::new(32., -64., 96.);
        assert!((deform(p + shift) - deform(p) - shift).length() < 2e-5);
        assert!((deform(p - Vec3::X * 0.0001) - deform(p)).length() < 0.001);
        let bend = deform(p + Vec3::X * 7.) - deform(p) - Vec3::X * 7.;
        assert!(bend.length() > 0.35);
    }

    #[test]
    fn cells_have_no_wrap_seam_and_follow_the_current() {
        let shift = DVec3::new(-0.42, 2.3, 1.);
        let ice = Cover { fraction: 0.62, ..Default::default() };
        let moved = Cover { drift: shift, ..ice };
        let mut hits = 0;
        for i in -500..500 {
            let p = DVec3::new(i as f64 * 2.8, -6_371_002.213, 18231.63);
            let solid = ice.solid(p);
            hits += solid as i32;
            assert_eq!(moved.solid(p + shift), solid);
            assert_eq!(ice.solid(p + DVec3::Z * 16384.), solid);
            if solid {
                assert!(Cover { fraction: 0.79, ..ice }.solid(p));
            }
        }
        assert!((250..800).contains(&hits), "{hits}");
        assert!(Cover { fraction: 1., ..ice }.solid(DVec3::ZERO));
        assert!(!Cover::default().solid(DVec3::ZERO));
    }
}
