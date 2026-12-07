//! The isochrone tables and the property lookup (stars §3, §5.1, §5.2): `StellarLookup.MassAgeGivesRadiusTempLuminosity`
//! over the four tables US's blob holds, as `table.rs` copies them.

use super::table;
use super::StarType;
use crate::usim::quirks::Quirks;

/// `IsochroneTable` (stars §3): rows of six columns, grouped by age block; block `k` is rows
/// `age_indices[k] .. age_indices[k + 1]`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Table {
    rows: &'static [f64],
    unique_ages: &'static [f64],
    age_indices: &'static [i32],
    /// FR T3.5 (a): the fixed neutron-star loader's column 3 (the file's log10 L/Lsun), replacing the stored one.
    log_luminosity: Option<&'static [f64]>,
}

/// The lookup's columns (stars §3).
const COL_AGE: usize = 0;
const COL_MASS: usize = 1;
const COL_CURRENT_MASS: usize = 2;
const COL_LUMINOSITY: usize = 3;
const COL_TEMPERATURE: usize = 4;
const COL_RADIUS: usize = 5;

/// s in a year (stars §6).
pub(crate) const YEAR: f64 = 31557600.0;
/// W, the solar luminosity of the lookup (stars §6).
pub(crate) const SOLAR_LUMINOSITY: f64 = 3.846E+26;
/// kg (stars §6).
pub(crate) const SOLAR_MASS: f64 = 1.9891E+30;
/// The white-dwarf table's mass clamp, 1.3 Msun, and the Chandrasekhar line, 1.39 Msun (stars §6).
const WD_MASS_CLAMP: f64 = 2.5858299980109E+30;
pub(crate) const CHANDRASEKHAR: f64 = 2.7648489999999994E+30;

impl Table {
    /// stars §3: `Get(row, col) = Rows[row * 6 + col]`.
    fn get(&self, row: usize, col: usize) -> f64 {
        match self.log_luminosity {
            Some(logs) if col == COL_LUMINOSITY => logs[row],
            _ => self.rows[row * 6 + col],
        }
    }

    fn row_count(&self) -> usize {
        self.rows.len() / 6
    }

    /// The table `StellarEvolutionSystem` reads for a star of `ty` (stars §5.4: `None` and `Regular` read the Stars
    /// table), with FR T3.5 (a)'s neutron-star column when that switch is on.
    pub(crate) fn of(ty: StarType, quirks: &Quirks) -> Table {
        match ty {
            StarType::WhiteDwarf => WHITE_DWARFS,
            StarType::NeutronStar if quirks.t3_5_neutron_star_luminosity => {
                // FR T3.5 (a) fix: both loaders keep the log (`StellarFundamentalProperties.cs:127,151`).
                Table { log_luminosity: Some(&table::NEUTRON_STARS_LOG_LUMINOSITY), ..NEUTRON_STARS }
            }
            // quirk kept (port guide §6.3) with T3.5 off: the loader stores `10^logL` and the lookup applies `10^` again.
            StarType::NeutronStar => NEUTRON_STARS,
            StarType::BrownDwarf => BROWN_DWARFS,
            StarType::None | StarType::Regular => STARS,
        }
    }
}

pub(crate) const STARS: Table = Table {
    rows: &table::STARS_ROWS,
    unique_ages: &table::STARS_UNIQUE_AGES,
    age_indices: &table::STARS_AGE_INDICES,
    log_luminosity: None,
};
pub(crate) const WHITE_DWARFS: Table = Table {
    rows: &table::WHITE_DWARFS_ROWS,
    unique_ages: &table::WHITE_DWARFS_UNIQUE_AGES,
    age_indices: &table::WHITE_DWARFS_AGE_INDICES,
    log_luminosity: None,
};
pub(crate) const NEUTRON_STARS: Table = Table {
    rows: &table::NEUTRON_STARS_ROWS,
    unique_ages: &table::NEUTRON_STARS_UNIQUE_AGES,
    age_indices: &table::NEUTRON_STARS_AGE_INDICES,
    log_luminosity: None,
};
pub(crate) const BROWN_DWARFS: Table = Table {
    rows: &table::BROWN_DWARFS_ROWS,
    unique_ages: &table::BROWN_DWARFS_UNIQUE_AGES,
    age_indices: &table::BROWN_DWARFS_AGE_INDICES,
    log_luminosity: None,
};

/// What the lookup gives (stars §5.2): m, K, W, kg, kg, s.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Lookup {
    pub evolved: bool,
    pub radius: f64,
    pub temperature: f64,
    pub luminosity: f64,
    pub current_mass: f64,
    pub out_mass: f64,
    pub out_age: f64,
}

/// stars §5.2: `InterFourWays`: linear in mass inside each age block, then between the blocks.
fn inter_four_ways(ff: f64, f1: f64, f2: f64, one: f64, two: f64, three: f64, four: f64) -> f64 {
    let a = one + (two - one) * f1;
    let b = three + (four - three) * f2;
    a + (b - a) * ff
}

/// stars §5.2: `StellarLookup.MassAgeGivesRadiusTempLuminosity(ageSeconds, mass, table)` (`StellarLookup.cs:38`), a
/// literal port (f64 throughout), its front-to-back scans and quirks kept.
pub(crate) fn mass_age_gives_radius_temp_luminosity(age_seconds: f64, mass: f64, t: &Table) -> Lookup {
    lookup(age_seconds, mass, t, false)
}

/// BC §5.7: the managed `StellarFundamentalProperties.MassAgeGivesRadiusTempLuminosity` (`StellarFundamentalProperties.cs:527`),
/// which `CreateStar` and `DatabaseToStar` call: the same scans over the same table, but with no zero-denominator
/// guard on the fractions (only "same row" and "same block" set them to 0), so a block whose two ages are equal gives
/// infinities (11.1 Msun at log age 6.67: a radius of minus infinity).
pub(crate) fn managed_mass_age_gives_radius_temp_luminosity(age_seconds: f64, mass: f64, t: &Table) -> Lookup {
    lookup(age_seconds, mass, t, true)
}

/// The two lookups; `managed` drops the ECS's `d != 0` guards.
fn lookup(age_seconds: f64, mut mass: f64, t: &Table, managed: bool) -> Lookup {
    let mut res = Lookup::default();
    let u = t.unique_ages;
    let a = |k: usize| t.age_indices[k] as usize;
    let mut clamped_from = 0.0;
    // The white-dwarf table only (`U[0] = log10(1e-9) = -9`): the mass is clamped to 1.3 Msun.
    if u[0] > -9.01 && u[0] < -8.99 && mass >= WD_MASS_CLAMP {
        clamped_from = mass;
        mass = WD_MASS_CLAMP;
    }
    let mut la = (age_seconds / YEAR).log10();
    let (mut hi, mut lo) = (0usize, 0usize);
    let first = t.get(0, COL_AGE);
    let last = t.get(t.row_count() - 1, COL_AGE);
    if la < first {
        la = first;
    } else if la >= last {
        la = last;
        hi = u.len() - 1;
        lo = u.len() - 1;
        res.evolved = true;
    } else {
        // `la` is NaN here only if the age is (every comparison false): the blocks stay 0, as US's loop leaves them.
        for (i, &age) in u.iter().enumerate() {
            if la < age {
                hi = i;
                lo = i.saturating_sub(1);
                break;
            }
        }
    }
    let (n11, n12) = (a(hi), a(hi + 1));
    if mass >= t.get(n12 - 1, COL_MASS) {
        res.evolved = true;
        return res;
    }
    let (mut n7, mut n8, mut n9, mut n10): (Option<usize>, Option<usize>, Option<usize>, Option<usize>) =
        (None, None, None, None);
    if mass <= t.get(n11, COL_MASS) {
        // quirk kept (port guide §6.3): the mass itself is clamped up to the block's lightest row.
        mass = t.get(n11, COL_MASS);
        n9 = Some(n11);
        n10 = Some(n11);
    } else {
        for j in 0..(n12 - n11) {
            if mass <= t.get(n11 + j, COL_MASS) {
                n10 = Some(n11 + j);
                n9 = Some(n11 + j - 1);
                break;
            }
        }
    }
    let (n13, n14) = (a(lo), a(lo + 1));
    if mass <= t.get(n13, COL_MASS) {
        n8 = Some(n13);
        n7 = Some(n13);
    } else {
        for k in 0..(n14 - n13) {
            if mass <= t.get(n13 + k, COL_MASS) {
                n8 = Some(n13 + k);
                n7 = Some(n13 + k - 1);
                break;
            }
            // quirk kept (port guide §6.3): run on every row that does not match, these send a mass heavier than the
            // lower block to the upper block's first row and clear the "past the last age" flag (stars older than
            // the table come back alive).
            n8 = Some(n11);
            n7 = Some(n11);
            res.evolved = false;
        }
    }
    // US's rows start at −1 and a NaN mass matches no row; a row still −1 would read outside the table (an
    // `IndexOutOfRange` in C#). Nothing found: the all-zero, not-evolved answer US's caller would never get to see.
    let (Some(n7), Some(n8), Some(n9), Some(n10)) = (n7, n8, n9, n10) else {
        return Lookup::default();
    };
    let mut ff = 0.0;
    if lo != hi {
        let d = t.get(n10, COL_AGE) - t.get(n8, COL_AGE);
        if managed || d != 0.0 {
            ff = (la - t.get(n8, COL_AGE)) / d;
        }
    }
    let mut f1 = 0.0;
    if n7 != n8 {
        let d = t.get(n8, COL_MASS) - t.get(n7, COL_MASS);
        if managed || d != 0.0 {
            f1 = (mass - t.get(n7, COL_MASS)) / d;
        }
    }
    let mut f2 = 0.0;
    if n9 != n10 {
        let d = t.get(n10, COL_MASS) - t.get(n9, COL_MASS);
        if managed || d != 0.0 {
            f2 = (mass - t.get(n9, COL_MASS)) / d;
        }
    }
    let q = |c: usize| inter_four_ways(ff, f1, f2, t.get(n7, c), t.get(n8, c), t.get(n9, c), t.get(n10, c));
    res.radius = q(COL_RADIUS);
    res.temperature = 10.0f64.powf(q(COL_TEMPERATURE));
    res.luminosity = 10.0f64.powf(q(COL_LUMINOSITY)) * SOLAR_LUMINOSITY;
    res.current_mass = q(COL_CURRENT_MASS);
    res.out_mass = mass;
    if clamped_from > 0.0 {
        res.out_mass = clamped_from;
        if clamped_from > CHANDRASEKHAR {
            res.evolved = true;
        }
    }
    res.out_age = 10.0f64.powf(la) * YEAR;
    res
}

/// BC §5.7: `StellarFundamentalProperties.AdjustPropertyFixedMass(age, mass, newValue, which)` (`:930-1190`), as
/// `DatabaseToStar` uses it to fit a catalog star's missing age (`AdjustTemperatureFixedMass`, `AdjustRadiusFixedMass`,
/// `AdjustLuminosityFixedMass`, `DatabaseToBody.cs:216-233`): the age at which a star of `mass` has `value` (column
/// `col`'s own units: a log for temperature and luminosity) between the blocks that bracket it. Gives `(evolved,
/// out_age s)`; `out_age` is 0 where US returns early. A literal port, its scans and quirks kept (a mass at or under
/// a block's lightest row takes the table's row 0, not the block's). Where US would index outside its arrays (an
/// `IndexOutOfRange` that aborts US's load) it gives `(true, 0)`, so the caller's next fit runs.
pub(crate) fn adjust_property_fixed_mass(age_s: f64, mass: f64, value: f64, col: usize, t: &Table) -> (bool, f64) {
    let failed = (true, 0.0);
    let la = (age_s / YEAR).log10();
    let n = t.unique_ages.len();
    let rows = t.row_count() as i64;
    let a = |k: usize| t.age_indices[k] as i64;
    let at = |r: i64, c: usize| (0..rows).contains(&r).then(|| t.get(r as usize, c));
    // Per block, the first row heavier than the mass (`array`) and the one before it (`array2`); −1 past the block.
    let (mut upper, mut lower) = (vec![0i64; n], vec![0i64; n]);
    for i in 0..n {
        if mass <= t.get(a(i) as usize, COL_MASS) {
            continue;
        }
        if mass >= t.get((a(i + 1) - 1) as usize, COL_MASS) {
            upper[i] = -1;
            lower[i] = -1;
            continue;
        }
        let mut r = a(i);
        while r < a(i + 1) - 1 {
            if mass < t.get(r as usize, COL_MASS) {
                upper[i] = r;
                lower[i] = r - 1;
                break;
            }
            r += 1;
        }
    }
    let (hi, lo): (i64, i64) = if la <= t.get(0, COL_AGE) {
        (0, 0)
    } else if la >= t.get(t.row_count() - 1, COL_AGE) {
        (n as i64 - 1, n as i64 - 1)
    } else {
        t.unique_ages.iter().position(|&u| la < u).map_or((0, 0), |j| (j as i64, j as i64 - 1))
    };
    let mut evolved = false;
    // One pass over a row list (`array` then `array2`): the blocks before and after `hi` whose row crosses `value`.
    let pass = |list: &[i64], from_down: i64, evolved: &mut bool, first_pass: bool| -> Option<(i64, i64)> {
        let start = *list.get(hi as usize)?;
        let reference = if start >= 0 {
            at(start, col)?
        } else if first_pass {
            *evolved = true;
            t.get(t.row_count() - 1, col)
        } else {
            t.get(0, col)
        };
        let flag = reference <= value;
        let crosses = |k: i64| list[k as usize] >= 0 && at(list[k as usize], col).is_some_and(|v| (v >= value) == flag);
        let down = (1..=from_down).rev().find(|&k| crosses(k)).unwrap_or(-1);
        let up = ((hi - 1).max(0)..n as i64).find(|&k| crosses(k)).unwrap_or(-1);
        let get = |k: i64| (0..n as i64).contains(&k).then(|| list[k as usize]);
        let below = |k: i64| -> Option<(i64, i64)> {
            let first = get(k)?;
            let next = get(k + 1)?;
            Some((first, if next == -1 { first } else { next }))
        };
        match (down, up) {
            (-1, -1) => None,
            (d, -1) => below(d),
            (-1, u) => Some((get(u - 1)?, get(u)?)),
            (d, u) if hi - d <= u - hi => below(d),
            // quirk kept: the second pass takes this pair the other way round (`num11 = array2[num16]`).
            (_, u) if first_pass => Some((get(u - 1)?, get(u)?)),
            (_, u) => Some((get(u)?, get(u - 1)?)),
        }
    };
    let Some((n13, n14)) = pass(&upper, hi, &mut evolved, true) else { return failed };
    let Some((n11, n12)) = pass(&lower, lo, &mut evolved, false) else { return failed };
    let (Some(m12), Some(m14), Some(v11), Some(v12), Some(v13), Some(v14)) =
        (at(n12, COL_MASS), at(n14, COL_MASS), at(n11, col), at(n12, col), at(n13, col), at(n14, col))
    else {
        return failed;
    };
    let ff = if n14 == n12 { 0.0 } else { (mass - m12) / (m14 - m12) };
    let f1 = if n12 == n11 { 0.0 } else { (value - v11) / (v12 - v11) };
    let f2 = if n14 == n13 { 0.0 } else { (value - v13) / (v14 - v13) };
    let age = |r: i64| t.get(r as usize, COL_AGE);
    let out = inter_four_ways(ff, f1, f2, age(n11), age(n12), age(n13), age(n14));
    (evolved, 10.0f64.powf(out) * YEAR)
}

/// The lookup's columns `adjust_property_fixed_mass` fits by.
pub(crate) const FIT_TEMPERATURE: usize = COL_TEMPERATURE;
pub(crate) const FIT_RADIUS: usize = COL_RADIUS;
pub(crate) const FIT_LUMINOSITY: usize = COL_LUMINOSITY;
