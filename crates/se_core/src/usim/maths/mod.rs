//! General maths several areas share (`Unity.Mathematics`, `GiantArmy.Mathematics/MathS.cs` and `DOTS/Equations.cs`),
//! written as US writes it. It lives here so that no area module depends on another for it (collisions,
//! fragmentation, materials and tides all call it).
//!
//! **Matrices** are Unity's `double3x3` / `float3x3`, stored as glam's `DMat3` / `Mat3`, which are column-major as
//! Unity's are: Unity's `m[i][j]` (column i, row j) is `m.col(i)[j]` (tidal §3, "Matrix conventions"). Every product
//! and sum is written out here in Unity's operation order (`data/v07/unimath/math.cs`); the element-wise operations
//! (`+`, `-`, negation, a scalar product) are glam's, which are element-wise as Unity's are. The symmetric eigen-solver
//! and the SVD are `factorization`.

mod factorization;

use glam::{DMat3, DVec3, Mat3, Quat, Vec3};

use crate::usim::config::{math_max, math_min};

pub(crate) use factorization::{eigen_decomposition, singular_value_decomposition};

/// `Math.PI` (`Sphere.Volume`).
const PI: f64 = std::f64::consts::PI;

/// `Unity.Mathematics.math.FLT_MIN_NORMAL`, as `normalizesafe(double3)` compares with it.
const FLT_MIN_NORMAL: f64 = 1.1754943508222875E-38;

/// `math.smoothstep(a, b, x)`: `t = saturate((x - a) / (b - a)); t² (3 - 2t)`.
pub(crate) fn smoothstep(a: f64, b: f64, x: f64) -> f64 {
    let t = math_max(0.0, math_min(1.0, (x - a) / (b - a)));
    t * t * (3.0 - 2.0 * t)
}

/// `MathS.Clamp01(double)`: NaN passes through.
pub(crate) fn clamp01(value: f64) -> f64 {
    if value < 0.0 {
        0.0
    } else if value > 1.0 {
        1.0
    } else {
        value
    }
}

/// `MathS.SmoothStep(double low, double high, double value)`: `t = Clamp01((v - lo) / (hi - lo)); t² (3 - 2t)`, so a
/// NaN passes through (unlike `math.smoothstep`).
pub(crate) fn maths_smooth_step(low: f64, high: f64, value: f64) -> f64 {
    let t = clamp01((value - low) / (high - low));
    t * t * (3.0 - 2.0 * t)
}

/// coll §6.2: `Equations.Sphere.Volume(r)` = `π 4 (r³ 0.3333333333)` (the truncated third).
// quirk kept (port guide §6.1): `Sphere.Volume` and `Utilities.Volume` differ by 1e-10; each place uses its own.
pub(crate) fn sphere_volume(r: f64) -> f64 {
    PI * 4.0 * (r * r * r * 0.3333333333)
}

/// `math.normalize(double3)`: `rsqrt(dot(x, x)) * x` (NaN for the zero vector, as Unity's).
pub(crate) fn normalize(v: DVec3) -> DVec3 {
    v * (1.0 / v.dot(v).sqrt())
}

/// `math.normalizesafe(double3)`: `x rsqrt(dot(x, x))` when `dot > FLT_MIN_NORMAL`, else 0.
pub(crate) fn normalize_safe(v: DVec3) -> DVec3 {
    let d = v.dot(v);
    if d > FLT_MIN_NORMAL {
        v * (1.0 / d.sqrt())
    } else {
        DVec3::ZERO
    }
}

// ---- double3x3 (tidal §3, "Matrix conventions") ---------------------------------------------------------------------

/// The 9-scalar `double3x3(m00, m01, m02, m10, ...)` constructor, which takes rows.
#[allow(clippy::too_many_arguments)]
pub(crate) fn rows(m00: f64, m01: f64, m02: f64, m10: f64, m11: f64, m12: f64, m20: f64, m21: f64, m22: f64) -> DMat3 {
    DMat3::from_cols(DVec3::new(m00, m10, m20), DVec3::new(m01, m11, m21), DVec3::new(m02, m12, m22))
}

/// `math.mul(double3x3, double3)` = `c0 x + c1 y + c2 z`.
pub(crate) fn mul_vec(a: &DMat3, v: DVec3) -> DVec3 {
    a.x_axis * v.x + a.y_axis * v.y + a.z_axis * v.z
}

/// `math.mul(double3x3, double3x3)`: each column of `b` through `mul_vec`.
pub(crate) fn mul(a: &DMat3, b: &DMat3) -> DMat3 {
    DMat3::from_cols(mul_vec(a, b.x_axis), mul_vec(a, b.y_axis), mul_vec(a, b.z_axis))
}

/// `math.transpose(double3x3)`.
pub(crate) fn transpose(m: &DMat3) -> DMat3 {
    m.transpose()
}

/// tidal §3: `math.inverse(double3x3)` (no singularity guard).
pub(crate) fn inverse(m: &DMat3) -> DMat3 {
    let (c0, c1, c2) = (m.x_axis, m.y_axis, m.z_axis);
    let t0 = DVec3::new(c1.x, c2.x, c0.x);
    let t1 = DVec3::new(c1.y, c2.y, c0.y);
    let t2 = DVec3::new(c1.z, c2.z, c0.z);
    let yzx = |v: DVec3| DVec3::new(v.y, v.z, v.x);
    let zxy = |v: DVec3| DVec3::new(v.z, v.x, v.y);
    let n0 = t1 * yzx(t2) - yzx(t1) * t2;
    let n1 = yzx(t0) * t2 - t0 * yzx(t2);
    let n2 = t0 * yzx(t1) - yzx(t0) * t1;
    let p = zxy(t0) * n0;
    let k = 1.0 / (p.x + p.y + p.z);
    DMat3::from_cols(n0, n1, n2) * k
}

/// `double3x3 / double`: element-wise division (not a product with the reciprocal).
pub(crate) fn div(m: &DMat3, s: f64) -> DMat3 {
    DMat3::from_cols(m.x_axis / s, m.y_axis / s, m.z_axis / s)
}

/// `MathS.Trace` = `m[0][0] + m[1][1] + m[2][2]`.
pub(crate) fn trace(m: &DMat3) -> f64 {
    m.x_axis.x + m.y_axis.y + m.z_axis.z
}

/// `MathS.InnerProduct` = `Σ_i dot(m1[i], m2[i])`, columns in order.
pub(crate) fn inner_product(a: &DMat3, b: &DMat3) -> f64 {
    let mut s = 0.0;
    for i in 0..3 {
        s += a.col(i).dot(b.col(i));
    }
    s
}

/// `MathS.DoubleDot` = `Σ_i Σ_j m1[i][j] m2[i][j]`, column outer, row inner.
pub(crate) fn double_dot(a: &DMat3, b: &DMat3) -> f64 {
    let mut s = 0.0;
    for i in 0..3 {
        for j in 0..3 {
            s += a.col(i)[j] * b.col(i)[j];
        }
    }
    s
}

/// `MathS.FrobeniusNorm` = `sqrt(Σ m[i][j]²)`, column outer, row inner.
pub(crate) fn frobenius_norm(m: &DMat3) -> f64 {
    double_dot(m, m).sqrt()
}

/// `MathS.MaxNorm` = `max |m[i][j]|`, from 0, with Unity's `math.max`.
pub(crate) fn max_norm(m: &DMat3) -> f64 {
    let mut s = 0.0;
    for i in 0..3 {
        for j in 0..3 {
            s = math_max(s, m.col(i)[j].abs());
        }
    }
    s
}

/// `MathS.Symmetric` = `0.5 (m + mᵀ)`.
pub(crate) fn symmetric(m: &DMat3) -> DMat3 {
    (*m + m.transpose()) * 0.5
}

/// `MathS.AntiSymmetric` = `0.5 (m - mᵀ)`.
pub(crate) fn anti_symmetric(m: &DMat3) -> DMat3 {
    (*m - m.transpose()) * 0.5
}

/// `MathS.AxialVector` (`MathS.cs:711-714`), with Unity's indices: `AxialVector([a]×) = -a`.
pub(crate) fn axial_vector(m: &DMat3) -> DVec3 {
    let at = |c: usize, r: usize| m.col(c)[r];
    DVec3::new(0.5 * (0.0 - at(1, 2) + at(2, 1)), 0.5 * (0.0 - at(2, 0) + at(0, 2)), 0.5 * (0.0 - at(0, 1) + at(1, 0)))
}

/// `MathS.CrossProductMatrix(a)`: rows `(0, -a.z, a.y), (a.z, 0, -a.x), (-a.y, a.x, 0)`.
pub(crate) fn cross_product_matrix(a: DVec3) -> DMat3 {
    rows(0.0, 0.0 - a.z, a.y, a.z, 0.0, 0.0 - a.x, 0.0 - a.y, a.x, 0.0)
}

/// `MathS.OuterProduct(u, v)` = columns `u v.x, u v.y, u v.z`.
pub(crate) fn outer_product(u: DVec3, v: DVec3) -> DMat3 {
    DMat3::from_cols(u * v.x, u * v.y, u * v.z)
}

/// `MathS.DiagonalMatrix(v)`.
pub(crate) fn diagonal_matrix(v: DVec3) -> DMat3 {
    rows(v.x, 0.0, 0.0, 0.0, v.y, 0.0, 0.0, 0.0, v.z)
}

/// `MathS.Diagonal(m)` = `(c0.x, c1.y, c2.z)`.
pub(crate) fn diagonal(m: &DMat3) -> DVec3 {
    DVec3::new(m.x_axis.x, m.y_axis.y, m.z_axis.z)
}

/// `MathS.Lerp(m1, m2, t)`: column-wise `math.lerp`, `a + t (b - a)` (unclamped).
pub(crate) fn lerp(a: &DMat3, b: &DMat3, t: f64) -> DMat3 {
    let l = |x: DVec3, y: DVec3| x + (y - x) * t;
    DMat3::from_cols(l(a.x_axis, b.x_axis), l(a.y_axis, b.y_axis), l(a.z_axis, b.z_axis))
}

/// `VectorExtension.Row(m, i)` = `(c0[i], c1[i], c2[i])`.
pub(crate) fn row(m: &DMat3, i: usize) -> DVec3 {
    DVec3::new(m.x_axis[i], m.y_axis[i], m.z_axis[i])
}

/// `MathS.ArgMax(double3)`: the first index of the largest component (strict `>`).
pub(crate) fn arg_max(v: DVec3) -> usize {
    let mut k = 0;
    if v.y > v[k] {
        k = 1;
    }
    if v.z > v[k] {
        k = 2;
    }
    k
}

/// Unity's `math.clamp(double3, a, b)` = `max(a, min(b, v))` per component, NaN-ignoring.
pub(crate) fn clamp3(v: DVec3, lo: f64, hi: f64) -> DVec3 {
    let c = |x: f64| math_max(lo, math_min(hi, x));
    DVec3::new(c(v.x), c(v.y), c(v.z))
}

/// Unity's `math.cmax(double3)` = `max(max(x, y), z)`.
pub(crate) fn cmax(v: DVec3) -> f64 {
    math_max(math_max(v.x, v.y), v.z)
}

/// Unity's `math.cmin(double3)` = `min(min(x, y), z)`.
pub(crate) fn cmin(v: DVec3) -> f64 {
    math_min(math_min(v.x, v.y), v.z)
}

// ---- float3x3 -------------------------------------------------------------------------------------------------------

/// `new float3x3(quaternion q)` (Unity.Mathematics), in f32 from `v2 = q + q`, in Unity's term order: the rotation
/// matrix of `q` (tidal §3).
pub(crate) fn float3x3_from_quat(q: Quat) -> Mat3 {
    let (x, y, z, w) = (q.x, q.y, q.z, q.w);
    let (x2, y2, z2) = (x + x, y + y, z + z);
    // `c0 = v2.y (-y, x, -w) - v2.z (z, -w, -x) + (1, 0, 0)`.
    let c0 = Vec3::new(y2 * -y - z2 * z + 1.0, y2 * x - z2 * -w + 0.0, y2 * -w - z2 * -x + 0.0);
    // `c1 = v2.z (-w, -z, y) - v2.x (-y, x, -w) + (0, 1, 0)`.
    let c1 = Vec3::new(z2 * -w - x2 * -y + 0.0, z2 * -z - x2 * x + 1.0, z2 * y - x2 * -w + 0.0);
    // `c2 = v2.x (z, -w, -x) - v2.y (-w, -z, y) + (0, 0, 1)`.
    let c2 = Vec3::new(x2 * z - y2 * -w + 0.0, x2 * -w - y2 * -z + 0.0, x2 * -x - y2 * y + 1.0);
    Mat3::from_cols(c0, c1, c2)
}

/// `double3x3 m = float3x3` (the implicit widening).
pub(crate) fn widen(m: &Mat3) -> DMat3 {
    DMat3::from_cols(m.x_axis.as_dvec3(), m.y_axis.as_dvec3(), m.z_axis.as_dvec3())
}

/// `(float3x3)double3x3`: each element cast to f32.
pub(crate) fn narrow(m: &DMat3) -> Mat3 {
    Mat3::from_cols(m.x_axis.as_vec3(), m.y_axis.as_vec3(), m.z_axis.as_vec3())
}

/// `math.mul(float3x3, float3x3)`, in f32 and Unity's order.
pub(crate) fn mul_f32(a: &Mat3, b: &Mat3) -> Mat3 {
    let mv = |v: Vec3| a.x_axis * v.x + a.y_axis * v.y + a.z_axis * v.z;
    Mat3::from_cols(mv(b.x_axis), mv(b.y_axis), mv(b.z_axis))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoothstep_clamps_and_eases() {
        assert_eq!(smoothstep(0.0, 2.0, -1.0), 0.0);
        assert_eq!(smoothstep(0.0, 2.0, 3.0), 1.0);
        assert_eq!(smoothstep(0.0, 2.0, 1.0), 0.5);
        assert_eq!(smoothstep(1800.0, 2000.0, 1900.0), 0.5);
        // tidal §7: `saturate(NaN) = 1` under Unity's NaN-ignoring `min`/`max`.
        assert_eq!(smoothstep(f64::INFINITY, f64::INFINITY, 1.0), 1.0);
    }

    #[test]
    fn sphere_volume_uses_the_truncated_third() {
        assert_eq!(sphere_volume(1.0), PI * 4.0 * 0.3333333333);
        assert!((sphere_volume(1.0) - 4.0 / 3.0 * PI).abs() > 1e-10);
    }

    #[test]
    fn unity_matrix_conventions() {
        // tidal §3: the 9-scalar constructor takes rows; `m[i]` is column i.
        let m = rows(1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 10.0);
        assert_eq!(m.col(0), DVec3::new(1.0, 4.0, 7.0));
        assert_eq!(row(&m, 0), DVec3::new(1.0, 2.0, 3.0));
        assert_eq!(trace(&m), 16.0);
        assert_eq!(mul_vec(&m, DVec3::new(1.0, 0.0, 0.0)), DVec3::new(1.0, 4.0, 7.0));
        let i = mul(&m, &inverse(&m));
        assert!((i - DMat3::IDENTITY).abs_diff_eq(DMat3::ZERO, 1e-14), "{i}");
        assert_eq!(mul(&m, &DMat3::IDENTITY), m);
        // `[a]× v = a × v`, and `AxialVector([a]×) = -a` (MathS.cs:711-714).
        let a = DVec3::new(0.3, -1.2, 2.5);
        let v = DVec3::new(-0.7, 0.1, 0.4);
        assert!((mul_vec(&cross_product_matrix(a), v) - a.cross(v)).length() < 1e-15);
        assert_eq!(axial_vector(&cross_product_matrix(a)), -a);
        // The centrifugal tensor `-[ω]×²` = `|ω|² I - ω ωᵀ`.
        let w = cross_product_matrix(a);
        let c = -mul(&w, &w);
        assert!((c - (DMat3::IDENTITY * a.length_squared() - outer_product(a, a))).abs_diff_eq(DMat3::ZERO, 1e-14));
        assert_eq!(max_norm(&m), 10.0);
        assert_eq!(double_dot(&DMat3::IDENTITY, &m), 16.0);
        assert_eq!(inner_product(&m, &DMat3::IDENTITY), 16.0);
        assert_eq!(symmetric(&m) + anti_symmetric(&m), m);
        assert_eq!(arg_max(DVec3::new(1.0, 3.0, 3.0)), 1);
        assert_eq!(normalize_safe(DVec3::ZERO), DVec3::ZERO);
    }

    #[test]
    fn float3x3_of_a_quaternion_is_its_rotation() {
        let q = Quat::from_axis_angle(Vec3::new(0.3, 0.8, -0.5).normalize(), 1.1);
        let m = float3x3_from_quat(q);
        let v = Vec3::new(0.2, -1.0, 3.0);
        assert!((mul_f32(&m, &Mat3::IDENTITY) * v - q * v).length() < 1e-5);
        assert!((m * v - q * v).length() < 1e-5);
        assert_eq!(float3x3_from_quat(Quat::IDENTITY), Mat3::IDENTITY);
        assert_eq!(narrow(&widen(&m)), m);
    }
}
