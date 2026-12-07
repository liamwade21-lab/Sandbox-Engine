//! The body record (port guide §3.2, tier 1), its tags, the body kinds and each kind's default components and tags
//! (arch §3.1, §3.6; frag §3's fragment archetype).
//!
//! One struct per body. What every body has is a plain field named after US's component (`mass.value`,
//! `n_body_member.safe_timestep`); what only some kinds have is an `Option`. Tier-2/3 components are added by their
//! tasks. Built: `StellarState` (stars §3, `stars`), `Atmosphere` and `MagneticField`
//! (therm §3.2, `atmosphere`), `Luminosity` and the `RadiationSource` tag (therm §3.2, `radiation`), `Polytrope` (mat §3.3, §5.9,
//! `materials/polytrope.rs`), `TidalEffects` and `DeformationState` (tidal §3, `tides`), `SurfaceFragmentation` and
//! `SurfaceFragment` (frag §3, `shedding`), `Surface`, `SurfaceMaterial`, `SurfaceCleanup`, `GeostrophicWind` and the
//! surface signals (SI §3.3, STF §3.2, `surface`).

use glam::{DVec3, Quat};

use crate::usim::collide::MajorCollider;
use crate::usim::atmosphere::{Atmosphere, MagneticField};
use crate::usim::create::SurfaceGridSettings;
use crate::usim::explosion::ExplosionFragmentation;
use crate::usim::fragment::{FragmentInfo, InstantiateFragment, Lifetime, TotalFragmentation};
use crate::usim::gravity::Attractor;
use crate::usim::hermite::{NBodyMember, SubstepState};
use crate::usim::ids::{BodyId, KillReason};
use crate::usim::materials::{
    Composition, Constitution, MassRadiusDensityTarget, MaterialBucket, Polytrope, ProfilePoint,
};
use crate::usim::orbit::OrbitalInfo;
use crate::usim::particles::{Expansivity, ParticleComponent};
use crate::usim::radiation::Luminosity;
use crate::usim::shedding::SurfaceFragmentation;
use crate::usim::spin::AngularAcceleration;
use crate::usim::stars::{CelestialStar, StellarState};
use crate::usim::surface::{GeostrophicWind, HeightMaps, Surface, SurfaceCleanup, SurfaceMaterial, SurfaceRequests};
use crate::usim::thermal::{Albedo, Temperature};
use crate::usim::tides::{DeformationState, TidalEffects};

/// The ECS tags a body can carry (arch §3.1, §3.6; port guide §3.2). Components with data are `Option` fields of
/// `Body` instead (`Attractor`, `MajorCollider`, `Snap`, `Crackle`, ...).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tags(u32);

impl Tags {
    /// Feels gravity.
    pub const ATTRACTED: Tags = Tags(1);
    pub const CAN_COLLIDE: Tags = Tags(1 << 1);
    pub const MOMENTUMLESS: Tags = Tags(1 << 2);
    pub const LOCK_POSITION: Tags = Tags(1 << 3);
    /// Its gravity is repulsive.
    pub const INVERTED_GRAVITY: Tags = Tags(1 << 4);
    pub const CAN_FRAGMENT: Tags = Tags(1 << 5);
    pub const HERMITE_4TH_ORDER: Tags = Tags(1 << 6);
    /// Unreachable in practice (arch §7, §9 question 6).
    pub const HERMITE_6TH_ORDER: Tags = Tags(1 << 7);
    pub const HERMITE_8TH_ORDER: Tags = Tags(1 << 8);
    /// Typed particles; excludes `ExpansionSystem` (mat §3.3).
    pub const LOCK_DENSITY: Tags = Tags(1 << 9);
    /// Composition mode (mat §3.3).
    pub const SIMULATE_RADIUS: Tags = Tags(1 << 10);
    /// Signal: compute `TuningFactor` this frame; removed by `SignalRemovalSystem` (mat §3.3).
    pub const DETERMINE_TUNING_FACTOR: Tags = Tags(1 << 11);
    /// `DOTS.BlackHole`, a gate in collisions (coll §3).
    pub const BLACK_HOLE: Tags = Tags(1 << 12);
    /// `GalaxyBlackHole`: `MassFromCompositionJob` skips it (coll §3).
    pub const GALAXY_BLACK_HOLE: Tags = Tags(1 << 13);
    /// `StabilizeDeformation` (tidal §4, §5.7): the next `DeformationSystem` sets the spin-only steady shape, then
    /// removes it. A new celestial has it unless its deformation was given or it is `LOCK_DEFORMATION`.
    pub const STABILIZE_DEFORMATION: Tags = Tags(1 << 14);
    /// `LockDeformation` (tidal §4): the shape is frozen (its `SC` too) and feels no tidal torque.
    pub const LOCK_DEFORMATION: Tags = Tags(1 << 15);
    /// `Textures` (`Body.cs:3256`): managed celestials that are not black holes. The surface eligibility grant needs
    /// it (SI §5.1); fragments never have it.
    pub const TEXTURES: Tags = Tags(1 << 16);
    /// `RadiationSource` (therm §3.2): an emitter of star light, with a `Luminosity`. Emitters receive no star light.
    pub const RADIATION_SOURCE: Tags = Tags(1 << 17);

    pub const fn empty() -> Tags {
        Tags(0)
    }

    pub fn contains(self, other: Tags) -> bool {
        self.0 & other.0 == other.0
    }

    pub fn insert(&mut self, other: Tags) {
        self.0 |= other.0;
    }

    pub fn remove(&mut self, other: Tags) {
        self.0 &= !other.0;
    }

    pub fn set(&mut self, other: Tags, on: bool) {
        if on {
            self.insert(other);
        } else {
            self.remove(other);
        }
    }
}

impl std::ops::BitOr for Tags {
    type Output = Tags;
    fn bitor(self, rhs: Tags) -> Tags {
        Tags(self.0 | rhs.0)
    }
}

/// `ParticleType` (expl §3.2).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ParticleType {
    #[default]
    None,
    Ice,
    Material,
    Collision,
    Dust,
    Star,
    Cloud,
    Fireworks,
    Nova,
    Jet,
    Light,
    Sph,
}

/// `BudgetContext` (expl §3.2; `Body.BudgetType`, default `RingsAndBelts`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BudgetContext {
    #[default]
    RingsAndBelts,
    CollisionFragmentation,
    RocheFragmentation,
    ExplosionFragmentation,
    FrictionFragmentation,
    VolatileFragmentation,
}

/// What a body is, which decides its components and default tags (arch §3.1, §3.6; frag §3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BodyKind {
    /// Planets, moons, stars, black holes (`Celestial != null`), with `TimeStepScalar = 1`.
    Celestial,
    /// A managed particle body of the given type (`TimeStepScalar = 100`, `ParticleCreator.cs:11`).
    Particle(ParticleType),
    /// An ECS-spawned fragment (`EntityTypeFactory.CreateFragment`): no managed body until `InstantiateFragmentSystem`.
    Fragment,
    /// Any other managed body that is neither celestial nor particle.
    Other,
    /// A body that only shines (`light-only-suns.md` §3.1; port guide §9.6): `Position`, `Mass`, `Radius`,
    /// `NBodyMember` (its safe step `f64::MAX`), `Luminosity` and `RadiationSource`, and nothing else. Every other plain
    /// field of [`Body`] is held at its default and stands for a component it does not have
    /// ([`Body::is_light_only_sun`]); made by `create::light_only_sun`.
    LightOnlySun,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Position {
    /// m, world frame.
    pub value: DVec3,
    /// The last committed position: the Hermite "from" state.
    pub previous_value: DVec3,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Velocity {
    /// m/s.
    pub value: DVec3,
    pub previous_value: DVec3,
}

/// `Acceleration` and `Jerk` (grav §3.1). `intermediate_value` is not reset on init (port guide §3.2, §6.1).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Derivative {
    pub value: DVec3,
    pub intermediate_value: DVec3,
    pub previous_value: DVec3,
}

/// `Snap` and `Crackle` (grav §3.1): 8th order only (celestials).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HigherDerivative {
    pub value: DVec3,
    pub previous_value: DVec3,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Mass {
    /// kg; rebuilt from the buckets every frame (mat §5.7).
    pub value: f64,
    /// kg lost to merges since creation (coll §3).
    pub transferred_mass: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Radius {
    /// m; holds the gravity radius during the integrator (arch §5.6).
    pub value: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GravityRadius {
    /// m.
    pub value: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Density {
    /// kg/m³.
    pub value: f64,
}

impl Density {
    /// `IsGas`.
    pub fn is_gas(&self) -> bool {
        self.value < 2000.0
    }
}

/// `Rotation` (arch §3.4): an f32 quaternion, body to world.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rotation {
    pub value: Quat,
}

impl Default for Rotation {
    fn default() -> Self {
        Rotation { value: Quat::IDENTITY }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AngularVelocity {
    /// rad/s, body frame.
    pub value: DVec3,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Force {
    /// N; applied the next frame.
    pub value: DVec3,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Torque {
    /// N·m; applied the next frame.
    pub value: DVec3,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Age {
    /// s.
    pub value: f64,
}

/// The managed `Body`'s own state that has no ECS copy (arch §5.7, §5.8). A body has one once it is a managed body:
/// added bodies at once, fragments from `InstantiateFragmentSystem` on. `DestroyEntitySystem` removes only bodies
/// that have one.
#[derive(Clone, Debug, PartialEq)]
pub struct ManagedBody {
    /// `Body.TimeStepScalar` (arch §6): becomes `NBodyMember.timestepScalar`.
    pub time_step_scalar: f64,
    /// `Body.BudgetType`.
    pub budget_type: BudgetContext,
    /// `Body.Particle`.
    pub particle: Option<ParticleComponent>,
    /// `SurfaceGridComponent`'s creation fields (BC §3), read when the body gets its `Surface` (SI §5.1).
    pub surface_grid: SurfaceGridSettings,
    /// `Body.IsGhost`: set when the body explodes (expl §5.2); a ghost is not exploded again.
    pub is_ghost: bool,
    /// The `Celestial`'s star fields (stars §2.2): its own `Realistic` and `StarType`, and a Type II's remnant.
    pub celestial_star: CelestialStar,
}

/// One body: every tier-1 row of port guide §3.2, with US's types.
#[derive(Clone, Debug, PartialEq)]
pub struct Body {
    pub kind: BodyKind,
    pub tags: Tags,
    pub position: Position,
    pub velocity: Velocity,
    pub acceleration: Derivative,
    pub jerk: Derivative,
    pub snap: Option<HigherDerivative>,
    pub crackle: Option<HigherDerivative>,
    pub mass: Mass,
    pub radius: Radius,
    pub gravity_radius: Option<GravityRadius>,
    pub density: Density,
    pub rotation: Rotation,
    pub angular_velocity: AngularVelocity,
    pub angular_acceleration: AngularAcceleration,
    pub force: Force,
    pub torque: Torque,
    /// Absent while suspended (arch §5.8).
    pub n_body_member: Option<NBodyMember>,
    pub orbital_info: OrbitalInfo,
    pub substep_state: Vec<SubstepState>,
    pub attractor: Option<Attractor>,
    pub major_collider: Option<MajorCollider>,
    pub material_buckets: Vec<MaterialBucket>,
    pub composition: Composition,
    pub constitution: Option<Constitution>,
    pub mass_radius_density_target: Option<MassRadiusDensityTarget>,
    pub profile_points: Vec<ProfilePoint>,
    pub temperature: Option<Temperature>,
    /// `Atmosphere` (therm §3.2, §5.10): celestials that are not black holes (`Body.cs:3248`), rebuilt from the
    /// composition every frame.
    pub atmosphere: Option<Atmosphere>,
    /// `MagneticField` (therm §3.2): celestials (`Body.cs:3209`); it shields an atmosphere from the stellar wind.
    pub magnetic_field: Option<MagneticField>,
    /// `Luminosity` (therm §3.2): emitters (with `Tags::RADIATION_SOURCE`).
    pub luminosity: Option<Luminosity>,
    /// `StellarState` (stars §3): bodies past the star line (`StarSystem`, or made as stars), black holes there too.
    pub stellar_state: Option<StellarState>,
    /// `Polytrope` and its `PolytropeLayer` buffer (mat §5.9): celestials (`Body.cs:3255`, not black holes).
    pub polytrope: Option<Box<Polytrope>>,
    /// `TidalEffects` (tidal §3): every body but a fragment (`EntityTypeFactory.nbodyComponents`).
    pub tidal_effects: Option<TidalEffects>,
    /// `DeformationState` (tidal §3): celestials that are not black holes (`Body.cs:3219-3233`). Its `eigenvalues` and
    /// `eigenvectors` are the shape to draw (`tides`' module doc).
    pub deformation_state: Option<Box<DeformationState>>,
    /// `SurfaceFragmentation` (frag §3, §5.4): present while the body sheds its surface.
    pub surface_fragmentation: Option<SurfaceFragmentation>,
    /// `SurfaceFragment { Source }` (frag §5.4): on a shed fragment until it leaves its source's radius. Read by
    /// `SurfaceEjectionHeatSystem` (SI §5.6).
    pub surface_fragment: Option<BodyId>,
    /// `Surface` (SI §3.3): the body's tile in the surface atlas. Only with `Settings::surface_grid` on: given when
    /// the body joins (`Body.cs:3258`) or by the eligibility grant (SI §5.1).
    pub surface: Option<Surface>,
    /// The `SurfaceMaterial` buffer (SI §3.3): the tracked materials and their slots, from the frame after the body
    /// got its tile.
    pub surface_materials: Option<Vec<SurfaceMaterial>>,
    /// `SurfaceCleanup` (SI §5.2): the tile the indexer handed out, from the frame after.
    pub surface_cleanup: Option<SurfaceCleanup>,
    /// `GeostrophicWind` (STF §3.4), added with a `Surface` at creation.
    pub geostrophic_wind: Option<GeostrophicWind>,
    /// The surface signals and requests (`InitializeSurface`, `PendingSeaLevel`, the user edits).
    pub surface_requests: SurfaceRequests,
    /// The height maps of the body's `AppearanceComponent` (seeding.md §4.2; `surface::HeightMaps`): what its tile's
    /// `InitializeElevation` and its look use. `None`: no appearance (a body not made by `usim::create`, a fragment),
    /// whose `Textures` keep their defaults (mix 0: a flat tile, `y = 0`). `usim::create` fills it as US's creation path
    /// does; [`create::initialize_appearance`](crate::usim::create::initialize_appearance) makes its random draws
    /// where the entry point had no session stream.
    pub height_maps: Option<HeightMaps>,
    /// `PlanetAppearance.Initialize` not yet run (its draws from `PlanetAppearance.Random` still to make).
    pub(crate) appearance_pending: Option<crate::usim::create::PendingAppearance>,
    pub albedo: Albedo,
    pub age: Age,
    pub expansivity: Option<Expansivity>,
    pub fragment_info: Option<FragmentInfo>,
    pub instantiate_fragment: Option<InstantiateFragment>,
    /// `CollisionMask` buffer: entities this fragment must not collide with.
    pub collision_mask: Option<Vec<BodyId>>,
    pub total_fragmentation: Option<TotalFragmentation>,
    /// `ExplosionFragmentation` (expl §3.1, §5.7): while the body sheds in an explosion shell.
    pub explosion_fragmentation: Option<ExplosionFragmentation>,
    pub lifetime: Option<Lifetime>,
    /// `DestroyEntity { KillReason }` (arch §5.8).
    pub destroy_entity: Option<KillReason>,
    /// `PendingDestruction { KillReason }`, set by `DestroyEntitySystem`.
    pub pending_destruction: Option<KillReason>,
    pub managed: Option<Box<ManagedBody>>,
    /// Added but not yet initialised: invisible to every system until `Simulation.Update`'s `TryInitBodies`.
    pub(crate) pending: bool,
    /// The acceptance harness's stand-in for a grid body's `Surface.TemperatureSurface.z` (therm §5.7
    /// `TemperatureFromSurface`): it feeds each starting body its RECORDED surface temperature, which the temperature
    /// system then takes instead of the single-point step. The real path is `surface` (with `Settings::surface_grid`):
    /// the temperature readback writes `Surface.temperature_surface` and the same system copies its `z` once
    /// `readback_received`. Only the harness sets this; when set it wins over the real path.
    pub(crate) surface_readback: Option<f32>,
}

impl Body {
    /// A body that only shines (`BodyKind::LightOnlySun`): every system whose US query needs a component it lacks
    /// (`Velocity`, `Acceleration`, `Jerk`, `OrbitalInfo`, `SubstepState`, `Rotation`, `AngularVelocity`, `Force`,
    /// `Torque`, `Age`, `Density`, `Composition`, `MaterialBucket`, `Albedo`) passes it by.
    pub fn is_light_only_sun(&self) -> bool {
        self.kind == BodyKind::LightOnlySun
    }

    /// The first of the numbers a caller reads of a body (place, velocity, spin, turn, mass, radius, surface temperature,
    /// luminosity) that is not finite, by its field's name; `None` when every one is.
    pub fn first_non_finite(&self) -> Option<&'static str> {
        let checks = [
            ("position", self.position.value.is_finite()),
            ("velocity", self.velocity.value.is_finite()),
            ("angular_velocity", self.angular_velocity.value.is_finite()),
            ("rotation", self.rotation.value.is_finite()),
            ("mass", self.mass.value.is_finite()),
            ("radius", self.radius.value.is_finite()),
            ("temperature.surface", self.temperature.is_none_or(|t| t.surface.is_finite())),
            ("luminosity", self.luminosity.is_none_or(|l| l.value.is_finite())),
        ];
        checks.iter().find(|c| !c.1).map(|c| c.0)
    }

    /// [`Body::first_non_finite`], then the numbers that feed the place and velocity within a frame (acceleration, jerk,
    /// force, torque, density): what the finite watch looks at, so a bad one is seen at the group of systems that made
    /// it, not a group later.
    pub(crate) fn first_non_finite_watched(&self) -> Option<&'static str> {
        self.first_non_finite().or_else(|| {
            let checks = [
                ("acceleration", self.acceleration.value.is_finite()),
                ("jerk", self.jerk.value.is_finite()),
                ("force", self.force.value.is_finite()),
                ("torque", self.torque.value.is_finite()),
                ("density", self.density.value.is_finite()),
            ];
            checks.iter().find(|c| !c.1).map(|c| c.0)
        })
    }

    /// Whether every number [`Body::first_non_finite_watched`] looks at is finite, in one test instead of one a field:
    /// `x * 0` is ±0 for a finite `x` and NaN for an infinite or NaN one, so the sum of them all is 0 exactly when every
    /// one is finite (a sum of zeros cannot overflow). The same answer as `first_non_finite_watched().is_none()`, for
    /// the finite watch, which looks at every body after every group of systems.
    pub(crate) fn watched_all_finite(&self) -> bool {
        let zero3 = |v: glam::DVec3| v * 0.0;
        let v = zero3(self.position.value)
            + zero3(self.velocity.value)
            + zero3(self.angular_velocity.value)
            + zero3(self.acceleration.value)
            + zero3(self.jerk.value)
            + zero3(self.force.value)
            + zero3(self.torque.value);
        let q = self.rotation.value * 0.0;
        let scalars = self.mass.value * 0.0 + self.radius.value * 0.0 + self.density.value * 0.0;
        let temperature = self.temperature.map_or(0.0, |t| t.surface * 0.0);
        let luminosity = self.luminosity.map_or(0.0, |l| l.value * 0.0);
        v.x + v.y + v.z + scalars + luminosity + f64::from(q.x + q.y + q.z + q.w + temperature) == 0.0
    }

    /// A body of `kind` with the components and default tags US gives it (arch §3.1, §3.6; frag §3), every value at
    /// its default. `LockPosition` is the caller's (`Tags::LOCK_POSITION`); a body made with it uses `Body.LockPosition`.
    pub fn new(kind: BodyKind) -> Body {
        // arch §3.6: every body is Attracted | Collider.
        let mut tags = Tags::ATTRACTED | Tags::CAN_COLLIDE;
        let celestial = kind == BodyKind::Celestial;
        let fragment = kind == BodyKind::Fragment;
        let light = kind == BodyKind::LightOnlySun;
        let time_step_scalar = match kind {
            // A light-only sun's is never read (`light-only-suns.md` §3.1).
            BodyKind::Celestial | BodyKind::Other | BodyKind::LightOnlySun => 1.0,
            BodyKind::Particle(_) => 100.0,
            BodyKind::Fragment => f64::MAX,
        };
        match kind {
            // Attracting | Fragmenting | ColliderGroupMajor | TidalEffects; TimeStepScalar <= 1 → 8th order. A new
            // celestial's `Celestial.NeedsStabilization` is true (`Celestial.cs:130`): `StabilizeDeformation`.
            // `Textures` too (`Body.cs:3256`; a black hole made from this has it as well, but is never eligible).
            BodyKind::Celestial => tags.insert(
                Tags::CAN_FRAGMENT | Tags::HERMITE_8TH_ORDER | Tags::STABILIZE_DEFORMATION | Tags::TEXTURES,
            ),
            BodyKind::Particle(ty) => {
                tags.insert(Tags::HERMITE_4TH_ORDER);
                match ty {
                    ParticleType::Cloud => tags.remove(Tags::CAN_COLLIDE),
                    _ => tags.insert(Tags::MOMENTUMLESS),
                }
                if ty != ParticleType::None {
                    tags.insert(Tags::LOCK_DENSITY);
                }
            }
            // frag §3: Hermite4thOrder, Attracted, CanCollide; no Momentumless.
            BodyKind::Fragment | BodyKind::Other => tags.insert(Tags::HERMITE_4TH_ORDER),
            // `light-only-suns.md` §3.1: `RadiationSource` only (no `Attracted`, no collider, no Hermite tag).
            BodyKind::LightOnlySun => tags = Tags::RADIATION_SOURCE,
        }
        let managed = match kind {
            BodyKind::Fragment => None,
            BodyKind::Particle(ty) => Some(Box::new(ManagedBody {
                time_step_scalar,
                budget_type: BudgetContext::RingsAndBelts,
                particle: Some(ParticleComponent { ty, ..Default::default() }),
                surface_grid: SurfaceGridSettings::default(),
                is_ghost: false,
                celestial_star: CelestialStar::default(),
            })),
            _ => Some(Box::new(ManagedBody {
                time_step_scalar,
                budget_type: BudgetContext::RingsAndBelts,
                particle: None,
                surface_grid: SurfaceGridSettings::default(),
                is_ghost: false,
                celestial_star: CelestialStar::default(),
            })),
        };
        Body {
            kind,
            tags,
            position: Position::default(),
            velocity: Velocity::default(),
            acceleration: Derivative::default(),
            jerk: Derivative::default(),
            snap: celestial.then(HigherDerivative::default),
            crackle: celestial.then(HigherDerivative::default),
            mass: Mass::default(),
            radius: Radius::default(),
            gravity_radius: None,
            density: Density::default(),
            rotation: Rotation::default(),
            angular_velocity: AngularVelocity::default(),
            angular_acceleration: AngularAcceleration::default(),
            force: Force::default(),
            torque: Torque::default(),
            n_body_member: Some(if light {
                // `light-only-suns.md` §5.2: `safeTimestep = double.MaxValue`, so it never sets the frame's minimum.
                NBodyMember { safe_timestep: f64::MAX, ..Default::default() }
            } else {
                NBodyMember::with_scalar(time_step_scalar)
            }),
            orbital_info: OrbitalInfo::default(),
            substep_state: Vec::new(),
            attractor: celestial.then(Attractor::default),
            major_collider: celestial.then(MajorCollider::default),
            material_buckets: Vec::new(),
            composition: Composition::default(),
            // `Constitution { SolidFraction 1, Viscosity: Celestial.Viscosity, Cohesion: Celestial.Cohesion }` with the
            // `Celestial` defaults 1e13 Pa s and 1e5 Pa (`Celestial.cs:105-107`).
            constitution: celestial.then_some(Constitution { solid_fraction: 1.0, viscosity: 10000000000000.0, cohesion: 100000.0 }),
            mass_radius_density_target: matches!(kind, BodyKind::Celestial | BodyKind::Particle(_))
                .then(MassRadiusDensityTarget::default),
            profile_points: Vec::new(),
            temperature: (!matches!(kind, BodyKind::Other | BodyKind::LightOnlySun))
                .then(|| Temperature { needs_initialization: celestial, ..Default::default() }),
            atmosphere: celestial.then(Atmosphere::new_celestial),
            magnetic_field: celestial.then(MagneticField::default),
            luminosity: None,
            stellar_state: None,
            polytrope: celestial.then(Box::default),
            tidal_effects: (!fragment && !light).then(TidalEffects::default),
            deformation_state: celestial.then(Box::default),
            surface_fragmentation: None,
            surface_fragment: None,
            surface: None,
            surface_materials: None,
            surface_cleanup: None,
            geostrophic_wind: None,
            surface_requests: SurfaceRequests::default(),
            height_maps: None,
            appearance_pending: None,
            albedo: Albedo::default(),
            age: Age::default(),
            expansivity: (!celestial && !light).then(Expansivity::default),
            fragment_info: fragment.then(|| FragmentInfo { generation: 1, ..Default::default() }),
            instantiate_fragment: fragment.then(InstantiateFragment::default),
            collision_mask: fragment.then(Vec::new),
            total_fragmentation: None,
            explosion_fragmentation: None,
            lifetime: fragment.then(Lifetime::default),
            destroy_entity: None,
            pending_destruction: None,
            managed,
            pending: false,
            surface_readback: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_default_tags() {
        let c = Body::new(BodyKind::Celestial);
        assert!(c.tags.contains(Tags::ATTRACTED | Tags::CAN_COLLIDE | Tags::CAN_FRAGMENT | Tags::HERMITE_8TH_ORDER));
        assert!(c.attractor.is_some() && c.major_collider.is_some() && c.snap.is_some() && c.crackle.is_some());
        assert_eq!(c.n_body_member.unwrap().timestep_scalar, 1.0);

        let f = Body::new(BodyKind::Fragment);
        assert_eq!(f.tags, Tags::ATTRACTED | Tags::CAN_COLLIDE | Tags::HERMITE_4TH_ORDER);
        assert!(f.managed.is_none() && f.attractor.is_none() && f.major_collider.is_none());
        assert_eq!(f.n_body_member.unwrap().timestep_scalar, f64::MAX);

        let cloud = Body::new(BodyKind::Particle(ParticleType::Cloud));
        assert!(!cloud.tags.contains(Tags::CAN_COLLIDE) && !cloud.tags.contains(Tags::MOMENTUMLESS));
        assert!(cloud.tags.contains(Tags::LOCK_DENSITY));
        let dust = Body::new(BodyKind::Particle(ParticleType::Dust));
        assert!(dust.tags.contains(Tags::MOMENTUMLESS | Tags::CAN_COLLIDE | Tags::LOCK_DENSITY));
        let untyped = Body::new(BodyKind::Particle(ParticleType::None));
        assert!(untyped.tags.contains(Tags::MOMENTUMLESS) && !untyped.tags.contains(Tags::LOCK_DENSITY));
        assert_eq!(untyped.n_body_member.unwrap().timestep_scalar, 100.0);
    }
}
