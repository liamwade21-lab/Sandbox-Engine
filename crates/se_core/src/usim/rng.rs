//! Unity's `Unity.Mathematics.Random` (xorshift32), the seed formulas and the game's helpers on it (port guide §4
//! step 9, §5.3; frag §5.0; Unity's source: the decompile's `data/t04/Random.cs`), and `ThreadSafeRandom`'s `NRandom`
//! (xorshift128, frag §5.6) for the draws physics reads from it (a fragment's `StartEnergy`).
//!
//! No dependency on the rest of `usim`: the FR T1.8 switch comes in as a `bool`.

use glam::{DVec2, DVec3, Quat, Vec2, Vec3};

/// `Unity.Mathematics.Random`: one `u32` of xorshift state. A fresh one per entity per frame, seeded from the entity's
/// Index and Version and `ElapsedStepCount` (frag §5.0).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Random {
    pub state: u32,
}

/// `(float)Math.PI * 2f`, `MathF.PI * 2f`.
const TWO_PI_F: f32 = std::f32::consts::PI * 2.0;

impl Random {
    /// frag §5.0: `new Random(seed)`: the constructor discards one step. No zero check (a zero state stays zero).
    pub fn new(seed: u32) -> Random {
        let mut r = Random { state: seed };
        r.next_state();
        r
    }

    /// frag §5.0: `Random.CreateFromIndex(i) = new Random(WangHash(i + 62))`.
    pub fn create_from_index(index: u32) -> Random {
        Random::new(Random::wang_hash(index.wrapping_add(62)))
    }

    /// frag §5.0: `Random.WangHash`.
    pub fn wang_hash(n: u32) -> u32 {
        let mut n = n ^ 61 ^ (n >> 16);
        n = n.wrapping_mul(9);
        n ^= n >> 4;
        n = n.wrapping_mul(668265261);
        n ^= n >> 15;
        n
    }

    /// `Random.InitState(seed)` (Unity's default seed is `1851936439`).
    pub fn init_state(&mut self, seed: u32) {
        self.state = seed;
        self.next_state();
    }

    /// frag §5.0: `NextState()`: returns the old state.
    fn next_state(&mut self) -> u32 {
        let r = self.state;
        self.state ^= self.state << 13;
        self.state ^= self.state >> 17;
        self.state ^= self.state << 5;
        r
    }

    /// `NextBool()`.
    pub fn next_bool(&mut self) -> bool {
        self.next_state() & 1 == 1
    }

    /// `NextInt()`: `(int)NextState() ^ int.MinValue`.
    pub fn next_int(&mut self) -> i32 {
        (self.next_state() as i32) ^ i32::MIN
    }

    /// `NextInt(max)`: `(int)((long)NextState() * max >>> 32)`.
    pub fn next_int_max(&mut self, max: i32) -> i32 {
        (((self.next_state() as i64) * max as i64) as u64 >> 32) as i32
    }

    /// `NextInt(min, max)`.
    pub fn next_int_range(&mut self, min: i32, max: i32) -> i32 {
        let range = max.wrapping_sub(min) as u32;
        ((((self.next_state() as i64) * range as i64) as u64 >> 32) as i32).wrapping_add(min)
    }

    /// `NextUInt()`: `NextState() - 1`.
    pub fn next_uint(&mut self) -> u32 {
        self.next_state().wrapping_sub(1)
    }

    /// `NextFloat()`: `asfloat(0x3F800000 | (NextState() >> 9)) - 1f`.
    pub fn next_float(&mut self) -> f32 {
        f32::from_bits(0x3F800000 | (self.next_state() >> 9)) - 1.0
    }

    /// `NextFloat(min, max)`.
    pub fn next_float_range(&mut self, min: f32, max: f32) -> f32 {
        self.next_float() * (max - min) + min
    }

    /// `NextFloat2()` (x first).
    pub fn next_float2(&mut self) -> Vec2 {
        let x = self.next_float();
        Vec2::new(x, self.next_float())
    }

    /// frag §5.0: `NextFloat3()`, per component in order.
    pub fn next_float3(&mut self) -> Vec3 {
        let x = self.next_float();
        let y = self.next_float();
        Vec3::new(x, y, self.next_float())
    }

    /// frag §5.0: `NextDouble()`: two states make 52 bits, `asdouble(0x3FF0… | (a << 20 ^ b)) - 1`.
    pub fn next_double(&mut self) -> f64 {
        let a = self.next_state() as u64;
        let b = self.next_state() as u64;
        f64::from_bits(0x3FF0000000000000 | ((a << 20) ^ b)) - 1.0
    }

    /// frag §5.0: `NextDouble(max)`.
    pub fn next_double_max(&mut self, max: f64) -> f64 {
        self.next_double() * max
    }

    /// frag §5.0: `NextDouble(lo, hi) = NextDouble() * (hi - lo) + lo`.
    pub fn next_double_range(&mut self, lo: f64, hi: f64) -> f64 {
        self.next_double() * (hi - lo) + lo
    }

    /// frag §5.0: `NextDouble2()` (x first).
    pub fn next_double2(&mut self) -> DVec2 {
        let x = self.next_double();
        DVec2::new(x, self.next_double())
    }

    /// `NextDouble3()`.
    pub fn next_double3(&mut self) -> DVec3 {
        let x = self.next_double();
        let y = self.next_double();
        DVec3::new(x, y, self.next_double())
    }

    /// `NextFloat2Direction()`: `(cos, sin)` of `NextFloat() * π_f * 2f`.
    pub fn next_float2_direction(&mut self) -> Vec2 {
        let a = self.next_float() * std::f32::consts::PI * 2.0;
        Vec2::new(cos_f32(a), sin_f32(a))
    }

    /// `NextDouble2Direction()`.
    pub fn next_double2_direction(&mut self) -> DVec2 {
        let a = self.next_double() * std::f64::consts::PI * 2.0;
        DVec2::new(a.cos(), a.sin())
    }

    /// `NextFloat3Direction()`.
    pub fn next_float3_direction(&mut self) -> Vec3 {
        let v = self.next_float2();
        let z = v.x * 2.0 - 1.0;
        let r = crate_f32_max(1.0 - z * z, 0.0).sqrt();
        let a = v.y * std::f32::consts::PI * 2.0;
        Vec3::new(cos_f32(a) * r, sin_f32(a) * r, z)
    }

    /// frag §5.0: `NextDouble3Direction()`: `z = 2x - 1`, `r = sqrt(max(1 - z², 0))`, `a = 2π y`.
    pub fn next_double3_direction(&mut self) -> DVec3 {
        let v = self.next_double2();
        let z = v.x * 2.0 - 1.0;
        let r = crate::usim::config::math_max(1.0 - z * z, 0.0).sqrt();
        let a = v.y * std::f64::consts::PI * 2.0;
        DVec3::new(a.cos() * r, a.sin() * r, z)
    }

    /// frag §5.0: `NextQuaternionRotation()`, all f32: `(i sin x, i cos x, j sin y, j cos y)`, `w >= 0`.
    pub fn next_quaternion_rotation(&mut self) -> Quat {
        let v = self.next_float3() * Vec3::new(TWO_PI_F, TWO_PI_F, 1.0);
        let i = (1.0 - v.z).sqrt();
        let j = v.z.sqrt();
        let q = Quat::from_xyzw(i * sin_f32(v.x), i * cos_f32(v.x), j * sin_f32(v.y), j * cos_f32(v.y));
        if q.w < 0.0 {
            -q
        } else {
            q
        }
    }
}

/// Unity.Mathematics `math.sin(float)` in managed code: `(float)Math.Sin(x)`. Burst may differ by an ulp (frag §5.0).
fn sin_f32(x: f32) -> f32 {
    (x as f64).sin() as f32
}

/// Unity.Mathematics `math.cos(float)`: `(float)Math.Cos(x)`.
fn cos_f32(x: f32) -> f32 {
    (x as f64).cos() as f32
}

/// Unity.Mathematics `math.max(float, float)`.
#[allow(clippy::neg_cmp_op_on_partial_ord)]
fn crate_f32_max(x: f32, y: f32) -> f32 {
    if !y.is_nan() && !(x > y) {
        y
    } else {
        x
    }
}

/// frag §5.0: `math.hash(int3 v) = (u32)(x·1283419601 + y·1210229737 + z·2864955997 + 3525118277)`, all wrapping.
pub fn hash_int3(x: i32, y: i32, z: i32) -> u32 {
    (x as u32)
        .wrapping_mul(1283419601)
        .wrapping_add((y as u32).wrapping_mul(1210229737))
        .wrapping_add((z as u32).wrapping_mul(2864955997))
        .wrapping_add(3525118277)
}

/// frag §5.0: the four fragmentation jobs' seed, `Random.CreateFromIndex(math.hash(int3(Index, Version, Ticks)))`
/// with `Ticks = (int)SimulationState.ElapsedStepCount` (the caller's `as i32`, C#'s unchecked cast). `t1_8_fix` is
/// `Quirks::t1_8_rng_seed_zero`.
pub fn job_rng(index: i32, version: i32, ticks: i32, t1_8_fix: bool) -> Random {
    let h = hash_int3(index, version, ticks);
    if t1_8_fix {
        // FR T1.8 fix: `WangHash(0xFFFFFFFF + 62) == 0` would be a zero state; only that one value changes.
        return Random::create_from_index(if h == u32::MAX { u32::MAX - 1 } else { h });
    }
    // frag §7 (US): no zero check, so hash 0xFFFFFFFF gives state 0 and every draw is 0.
    Random::create_from_index(h)
}

// ---- The game's helpers (`DOTS/Equations.cs:902-978`, frag §5.0) -----------------------------------------------

/// frag §5.0: `RandomSpinRate(f) = NextDouble3Direction() × (0.0008726646502812703 × NextDouble()^0.25) × f`.
pub fn random_spin_rate(r: &mut Random, factor: f64) -> DVec3 {
    let dir = r.next_double3_direction();
    let rate = 0.0008726646502812703 * r.next_double().powf(0.25);
    dir * rate * factor
}

/// frag §5.0: `RandomOnUnitSphere()`: `x = 2π u`, `n = 2v - 1`, `s = sqrt(1 - n²)`, `(s cos x, s sin x, n)`.
pub fn random_on_unit_sphere(r: &mut Random) -> DVec3 {
    let x = r.next_double() * (std::f64::consts::PI * 2.0);
    let n = r.next_double() * 2.0 - 1.0;
    let s = (1.0 - n * n).sqrt();
    DVec3::new(s * x.cos(), s * x.sin(), n)
}

/// frag §5.0: `RandomOrthogonal(ref) = normalize(cross(ref, RandomOnUnitSphere()))`, Unity's `normalize`
/// (`rsqrt(dot(v, v)) × v`, so a zero cross gives NaN).
pub fn random_orthogonal(r: &mut Random, reference: DVec3) -> DVec3 {
    let y = random_on_unit_sphere(r);
    let c = DVec3::new(
        reference.y * y.z - reference.z * y.y,
        reference.z * y.x - reference.x * y.z,
        reference.x * y.y - reference.y * y.x,
    );
    let dot = c.x * c.x + c.y * c.y + c.z * c.z;
    (1.0 / dot.sqrt()) * c
}

/// frag §5.0: `PowerDistribution(p, x0, x1) = ((x1^(p+1) - x0^(p+1)) u + x0^(p+1))^(1/(p+1))`.
pub fn power_distribution(r: &mut Random, power: f64, x0: f64, x1: f64) -> f64 {
    let u = r.next_double();
    ((x1.powf(power + 1.0) - x0.powf(power + 1.0)) * u + x0.powf(power + 1.0)).powf(1.0 / (power + 1.0))
}

/// frag §5.0: `NormalDistribution(mean, sd) = mean + sqrt(-2 ln x) cos(2π n) sd` (Box-Muller, x drawn first).
pub fn normal_distribution(r: &mut Random, mean: f64, sd: f64, t1_8_fix: bool) -> f64 {
    let mut x = r.next_double();
    let n = r.next_double();
    if t1_8_fix {
        // FR T1.8 fix (the log guard): the smallest non-zero NextDouble is 2^-52, so other draws keep their bits.
        x = x.max(2.0f64.powi(-53));
    }
    // frag §7 (US): x = 0 (only from a zero state) gives +inf.
    let z = (-2.0 * x.ln()).sqrt() * (std::f64::consts::PI * 2.0 * n).cos();
    mean + z * sd
}

/// frag §5.0: `MaxwellBoltzmannDistribution(sd) = sqrt(N² + N² + N²)`, three `NormalDistribution(0, sd)` (6 draws).
pub fn maxwell_boltzmann_distribution(r: &mut Random, sd: f64, t1_8_fix: bool) -> f64 {
    let a = normal_distribution(r, 0.0, sd, t1_8_fix);
    let b = normal_distribution(r, 0.0, sd, t1_8_fix);
    let c = normal_distribution(r, 0.0, sd, t1_8_fix);
    (a * a + b * b + c * c).sqrt()
}

// ---- ThreadSafeRandom (frag §5.6) -------------------------------------------------------------------------------

/// `NRandom` (`GiantArmy.Mathematics/NRandom.cs`), the per-thread generator behind `ThreadSafeRandom`: xorshift128
/// with `x = seed`. US seeds it from `ThreadSafeRandom.Seed` (12345 in the golden captures) or, unset, from
/// `DateTime.Now.Millisecond + threadId` (frag §5.6): the caller passes the seed in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NRandom {
    x: u32,
    y: u32,
    z: u32,
    w: u32,
}

impl NRandom {
    /// frag §5.6: `NRandom(seed)` / `Reseed(seed)`.
    pub fn new(seed: i32) -> NRandom {
        NRandom { x: seed as u32, y: 842502087, z: 3579807591, w: 273326509 }
    }

    /// One xorshift128 step: the new `w`.
    fn step(&mut self) -> u32 {
        let t = self.x ^ (self.x << 11);
        self.x = self.y;
        self.y = self.z;
        self.z = self.w;
        self.w = self.w ^ (self.w >> 19) ^ (t ^ (t >> 8));
        self.w
    }

    /// `NRandom.Next()`: `w & 0x7FFFFFFF`, drawn again when it is `int.MaxValue`.
    pub fn next(&mut self) -> i32 {
        loop {
            let v = self.step() & 0x7FFFFFFF;
            if v != i32::MAX as u32 {
                return v as i32;
            }
        }
    }

    /// `NRandom.Next(lower, upper)` (`ThreadSafeRandom.Next(min, max)`).
    pub fn next_range(&mut self, lower: i32, upper: i32) -> i32 {
        let lower = if lower > upper { 0 } else { lower };
        let w = self.step();
        let range = upper.wrapping_sub(lower);
        if range < 0 {
            return lower
                .wrapping_add((2.3283064365386963E-10 * w as f64 * (upper as i64 - lower as i64) as f64) as i32);
        }
        lower.wrapping_add((4.656612873077393E-10 * (0x7FFFFFFF & w) as i32 as f64 * range as f64) as i32)
    }

    /// frag §5.6: `NRandom.NextDouble() = 4.656612873077393E-10 × (int)(0x7FFFFFFF & w)`.
    pub fn next_double(&mut self) -> f64 {
        4.656612873077393E-10 * (0x7FFFFFFF & self.step()) as i32 as f64
    }

    /// `ThreadSafeRandom.NextFloat() = (float)NextDouble()`.
    pub fn next_float(&mut self) -> f32 {
        self.next_double() as f32
    }

    /// frag §5.6: `ThreadSafeRandom.Range(double a, double b) = a u + (1 - u) b`.
    pub fn range_f64(&mut self, min: f64, max: f64) -> f64 {
        let u = self.next_double();
        min * u + (1.0 - u) * max
    }

    /// `ThreadSafeRandom.Range(float a, float b) = a u + (1 - u) b` in f32.
    pub fn range_f32(&mut self, min: f32, max: f32) -> f32 {
        let u = self.next_float();
        min * u + (1.0 - u) * max
    }

    /// `ThreadSafeRandom.Range(int minInclusive, int maxExclusive)`: `Next() % n` from the lower end.
    pub fn range_i32(&mut self, min_inclusive: i32, max_exclusive: i32) -> i32 {
        if min_inclusive < max_exclusive {
            let n = max_exclusive.wrapping_sub(min_inclusive);
            return (self.next() % n).wrapping_add(min_inclusive);
        }
        if min_inclusive > max_exclusive {
            let n = min_inclusive.wrapping_sub(max_exclusive);
            return min_inclusive.wrapping_sub(self.next() % n);
        }
        min_inclusive
    }

    /// `ThreadSafeRandom.OnUnitSphere()` (`OnSphere(1)`): two non-zero draws, f32 result (`Quat()` uses it).
    pub fn on_unit_sphere(&mut self) -> Vec3 {
        let mut u = self.next_double();
        let mut v = self.next_double();
        while u == 0.0 {
            u = self.next_double();
        }
        while v == 0.0 {
            v = self.next_double();
        }
        let a = 2.0 * u * std::f64::consts::PI;
        let b = (2.0 * v - 1.0).acos();
        Vec3::new((a.cos() * b.sin()) as f32, (a.sin() * b.sin()) as f32, b.cos() as f32)
    }
}

/// .NET's `System.Random(int seed)`: Knuth's subtractive generator as the .NET Framework reference source and Mono
/// (Unity's class library) write it (BC §5.2, §9.1). US makes bodies with it: the prototype factors and oceans
/// (`new System.Random(SeedFromName(name))`), `PropertyEstimate.Random = new Random(42)` and `MathS.Random`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DotNetRandom {
    seed_array: [i32; 56],
    inext: usize,
    inextp: usize,
}

impl DotNetRandom {
    /// `Random.MBIG`.
    const MBIG: i32 = i32::MAX;
    /// `Random.MSEED`.
    const MSEED: i32 = 161803398;

    /// BC §5.2: `new System.Random(seed)`. `int.MinValue` takes `int.MaxValue` (`Math.Abs` would throw).
    pub fn new(seed: i32) -> DotNetRandom {
        let mut a = [0i32; 56];
        let subtraction = if seed == i32::MIN { i32::MAX } else { seed.abs() };
        let mut mj = Self::MSEED.wrapping_sub(subtraction);
        a[55] = mj;
        let mut mk = 1i32;
        for i in 1..55 {
            let ii = (21 * i) % 55;
            a[ii] = mk;
            mk = mj.wrapping_sub(mk);
            if mk < 0 {
                mk = mk.wrapping_add(Self::MBIG);
            }
            mj = a[ii];
        }
        for _ in 1..5 {
            for i in 1..56 {
                a[i] = a[i].wrapping_sub(a[1 + (i + 30) % 55]);
                if a[i] < 0 {
                    a[i] = a[i].wrapping_add(Self::MBIG);
                }
            }
        }
        // The reference source's `inextp = 21` (Knuth has 31): kept, it decides every draw.
        DotNetRandom { seed_array: a, inext: 0, inextp: 21 }
    }

    /// `Random.InternalSample()`.
    fn internal_sample(&mut self) -> i32 {
        let mut inext = self.inext + 1;
        if inext >= 56 {
            inext = 1;
        }
        let mut inextp = self.inextp + 1;
        if inextp >= 56 {
            inextp = 1;
        }
        let mut ret = self.seed_array[inext].wrapping_sub(self.seed_array[inextp]);
        if ret == Self::MBIG {
            ret -= 1;
        }
        if ret < 0 {
            ret = ret.wrapping_add(Self::MBIG);
        }
        self.seed_array[inext] = ret;
        self.inext = inext;
        self.inextp = inextp;
        ret
    }

    /// `Random.Next()`: in `[0, int.MaxValue)`.
    pub fn next(&mut self) -> i32 {
        self.internal_sample()
    }

    /// `Random.NextDouble()` (`Sample()`): `InternalSample() × (1.0 / MBIG)`.
    pub fn next_double(&mut self) -> f64 {
        self.internal_sample() as f64 * (1.0 / Self::MBIG as f64)
    }

    /// `Random.Next(min, max)` for a range up to `int.MaxValue` (every caller's): `(int)(Sample() × (max − min)) + min`.
    pub fn next_in(&mut self, min: i32, max: i32) -> i32 {
        (self.next_double() * (max as i64 - min as i64) as f64) as i32 + min
    }

    /// BC §5.2: US's `RandomExtension.NextRange(min, max) = NextDouble() × (max - min) + min`. US throws when
    /// `max <= min`; every caller in creation passes `max > min`.
    pub fn next_range(&mut self, min: f64, max: f64) -> f64 {
        self.next_double() * (max - min) + min
    }

    /// BC §5.1: US's `RandomExtension.Range(this System.Random, float min, float max) = min + (float)NextDouble() ×
    /// (max - min)`, in f32 (`MathS.Random.Range(0.001f, 0.003f)`).
    pub fn range_f32(&mut self, min: f32, max: f32) -> f32 {
        min + self.next_double() as f32 * (max - min)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worked_example_seed_and_doubles() {
        // frag §8 / port guide §4 step 9, all digits from `data/t04/worked_examples.txt` (oracle `tools/t04_rng.py`):
        // entity Index 12, Version 1, Ticks 1000.
        let h = hash_int3(12, 1, 1000);
        assert_eq!(h, 3169324610);
        assert_eq!(Random::wang_hash(h.wrapping_add(62)), 2449637709);
        let mut r = job_rng(12, 1, 1000, false);
        assert_eq!(r.state, 2269334360);
        let d: Vec<f64> = (0..4).map(|_| r.next_double()).collect();
        assert_eq!(d, [0.5283704947172394, 0.435016104576851, 0.5102662388356529, 0.0009325374357547211]);
        assert_eq!(job_rng(12, 1, 1000, true), job_rng(12, 1, 1000, false), "the fix changes only hash 0xFFFFFFFF");
    }

    #[test]
    fn worked_example_impact_fragment_draws() {
        // frag §8 "One impact fragment" (`data/t04/worked_examples.txt`): the draws of `ImpactFragmentationJob` from the
        // same seed, in order. The helpers' results printed there: speed, the spin and the rotation.
        let mut r = job_rng(12, 1, 1000, false);
        let next_volume_u = r.next_double();
        let u = r.next_double();
        assert_eq!(u, 0.435016104576851);
        let _ring = r.next_double_range(0.0, 1.0);
        let _orth = random_orthogonal(&mut r, DVec3::new(0.0, 1.0, 0.0));
        let _angle = r.next_double_range(-10.0, 10.0);
        let speed = maxwell_boltzmann_distribution(&mut r, 3000.0, false);
        assert_eq!(speed, 5808.462613226912);
        let _t1 = r.next_double();
        let _t2 = r.next_double();
        let spin = random_spin_rate(&mut r, 1.0);
        let expected = DVec3::new(-0.0003237431819531708, -0.0006344903565755147, -0.0003326383398266892);
        assert!((spin - expected).length() <= 1e-15 * expected.length(), "{spin:?}");
        let q = r.next_quaternion_rotation();
        let eq = [-0.847920835018158f32, -0.38024741411209106, -0.013966305181384087, 0.3691166639328003];
        // Bit for bit (f64 sin and cos cast to f32, as the port does).
        assert_eq!(q.to_array(), eq, "{q:?}");
        assert!((next_volume_u - 0.5283704947172394).abs() == 0.0);
    }

    #[test]
    fn t1_8_zero_seed() {
        // FR T1.8 (`data/t22/rngzero.txt`, oracle `tools/t22_rngzero.py`): WangHash(61) = 0, so index 0xFFFFFFFF gives
        // state 0 and NextDouble 0, 0, 0 and MaxwellBoltzmann(3000) = inf; the fix maps it to 0xFFFFFFFE (state
        // 425404789, MB(3000) = 5143.112); the log guard alone caps MB at 44539.726.
        assert_eq!(Random::wang_hash(61), 0);
        let mut r = Random::create_from_index(0xFFFFFFFF);
        assert_eq!(r.state, 0);
        assert_eq!([r.next_double(), r.next_double(), r.next_double()], [0.0; 3]);
        assert_eq!(maxwell_boltzmann_distribution(&mut r, 3000.0, false), f64::INFINITY);
        // Entity 159/7 reaches the zero state at Ticks = 289312764.
        assert_eq!(hash_int3(159, 7, 289312764), u32::MAX);
        assert_eq!(job_rng(159, 7, 289312764, false).state, 0);
        let mut fixed = job_rng(159, 7, 289312764, true);
        assert_eq!(fixed.state, 425404789);
        let mb = maxwell_boltzmann_distribution(&mut fixed, 3000.0, true);
        assert!((mb - 5143.112).abs() < 5e-4, "{mb}");
        let mut zero = Random::create_from_index(0xFFFFFFFF);
        let capped = maxwell_boltzmann_distribution(&mut zero, 3000.0, true);
        assert!((capped - 44539.726).abs() < 5e-4, "{capped}");
    }

    #[test]
    fn unity_ranges_and_floats() {
        // `data/t04/Random.cs`: NextFloat takes the top 23 bits; NextInt(min, max) maps the state onto the range.
        let mut a = Random::new(1);
        let s = a.state;
        assert_eq!(a.next_float(), f32::from_bits(0x3F800000 | (s >> 9)) - 1.0);
        let mut b = Random::new(12345);
        for _ in 0..1000 {
            let i = b.next_int_range(-3, 4);
            assert!((-3..4).contains(&i));
            let d = b.next_double3_direction();
            assert!((d.length() - 1.0).abs() < 1e-12);
            assert!(b.next_quaternion_rotation().w >= 0.0);
        }
    }

    #[test]
    fn nrandom_sequence() {
        // `NRandom.cs` with seed 12345: values from an independent recomputation of its xorshift128 (x = seed,
        // y = 842502087, z = 3579807591, w = 273326509).
        let mut r = NRandom::new(12345);
        let first = r.next_double();
        let mut check = NRandom { x: 12345, y: 842502087, z: 3579807591, w: 273326509 };
        let t = check.x ^ (check.x << 11);
        let w = 273326509u32 ^ (273326509u32 >> 19) ^ (t ^ (t >> 8));
        assert_eq!(first, 4.656612873077393E-10 * (w & 0x7FFFFFFF) as f64);
        assert_eq!(check.step(), w);
        let mut s = NRandom::new(12345);
        let e = 3600.0 * s.range_f64(0.5, 2.0).powi(2);
        assert!((900.0..=14400.0).contains(&e), "StartEnergy = 3600 Range(0.5, 2)²");
        assert!((0..4).contains(&s.range_i32(0, 4)));
    }

    #[test]
    fn dot_net_random_matches_the_machine() {
        // Ground truth from .NET Framework's own `System.Random` on this machine (Windows PowerShell 5.1:
        // `$r = New-Object System.Random SEED; $r.Next(); $r.Next(); $r.Next(); $r.NextDouble(); $r.NextDouble()`,
        // doubles printed with "R"). The last seed is `SeedFromName("Earth")` = -135358601 (C#, `Utilities.cs:4008`).
        let cases: [(i32, [i32; 3], [f64; 2]); 6] = [
            (42, [1434747710, 302596119, 269548474], [0.52276427602524134, 0.16843422416990353]),
            (0, [1559595546, 1755192844, 1649316166], [0.5581611914365372, 0.2060331540210327]),
            (1, [534011718, 237820880, 1002897798], [0.77160412202198247, 0.657518893786482]),
            (-1, [534011718, 237820880, 1002897798], [0.77160412202198247, 0.657518893786482]),
            (i32::MIN, [1559595546, 1755192844, 1649316172], [0.5581611914365372, 0.2060331540210327]),
            (i32::MAX, [1559595546, 1755192844, 1649316172], [0.5581611914365372, 0.2060331540210327]),
        ];
        for (seed, ints, doubles) in cases {
            let mut r = DotNetRandom::new(seed);
            assert_eq!([r.next(), r.next(), r.next()], ints, "seed {seed}");
            assert_eq!([r.next_double(), r.next_double()], doubles, "seed {seed}");
        }
        // `new System.Random(SeedFromName("Earth"))`: three NextDouble, then Next.
        let mut r = DotNetRandom::new(-135358601);
        assert_eq!(r.next_double(), 0.38186975074087726);
        assert_eq!(r.next_double(), 0.40166984750035678);
        assert_eq!(r.next_double(), 0.27486956970527282);
        assert_eq!(r.next(), 76336995);
        assert_eq!(DotNetRandom::new(5).next_range(2.0, 4.0), DotNetRandom::new(5).next_double() * 2.0 + 2.0);
    }
}
