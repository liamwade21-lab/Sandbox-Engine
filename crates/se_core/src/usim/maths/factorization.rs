//! `Factorization.cs`: the symmetric 3×3 eigen-decomposition (JAMA's `tred2` and `tql2`) and Numerical Recipes'
//! `svdcmp` (`dsvd`), ported line for line with Unity's indexer: `m[i][j]` is column i, row j (tidal §3; frag §5.4).
//! Both work on `[[f64; 3]; 3]` in that indexing, `[i][j]` = Unity's `m[i][j]`.

use std::ops::{Index, IndexMut};

use glam::{DMat3, DVec3};

use crate::usim::config::math_max;

type M = [[f64; 3]; 3];

fn to_array(m: &DMat3) -> M {
    [m.x_axis.to_array(), m.y_axis.to_array(), m.z_axis.to_array()]
}

fn from_array(m: &M) -> DMat3 {
    DMat3::from_cols(DVec3::from_array(m[0]), DVec3::from_array(m[1]), DVec3::from_array(m[2]))
}

/// The slot of index `i` in a store that keeps one unknown word before index 0. Only the words beside a vector or a
/// matrix can be reached (the indices stay within -1 and its length); the clamp only keeps a slip from panicking.
fn slot(i: isize, len: usize) -> usize {
    (i + 1).clamp(0, len as isize - 1) as usize
}

/// A `double3` as Unity's indexer reaches it in US's build: no bounds check (US's `Assert` is empty,
/// `DOTS/Assert.cs`). Only a non-finite input (or an overflow to infinity) brings an index to -1 or 3 in `tql2` and
/// `dsvd`; US then reads and writes the stack word beside the vector, whose contents nobody can know. The port keeps
/// one such word on each side, starting as NaN, so the routines run exactly as written and invent no finite number.
struct Raw3([f64; 5]);

impl Raw3 {
    fn new(a: [f64; 3]) -> Self {
        Raw3([f64::NAN, a[0], a[1], a[2], f64::NAN])
    }

    fn vec(&self) -> [f64; 3] {
        [self.0[1], self.0[2], self.0[3]]
    }
}

impl Index<isize> for Raw3 {
    type Output = f64;
    fn index(&self, i: isize) -> &f64 {
        &self.0[slot(i, 5)]
    }
}

impl IndexMut<isize> for Raw3 {
    fn index_mut(&mut self, i: isize) -> &mut f64 {
        &mut self.0[slot(i, 5)]
    }
}

/// A `double3x3` the same way: `m[(c, r)]` is Unity's `m[c][r]`, the flat value `3c + r` (the columns lie one after
/// another, so a row past a column's end is the next column's first), with one unknown word before and after the nine.
struct Raw3x3([f64; 11]);

impl Raw3x3 {
    fn new(m: &M) -> Self {
        let mut raw = [f64::NAN; 11];
        for c in 0..3 {
            raw[1 + 3 * c..4 + 3 * c].copy_from_slice(&m[c]);
        }
        Raw3x3(raw)
    }

    fn matrix(&self) -> M {
        let mut m = [[0.0; 3]; 3];
        for (c, col) in m.iter_mut().enumerate() {
            col.copy_from_slice(&self.0[1 + 3 * c..4 + 3 * c]);
        }
        m
    }
}

impl Index<(isize, isize)> for Raw3x3 {
    type Output = f64;
    fn index(&self, (c, r): (isize, isize)) -> &f64 {
        &self.0[slot(3 * c + r, 11)]
    }
}

impl IndexMut<(isize, isize)> for Raw3x3 {
    fn index_mut(&mut self, (c, r): (isize, isize)) -> &mut f64 {
        &mut self.0[slot(3 * c + r, 11)]
    }
}

/// tidal §3: `Factorization.EigenDecomposition(A, out Q, out D)` (`Factorization.cs:6-16`) for a symmetric `A`:
/// `D` ascending and row k of `Q` the unit eigenvector of `D[k]`, so `A = Qᵀ diag(D) Q`.
///
/// A non-finite `A` is not refused (US's `Assert.IsFinite` is empty): `tql2` then runs past the vectors' ends as
/// US's does (`Raw3`), and US ends with a non-finite `D` and `Q`, which its callers carry on with. So does the port.
pub(crate) fn eigen_decomposition(a: &DMat3) -> (DMat3, DVec3) {
    let mut v = to_array(a);
    let mut d = [0.0; 3];
    let mut e = [0.0; 3];
    tred2(&mut v, &mut d, &mut e);
    let (mut v, mut d, mut e) = (Raw3x3::new(&v), Raw3::new(d), Raw3::new(e));
    tql2(&mut v, &mut d, &mut e);
    (from_array(&v.matrix()), DVec3::from_array(d.vec()))
}

/// `Factorization.hypot2(x, y)` = `sqrt(x² + y²)`.
fn hypot2(x: f64, y: f64) -> f64 {
    (x * x + y * y).sqrt()
}

/// JAMA `tred2` (`Factorization.cs:32-152`): Householder reduction to tridiagonal form.
fn tred2(v: &mut M, d: &mut [f64; 3], e: &mut [f64; 3]) {
    for i in 0..3 {
        d[i] = v[2][i];
    }
    for i in (1..=2).rev() {
        let mut scale = 0.0;
        let mut h = 0.0;
        for k in 0..i {
            scale += d[k].abs();
        }
        if scale == 0.0 {
            e[i] = d[i - 1];
            for j in 0..i {
                d[j] = v[i - 1][j];
                v[i][j] = 0.0;
                v[j][i] = 0.0;
            }
        } else {
            for k in 0..i {
                d[k] /= scale;
                h += d[k] * d[k];
            }
            let mut f = d[i - 1];
            let mut g = h.sqrt();
            if f > 0.0 {
                g = 0.0 - g;
            }
            e[i] = scale * g;
            h -= f * g;
            d[i - 1] = f - g;
            for j in 0..i {
                e[j] = 0.0;
            }
            for j in 0..i {
                f = d[j];
                v[j][i] = f;
                g = e[j] + v[j][j] * f;
                for k in j + 1..i {
                    g += v[k][j] * d[k];
                    e[k] += v[k][j] * f;
                }
                e[j] = g;
            }
            f = 0.0;
            for j in 0..i {
                e[j] /= h;
                f += e[j] * d[j];
            }
            let hh = f / (h + h);
            for j in 0..i {
                e[j] -= hh * d[j];
            }
            for j in 0..i {
                f = d[j];
                g = e[j];
                for k in j..i {
                    v[k][j] -= f * e[k] + g * d[k];
                }
                d[j] = v[i - 1][j];
                v[i][j] = 0.0;
            }
        }
        d[i] = h;
    }
    for i in 0..2 {
        v[2][i] = v[i][i];
        v[i][i] = 1.0;
        let h = d[i + 1];
        if h != 0.0 {
            for k in 0..=i {
                d[k] = v[k][i + 1] / h;
            }
            for j in 0..=i {
                let mut g = 0.0;
                for k in 0..=i {
                    g += v[k][i + 1] * v[k][j];
                }
                for k in 0..=i {
                    v[k][j] -= g * d[k];
                }
            }
        }
        for k in 0..=i {
            v[k][i + 1] = 0.0;
        }
    }
    for j in 0..3 {
        d[j] = v[2][j];
        v[2][j] = 0.0;
    }
    v[2][2] = 1.0;
    e[0] = 0.0;
}

/// JAMA `tql2` (`Factorization.cs:154-256`): implicit QL on the tridiagonal form, no iteration cap, then the
/// eigenvalues sorted ascending with their vectors.
///
/// With a finite input `e[m]` (m = 2) is always 0, so the search stops by m = 2. A NaN (or an infinity: 0·∞) makes
/// every test fail and m reaches 3; the C# then reads and writes index 3 of `d`, `e` and `V`'s columns (`Raw3`).
/// The do-while ends after that pass: `|e[l]| > eps·tst1` is false for a NaN.
fn tql2(v: &mut Raw3x3, d: &mut Raw3, e: &mut Raw3) {
    for i in 1..3 {
        e[i - 1] = e[i];
    }
    e[2] = 0.0;
    let mut f = 0.0;
    let mut tst1 = 0.0;
    // `math.pow(2f, -52f)`: f32, exactly 2^-52.
    let eps = 2.0f32.powf(-52.0) as f64;
    for l in 0..3 {
        tst1 = math_max(tst1, d[l].abs() + e[l].abs());
        let mut m = l;
        while m < 3 && !(e[m].abs() <= eps * tst1) {
            m += 1;
        }
        if m > l {
            loop {
                let mut g = d[l];
                let mut p = (d[l + 1] - g) / (2.0 * e[l]);
                let mut r = hypot2(p, 1.0);
                if p < 0.0 {
                    r = 0.0 - r;
                }
                d[l] = e[l] / (p + r);
                d[l + 1] = e[l] * (p + r);
                let dl1 = d[l + 1];
                let mut h = g - d[l];
                for i in l + 2..3 {
                    d[i] -= h;
                }
                f += h;
                p = d[m];
                let mut c = 1.0;
                let mut c2 = c;
                let mut c3 = c;
                let el1 = e[l + 1];
                let mut s = 0.0;
                let mut s2 = 0.0;
                for i in (l..m).rev() {
                    c3 = c2;
                    c2 = c;
                    s2 = s;
                    g = c * e[i];
                    h = c * p;
                    r = hypot2(p, e[i]);
                    e[i + 1] = s * r;
                    s = e[i] / r;
                    c = p / r;
                    p = c * d[i] - s * g;
                    d[i + 1] = h + s * (c * g + s * d[i]);
                    for k in 0..3 {
                        h = v[(k, i + 1)];
                        v[(k, i + 1)] = s * v[(k, i)] + c * h;
                        v[(k, i)] = c * v[(k, i)] - s * h;
                    }
                }
                p = (0.0 - s) * s2 * c3 * el1 * e[l] / dl1;
                e[l] = s * p;
                d[l] = c * p;
                if !(e[l].abs() > eps * tst1) {
                    break;
                }
            }
        }
        d[l] += f;
        e[l] = 0.0;
    }
    for i in 0..2 {
        let mut k = i;
        let mut p = d[i];
        for j in i + 1..3 {
            if d[j] < p {
                k = j;
                p = d[j];
            }
        }
        if k != i {
            d[k] = d[i];
            d[i] = p;
            for j in 0..3 {
                p = v[(j, i)];
                v[(j, i)] = v[(j, k)];
                v[(j, k)] = p;
            }
        }
    }
}

/// frag §5.4: `Factorization.SingularValueDecomposition(A, out U, out S, out V)` (`Factorization.cs:18-25`): `dsvd`
/// written against Unity's column-major indexer, so it decomposes `Aᵀ`; `U.Row(k)` is a singular vector of `A`.
///
/// A non-finite `A` is not refused (US's `Assert.IsFinite` is empty): `dsvd`'s search for a split then finds none,
/// runs `l` down to -1 and reads and writes index -1 as US's does (`Raw3`), and US ends with non-finite `U`, `S` and
/// `V`. So does the port.
pub(crate) fn singular_value_decomposition(a: &DMat3) -> (DMat3, DVec3, DMat3) {
    let mut u = Raw3x3::new(&to_array(a));
    let mut w = Raw3::new([0.0; 3]);
    let mut v = Raw3x3::new(&[[0.0; 3]; 3]);
    dsvd(&mut u, &mut w, &mut v);
    (from_array(&u.matrix()), DVec3::from_array(w.vec()), from_array(&v.matrix()))
}

/// `Factorization.sign(a, b)`: `-|a|` unless `b >= 0` (so a NaN `b` gives `-|a|`).
fn sign(a: f64, b: f64) -> f64 {
    if !(b >= 0.0) { 0.0 - a.abs() } else { a.abs() }
}

/// `Factorization.pythag(a, b)` = `sqrt(a² + b²)` without overflow.
fn pythag(a: f64, b: f64) -> f64 {
    let (aa, ab) = (a.abs(), b.abs());
    if aa > ab {
        let r = ab / aa;
        return aa * (1.0 + r * r).sqrt();
    }
    if ab > 0.0 {
        let r = aa / ab;
        return ab * (1.0 + r * r).sqrt();
    }
    0.0
}

/// `Factorization.dsvd` (`Factorization.cs:284-579`), Numerical Recipes' `svdcmp` for n = 3 with the C#'s variables
/// carried across its loops as it carries them. `rv1` is the C#'s `zero`, `anorm` its `num3`.
fn dsvd(a: &mut Raw3x3, w: &mut Raw3, v: &mut Raw3x3) {
    let mut l: isize = 0;
    let mut nm: isize = 0;
    let mut anorm = 0.0;
    let mut g = 0.0;
    let mut scale = 0.0;
    let mut rv1 = Raw3::new([0.0; 3]);
    for i in 0..3 {
        l = i + 1;
        rv1[i] = scale * g;
        g = 0.0;
        let mut s = 0.0;
        scale = 0.0;
        for k in i..3 {
            scale += a[(k, i)].abs();
        }
        if scale != 0.0 {
            for k in i..3 {
                a[(k, i)] /= scale;
                s += a[(k, i)] * a[(k, i)];
            }
            let f = a[(i, i)];
            g = 0.0 - sign(s.sqrt(), f);
            let h = f * g - s;
            a[(i, i)] = f - g;
            if i != 2 {
                for j in l..3 {
                    s = 0.0;
                    for k in i..3 {
                        s += a[(k, i)] * a[(k, j)];
                    }
                    let f = s / h;
                    for k in i..3 {
                        a[(k, j)] += f * a[(k, i)];
                    }
                }
            }
            for k in i..3 {
                a[(k, i)] *= scale;
            }
        }
        w[i] = scale * g;
        g = 0.0;
        s = 0.0;
        scale = 0.0;
        if i != 2 {
            for k in l..3 {
                scale += a[(i, k)].abs();
            }
            if scale != 0.0 {
                for k in l..3 {
                    a[(i, k)] /= scale;
                    s += a[(i, k)] * a[(i, k)];
                }
                let f = a[(i, l)];
                g = 0.0 - sign(s.sqrt(), f);
                let h = f * g - s;
                a[(i, l)] = f - g;
                for k in l..3 {
                    rv1[k] = a[(i, k)] / h;
                }
                for j in l..3 {
                    s = 0.0;
                    for k in l..3 {
                        s += a[(j, k)] * a[(i, k)];
                    }
                    for k in l..3 {
                        a[(j, k)] += s * rv1[k];
                    }
                }
                for k in l..3 {
                    a[(i, k)] *= scale;
                }
            }
        }
        anorm = math_max(anorm, w[i].abs() + rv1[i].abs());
    }
    // Accumulation of the right-hand transformations.
    for i in (0..3).rev() {
        if i < 2 {
            if g != 0.0 {
                for j in l..3 {
                    v[(j, i)] = a[(i, j)] / a[(i, l)] / g;
                }
                for j in l..3 {
                    let mut s = 0.0;
                    for k in l..3 {
                        s += a[(i, k)] * v[(k, j)];
                    }
                    for k in l..3 {
                        v[(k, j)] += s * v[(k, i)];
                    }
                }
            }
            for j in l..3 {
                v[(j, i)] = 0.0;
                v[(i, j)] = 0.0;
            }
        }
        v[(i, i)] = 1.0;
        g = rv1[i];
        l = i;
    }
    // Accumulation of the left-hand transformations.
    for i in (0..3).rev() {
        l = i + 1;
        g = w[i];
        if i < 2 {
            for j in l..3 {
                a[(i, j)] = 0.0;
            }
        }
        if g != 0.0 {
            g = 1.0 / g;
            if i != 2 {
                for j in l..3 {
                    let mut s = 0.0;
                    for k in l..3 {
                        s += a[(k, i)] * a[(k, j)];
                    }
                    let f = s / a[(i, i)] * g;
                    for k in i..3 {
                        a[(k, j)] += f * a[(k, i)];
                    }
                }
            }
            for j in i..3 {
                a[(j, i)] *= g;
            }
        } else {
            for j in i..3 {
                a[(j, i)] = 0.0;
            }
        }
        a[(i, i)] += 1.0;
    }
    // Diagonalisation of the bidiagonal form: at most 30 iterations per singular value. `l` and `nm` are signed in
    // the C#. With a finite input the test at l = 0 always breaks (`rv1[0]` is 0), so `w[nm]` is read with nm >= 0;
    // a NaN `anorm` fails every test, and `l` runs down to -1 with nm = -1 (`Raw3`).
    for k in (0..3).rev() {
        for _its in 0..30 {
            let mut flag = true;
            l = k;
            while l >= 0 {
                nm = l - 1;
                if rv1[l].abs() + anorm == anorm {
                    flag = false;
                    break;
                }
                if w[nm].abs() + anorm == anorm {
                    break;
                }
                l -= 1;
            }
            let mut c;
            let mut s;
            let mut f;
            let mut h;
            let mut y;
            let mut z;
            if flag {
                // The C#'s `num11 = 0.0` before this loop is never read: the loop writes it before each use.
                s = 1.0;
                for i in l..=k {
                    f = s * rv1[i];
                    if f.abs() + anorm != anorm {
                        g = w[i];
                        h = pythag(f, g);
                        w[i] = h;
                        h = 1.0 / h;
                        c = g * h;
                        s = (0.0 - f) * h;
                        for j in 0..3 {
                            y = a[(j, nm)];
                            z = a[(j, i)];
                            a[(j, nm)] = y * c + z * s;
                            a[(j, i)] = z * c - y * s;
                        }
                    }
                }
            }
            z = w[k];
            if l == k {
                if z < 0.0 {
                    w[k] = 0.0 - z;
                    for j in 0..3 {
                        v[(j, k)] = 0.0 - v[(j, k)];
                    }
                }
                break;
            }
            let mut x = w[l];
            nm = k - 1;
            y = w[nm];
            g = rv1[nm];
            h = rv1[k];
            f = ((y - z) * (y + z) + (g - h) * (g + h)) / (2.0 * h * y);
            g = pythag(f, 1.0);
            f = ((x - z) * (x + z) + h * (y / (f + sign(g, f)) - h)) / x;
            c = 1.0;
            s = 1.0;
            for j in l..=nm {
                let i = j + 1;
                g = rv1[i];
                y = w[i];
                h = s * g;
                g *= c;
                z = pythag(f, h);
                rv1[j] = z;
                c = f / z;
                s = h / z;
                f = x * c + g * s;
                g = g * c - x * s;
                h = y * s;
                y *= c;
                for jj in 0..3 {
                    x = v[(jj, j)];
                    z = v[(jj, i)];
                    v[(jj, j)] = x * c + z * s;
                    v[(jj, i)] = z * c - x * s;
                }
                z = pythag(f, h);
                w[j] = z;
                if z != 0.0 {
                    z = 1.0 / z;
                    c = f * z;
                    s = h * z;
                }
                f = c * g + s * y;
                x = c * y - s * g;
                for jj in 0..3 {
                    y = a[(jj, j)];
                    z = a[(jj, i)];
                    a[(jj, j)] = y * c + z * s;
                    a[(jj, i)] = z * c - y * s;
                }
            }
            rv1[l] = 0.0;
            rv1[k] = f;
            w[k] = x;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usim::maths::{diagonal_matrix, mul, row, rows, transpose};

    /// `Qᵀ diag(D) Q`.
    fn rebuild(q: &DMat3, d: DVec3) -> DMat3 {
        mul(&mul(&transpose(q), &diagonal_matrix(d)), q)
    }

    fn assert_decomposes(a: &DMat3) -> (DMat3, DVec3) {
        let (q, d) = eigen_decomposition(a);
        assert!(d.x <= d.y && d.y <= d.z, "ascending: {d}");
        assert!((rebuild(&q, d) - *a).abs_diff_eq(DMat3::ZERO, 1e-14), "{a} vs {}", rebuild(&q, d));
        assert!((mul(&q, &transpose(&q)) - DMat3::IDENTITY).abs_diff_eq(DMat3::ZERO, 1e-15), "orthonormal");
        for k in 0..3 {
            let x = row(&q, k);
            assert!((crate::usim::maths::mul_vec(a, x) - x * d[k]).length() < 1e-14, "row {k} is the vector of D[{k}]");
        }
        (q, d)
    }

    #[test]
    fn eigen_decomposition_of_diagonal_and_degenerate_matrices() {
        // Already diagonal: Householder and QL leave it alone; the sort puts the values in rising order with their
        // axes as the rows of Q (exact).
        let (q, d) = assert_decomposes(&rows(1.5, 0.0, 0.0, 0.0, 0.5, 0.0, 0.0, 0.0, 1.0));
        assert_eq!(d, DVec3::new(0.5, 1.0, 1.5));
        assert_eq!((row(&q, 0).abs(), row(&q, 1).abs(), row(&q, 2).abs()), (DVec3::Y, DVec3::Z, DVec3::X));
        // Degenerate: the identity and a two-fold oblate shape (tidal §8's Earth: a double eigenvalue).
        let (q, d) = assert_decomposes(&DMat3::IDENTITY);
        assert_eq!((q, d), (DMat3::IDENTITY, DVec3::ONE));
        let (_, d) = assert_decomposes(&rows(1.000575418, 0.0, 0.0, 0.0, 0.998849163, 0.0, 0.0, 0.0, 1.000575418));
        assert_eq!(d, DVec3::new(0.998849163, 1.000575418, 1.000575418));
        // The zero matrix.
        let (q, d) = eigen_decomposition(&DMat3::ZERO);
        assert_eq!((q, d), (DMat3::IDENTITY, DVec3::ZERO));
    }

    #[test]
    fn eigen_decomposition_of_rotated_shapes() {
        // tidal §8's torque test shape: Ry(10°) diag(1.01, 0.995, 0.995) Ryᵀ; its largest axis (cos 10°, 0, -sin 10°).
        let (c, s) = (10f64.to_radians().cos(), 10f64.to_radians().sin());
        let ry = rows(c, 0.0, s, 0.0, 1.0, 0.0, -s, 0.0, c);
        let f = mul(&mul(&ry, &diagonal_matrix(DVec3::new(1.01, 0.995, 0.995))), &transpose(&ry));
        let (q, d) = assert_decomposes(&f);
        assert!((d - DVec3::new(0.995, 0.995, 1.01)).abs().max_element() < 1e-15, "{d}");
        assert!((row(&q, 2).abs() - DVec3::new(c, 0.0, s)).length() < 1e-14);
        // A full symmetric matrix with three distinct values.
        assert_decomposes(&rows(2.0, -1.0, 0.5, -1.0, 3.0, 0.25, 0.5, 0.25, -1.0));
        assert_decomposes(&rows(1e-11, 3e-12, -2e-12, 3e-12, -4e-12, 1e-12, -2e-12, 1e-12, -6e-12));
    }

    #[test]
    fn svd_finds_the_largest_singular_direction() {
        // frag §5.4: `dsvd` decomposes Aᵀ; for a symmetric A, U.Row(argmax S) is the eigenvector of its largest
        // |eigenvalue|, and A = Uᵀ... reconstructs as Σ s_k u_k v_kᵀ.
        let a = rows(2.0, -1.0, 0.5, -1.0, 3.0, 0.25, 0.5, 0.25, -4.0);
        let (u, s, v) = singular_value_decomposition(&a);
        assert!(s.min_element() >= 0.0);
        let k = crate::usim::maths::arg_max(s);
        let (q, d) = eigen_decomposition(&a);
        let big = (0..3).max_by(|&i, &j| d[i].abs().total_cmp(&d[j].abs())).unwrap();
        assert!((s[k] - d[big].abs()).abs() < 1e-13, "{s} vs {d}");
        assert!((row(&u, k).dot(row(&q, big)).abs() - 1.0).abs() < 1e-13);
        // `a[i][j]` = column i, row j, so the C#'s `U` holds Aᵀ's left vectors as Unity rows.
        let mut back = DMat3::ZERO;
        for i in 0..3 {
            back += crate::usim::maths::outer_product(row(&v, i), row(&u, i)) * s[i];
        }
        assert!((back - a).abs_diff_eq(DMat3::ZERO, 1e-13), "{back} vs {a}");
    }

    /// A NaN or an infinity in the matrix: no panic (US's indexers do not check), and US's non-finite result.
    #[test]
    fn non_finite_matrices_give_a_non_finite_result_without_a_panic() {
        let not_finite = |q: &DMat3, d: DVec3| !(q.is_finite() && d.is_finite());
        let nan_on = rows(f64::NAN, 0.1, 0.0, 0.1, 1.0, 0.2, 0.0, 0.2, 2.0);
        let nan_off = rows(1.0, f64::NAN, 0.0, f64::NAN, 1.0, 0.2, 0.0, 0.2, 2.0);
        let inf_on = rows(f64::INFINITY, 0.1, 0.0, 0.1, 1.0, 0.2, 0.0, 0.2, 2.0);
        for a in [nan_on, nan_off, inf_on] {
            let (q, d) = eigen_decomposition(&a);
            assert!(not_finite(&q, d), "{a}: {q} {d}");
            let (u, s, v) = singular_value_decomposition(&a);
            assert!(not_finite(&u, s) || !v.is_finite(), "{a}: {u} {s} {v}");
        }
        // Huge but finite: hypot2 can overflow to infinity and 0·∞ is NaN, which takes the same path; it must return.
        eigen_decomposition(&rows(1e200, 3e199, 0.0, 3e199, 2e200, 1e199, 0.0, 1e199, -1e200));
    }
}
