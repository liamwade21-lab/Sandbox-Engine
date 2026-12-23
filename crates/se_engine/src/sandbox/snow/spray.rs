//! A small, shared pool of loose snow. Positions stay on the body while
//! the camera and the local collision frame move. The grains use the same
//! light, projection and depth test as props, including in third person.

use super::*;
use crate::sandbox::{assets::GmodAssets, light::{PropLight, PropMaterial}};
use crate::universe::ScaledSpace;
use std::collections::VecDeque;

const LIMIT: usize = 96;

struct Grain {
    origin: DVec3,
    velocity: Vec3,
    down: Vec3,
    size: f32,
    age: f32,
    life: f32,
}

impl Grain {
    fn position(&self) -> DVec3 {
        self.origin + ((self.velocity + self.down * (0.5 * self.age)) * self.age).as_dvec3()
    }
}

#[derive(Default)]
pub(crate) struct Spray {
    body: Option<ObjectRef>,
    grains: VecDeque<Grain>,
    seed: u32,
}

impl Spray {
    pub(crate) fn active(&self) -> bool {
        !self.grains.is_empty()
    }

    /// A burst at a confirmed contact, in body metres. A large support
    /// displaces the grains around its rim. Use a private random stream.
    pub(crate) fn kick(&mut self, surface: SnowSurface, at: DVec3, radius: f32, strength: f32, gravity: f32) {
        if strength < 0.10 {
            return;
        }
        if self.body != Some(surface.body) {
            self.body = Some(surface.body);
            self.grains.clear();
        }
        let up = (at / (surface.shape * surface.shape)).normalize_or(DVec3::Y).as_vec3();
        let x = up.any_orthonormal_vector();
        let y = up.cross(x);
        let g = gravity.clamp(0.01, 1000.0);
        let energy = strength.min(2.5);
        let count = (3.0 + 13.0 * energy) as usize;
        let mut rand = || {
            self.seed = self.seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (self.seed >> 8) as f32 * (1.0 / 16777216.0)
        };
        for _ in 0..count {
            let (s, c) = (rand() * std::f32::consts::TAU).sin_cos();
            let out = x * s + y * c;
            let start = out * radius * (0.69 + 0.48 * rand()) + up * 0.013;
            let vertical = (0.48 + 1.65 * rand()) * energy.sqrt();
            let velocity = out * ((0.24 + 1.45 * rand()) * energy) + up * vertical;
            let size = (0.002 + 0.010 * rand().powi(2)) * (0.65 + energy * 0.54);
            if self.grains.len() == LIMIT {
                self.grains.pop_front();
            }
            self.grains.push_back(Grain {
                origin: at + start.as_dvec3(), velocity, down: -up * g,
                size, life: (2.0 * vertical / g).min(1.6), age: 0.0,
            });
        }
    }
}

#[derive(Component)]
pub(crate) struct Slot(usize);

#[derive(Default)]
pub(crate) struct Pool {
    made: bool,
    visible: bool,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render(
    mut commands: Commands,
    mut sb: ResMut<Sandbox>,
    time: Res<Time<Real>>,
    cam: Res<FlyCamera>,
    space: Res<ScaledSpace>,
    bodies: Query<&SystemBody>,
    light: Res<PropLight>,
    mut assets: ResMut<GmodAssets>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<PropMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut pool: Local<Pool>,
    mut slots: Query<(&Slot, &mut Transform, &mut Visibility)>,
) {
    let spray = &mut sb.spray;
    if !spray.active() && !pool.visible {
        return;
    }
    let dt = time.delta_secs().min(0.1);
    spray.grains.retain_mut(|g| {
        g.age += dt;
        g.age < g.life
    });
    if !pool.made && spray.active() {
        let mesh = meshes.add(Sphere::new(1.0).mesh().ico(0).expect("zero subdivisions"));
        let material = materials.add(PropMaterial {
            frame: light.frame.clone(), light: light.light.clone(),
            diffuse: assets.white(&mut images), tint: Vec4::new(0.86, 0.92, 1.0, 0.0), glow: Vec4::ZERO,
        });
        for i in 0..LIMIT {
            commands.spawn((Slot(i), Mesh3d(mesh.clone()), MeshMaterial3d(material.clone()), Visibility::Hidden));
        }
        pool.made = true;
    }
    let body = bodies.iter().find(|b| Some(b.obj) == spray.body);
    let frame = body.map(|b| (b.orient, b.orient.inverse() * cam.pos.delta_m(b.pos), space.factor(b.pos.delta_m(cam.pos).length())));
    pool.visible = false;
    for (slot, mut tf, mut vis) in &mut slots {
        let pose = frame.and_then(|(rot, eye, scale)| {
            let g = spray.grains.get(slot.0)?;
            let p = g.position() - eye;
            if p.length_squared() > 55.0 * 55.0 {
                return None;
            }
            let fade = ((1.0 - g.age / g.life) * 3.0).min(1.0);
            Some(Transform {
                translation: (rot * p * scale).as_vec3(),
                rotation: Quat::from_rotation_z(slot.0 as f32 * 2.4 + g.age * 8.0),
                scale: Vec3::new(1.0, 0.66, 0.81) * (g.size * scale as f32 * fade),
            })
        });
        let show = if let Some(pose) = pose {
            pool.visible = true;
            *tf = pose;
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
        if *vis != show {
            *vis = show;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snow_spray_stays_bounded_falls_under_local_gravity_and_cannot_follow_to_another_body() {
        let (t, centre) = crate::terrain::snow::test_patch(1.0);
        let mut s = SnowSurface { body: ObjectRef::Body(3), shape: DVec3::ONE, terrain: &t };
        let mut spray = Spray::default();
        for _ in 0..50 {
            spray.kick(s, centre, 0.25, 1.5, 9.81);
        }
        assert_eq!(spray.grains.len(), LIMIT);
        for g in &mut spray.grains {
            g.age = g.life * 0.5;
            assert!((g.position() - g.origin).dot(centre.normalize()) > 0.0);
            g.age = g.life;
            assert!((g.position() - g.origin).dot(centre.normalize()).abs() < 0.00001);
        }
        s.body = ObjectRef::Body(5);
        spray.kick(s, centre, 0.1, 0.8, 0.12);
        assert!(spray.grains.len() < LIMIT);
        assert!(spray.grains.iter().all(|g| g.life >= 1.5));
    }
}
