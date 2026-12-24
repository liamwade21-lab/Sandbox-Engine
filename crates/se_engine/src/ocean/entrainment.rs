//! Short submerged gas trails. Each track belongs to one continuous wet
//! chord of a hitscan ray. The free surface never receives a pressure
//! impulse from a shot which stays entirely beneath it.
use super::{DVec3, Impact, Liquid, ObjectRef, smooth};

pub(crate) const LIMIT: usize = 16;

/// Integrate form drag plus the viscous tail along the submerged path.
/// dv/dx = −k v − 6 π μ r / m, clipped at zero. Use the same solution
/// for game impulse, the limits of the trail and travel time to each bubble.
#[derive(Clone, Copy)]
pub(crate) struct Resistance {
    k: f32,
    tail: f32,
}

impl Resistance {
    pub(crate) fn new(rho: f32, mu: f32, radius: f32, mass: f32) -> Self {
        let area = std::f32::consts::PI * radius * radius;
        let k = (0.5 * rho * 0.48 * area / mass).max(1e-8);
        let tail = 6.0 * std::f32::consts::PI * mu * radius / (mass * k);
        Self { k, tail }
    }

    pub(crate) fn speed(self, speed: f32, length: f32) -> f32 {
        (speed + (speed + self.tail) * (-self.k * length.max(0.)).exp_m1()).max(0.)
    }

    fn distance(self, speed: f32, stop: f32) -> f32 {
        (((speed - stop).max(0.) / (stop + self.tail)).ln_1p() / self.k).max(0.)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Trail {
    pub(super) body: ObjectRef,
    pub(super) origin: DVec3,
    pub(super) direction: DVec3,
    pub(super) current: DVec3,
    pub(super) speed: f32,
    pub(super) length: f32,
    pub(super) width: f32,
    pub(super) strength: f32,
    pub(super) start_depth: f32,
    pub(super) end_depth: f32,
    pub(super) rate: f32,
    pub(super) tail: f32,
    pub(super) lifetime: f32,
}

impl Trail {
    pub(crate) fn new(
        source: Impact, drag: Resistance, current: DVec3, liquid: Liquid, depth: f32,
        pressure: f32, length: f32,
    ) -> Option<Self> {
        let speed = source.velocity.length() as f32;
        if length < 0.015 || !length.is_finite() || !speed.is_finite() || speed < 1. { return None; }
        let rho = liquid.density_kg_m3.max(1.);
        let radius = source.radius_m;
        let sigma = liquid.tension_n_m.max(1e-4);
        let oh = liquid.viscosity_pa_s / (rho * sigma * radius).sqrt();
        // A chord entering from the air can entrain gas below cavitation
        // speed. A deep chord cannot. Approximate the onset by unit
        // cavitation number including a surface tension term. Vapor fraction
        // bounds the pressure deficit near boiling. This is an optical
        // estimate of nucleated gas, not a resolved vapour cavity.
        let carried = (1. - smooth(0.005, 0.042, depth))
            * smooth(0.001, 0.24, liquid.air_kg_m3);
        let head = (pressure - liquid.pressure_pa * liquid.vapor).max(0.) + 2. * sigma / radius;
        let critical = ((2. * head / rho).sqrt() * (1. - 0.69 * carried)).max(1.2);
        let span = length.min(drag.distance(speed, critical));
        if span <= 0.015 { return None; }
        let excess = (speed / critical - 1.).max(0.);
        let strength = (1. - liquid.ice) * smooth(0.01, 2.6, excess)
            * smooth(0.015, 0.18, span) / (1. + 5. * oh);
        if !strength.is_finite() || strength < 0.006 { return None; }
        let width = radius * (1. + 1.14 * excess.sqrt()).min(12.);
        let direction = source.velocity.normalize();
        let vertical = direction.dot(source.point.normalize_or(DVec3::Y)) as f32;
        Some(Self {
            body: source.body, origin: source.point, direction, current, speed, length: span,
            width, strength, start_depth: depth.max(0.),
            end_depth: (depth - span * vertical).max(0.),
            rate: drag.k, tail: drag.tail,
            // Air entrained from a free surface lingers. Nuclei in a
            // submerged wake compress and fade much sooner.
            lifetime: (0.37 + 0.61 * carried + 0.14 * strength)
                * (101325. / pressure.max(250.)).sqrt().clamp(0.35, 1.6),
        })
    }

    pub(crate) fn span(self) -> f32 { self.length }

    pub(crate) fn set_end_depth(&mut self, depth: f32) { self.end_depth = depth.max(0.); }

    pub(crate) fn emit(self, output: &mut Vec<Self>) {
        if output.len() < LIMIT { output.push(self); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::Kind;

    fn shot(speed: f64, depth: f32, length: f32, p: f32, l: Liquid) -> Option<Trail> {
        let e = Impact {
            kind: Kind::Shot, point: DVec3::Y * 1.1e7, body: ObjectRef::Body(3),
            velocity: DVec3::NEG_Y * speed, mass_kg: 0.008, radius_m: 0.0045,
        };
        let drag = Resistance::new(l.density_kg_m3, l.viscosity_pa_s, e.radius_m, e.mass_kg);
        Trail::new(e, drag, DVec3::ZERO, l, depth, p, length)
    }

    #[test]
    fn gas_release_respects_solids_pressure_and_viscous_loss() {
        let liquid = Liquid::default();
        let deep = shot(275., 4., 40., 140000., liquid).unwrap();
        let short = shot(275., 4., 0.28, 140000., liquid).unwrap();
        assert_eq!(short.length, 0.28);
        assert!(deep.length > short.length && deep.length < 4.);
        assert!(deep.end_depth > deep.start_depth);
        assert!(shot(275., 4., 40., 2e6, liquid).unwrap().length < deep.length);
        assert!(shot(7., 4., 40., 140000., liquid).is_none());
        let carried = shot(275., 0., 40., 101325., liquid).unwrap();
        assert!(carried.length > deep.length && carried.lifetime > deep.lifetime);
        let slow = shot(275., 4., 40., 140000., Liquid { viscosity_pa_s: 0.53, ..liquid }).unwrap();
        assert!(slow.strength < deep.strength && slow.length < deep.length);
        assert!(shot(275., 4., 40., 140000., Liquid { ice: 1., ..liquid }).is_none());
        let mut many = Vec::new();
        for _ in 0..100 { deep.emit(&mut many); }
        assert_eq!(many.len(), LIMIT);
    }

    #[test]
    fn gas_cutoff_inverts_the_actual_drag_law() {
        for mu in [1e-5, 0.001, 1., 40.] {
            let drag = Resistance::new(930., mu, 0.005, 0.012);
            for speed in [5., 40., 200., 350.] {
                let span = drag.distance(speed, 4.);
                assert!((drag.speed(speed, span) - 4.).abs() < 0.0001);
            }
        }
    }
}
