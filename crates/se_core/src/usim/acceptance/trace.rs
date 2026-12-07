//! The trimmed golden traces in `crates/se_core/tests/usim_data/<scene>/` (written by `trim::trim_usim_traces`): their
//! file names, their reader, and the fragment statistics both the tool and the replays compute the same way.
//!
//! Files per scene (golden-traces §1 for the recorded columns):
//! - `bodies.csv`: every row of `frames.csv` whose `initial` is 1 (the starting bodies, every frame), as recorded;
//! - `summary.csv`: every row of `summary.csv`, the columns of `SUMMARY_COLUMNS` (the others are never read);
//! - `fragment_events.csv`: per frame with any, the births and deaths of the other bodies (count and summed `mass`),
//!   the fragments of later phases (`FragmentKind`) counted apart;
//! - `starting_deaths.csv`: the `death` rows of `events.csv` for the starting bodies, as recorded;
//! - `masschange.csv`: the `masschange` rows of `events.csv` (only starting bodies have them): frame, index, version,
//!   mass and `detail` (the change), as recorded;
//! - `fragments.csv`: every 10th frame, the fragments' statistics of golden-traces §3 (`FragmentStats`), the fragments
//!   of later phases apart;
//! - `scene.csv`: the few `scene.json` values a replay needs, `section.key,value`;
//! - R5 only, `repeat.csv`: the other three R5 runs against the one kept whole (`R5_burst1`), per quantity and frame
//!   range of golden-traces §4.

use std::collections::BTreeMap;
use std::path::PathBuf;

use glam::DVec3;

/// The first line of every trimmed file.
pub(super) const HEADER: &str = "# Written by the tool test trim_usim_traces; do not edit.";

pub(super) const BODIES: &str = "bodies.csv";
pub(super) const SUMMARY: &str = "summary.csv";
pub(super) const FRAGMENT_EVENTS: &str = "fragment_events.csv";
pub(super) const STARTING_DEATHS: &str = "starting_deaths.csv";
pub(super) const MASSCHANGE: &str = "masschange.csv";
pub(super) const FRAGMENTS: &str = "fragments.csv";
pub(super) const SCENE: &str = "scene.csv";
pub(super) const REPEAT: &str = "repeat.csv";
/// R8 only: the other bodies of frame 0, as recorded (`frames.csv`'s columns), which the replay rebuilds.
pub(super) const INITIAL: &str = "initial.csv";

/// Where the trimmed data lives (tests only: the game never reads it).
pub(super) fn data_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join("usim_data")
}

/// Fragments are summarised every this many frames (the R3 recordings' `allBodiesEvery`).
pub(super) const FRAGMENT_STATS_EVERY: i64 = 10;

/// The quantiles `FragmentStats` keeps (nearest rank).
pub(super) const QUANTILES: [f64; 3] = [0.1, 0.5, 0.9];

/// Golden-traces §4's "Rel": |a − b| / max(|a|, |b|), 0 when both are 0.
pub(super) fn rel(a: f64, b: f64) -> f64 {
    let m = a.abs().max(b.abs());
    if m == 0.0 {
        0.0
    } else {
        (a - b).abs() / m
    }
}

/// Which creator made a fragment, as far as the comparisons go: the tier-1 creators the port has (impact and total
/// fragmentation), or a later phase's, whose fragments every other row leaves out so that it compares like with like.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FragmentKind {
    /// Impact or total fragmentation (frag §5.3, §5.5).
    Built,
    /// Surface shedding (`SurfaceFragmentationSystem`, frag §5.4, `shedding`): in a recording, a birth whose centre is `R − r`
    /// from a starting body's (`off = dir · (R − r)`, where impact fragments sit at `R − 1.5 r` and volatiles at `R`).
    Shed,
    /// Volatilization (`VolatilizationSystem`, frag §5.9, P7): in a recording, a birth with the same `mass` and `density`
    /// as another of its frame (each of a body's `n` fragments gets `lost / n`, where the other creators draw every
    /// volume at random).
    Volatile,
}

/// One fragment as `FragmentStats` reads it: mass, `density`, position, velocity, kind.
pub(super) type FragmentSample = (f64, f64, DVec3, DVec3, FragmentKind);

/// Golden-traces §3's fragment statistics at one frame: every body that is not a starting body, alive; the fragments of
/// later phases (`FragmentKind`) only in their own count and mass.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct FragmentStats {
    pub frame: i64,
    /// The `FragmentKind::Built` fragments: count, kg, Σ m v, the quantiles.
    pub count: usize,
    /// kg.
    pub mass: f64,
    /// Σ m v, kg m/s.
    pub momentum: DVec3,
    /// The gas fragments (`Density.IsGas`: below 2000 kg/m³, the ones `ExpansionSystem` grows, mat §5.10): count, kg.
    pub gas_count: usize,
    pub gas_mass: f64,
    /// kg, at `QUANTILES`.
    pub mass_q: [f64; 3],
    /// m/s, relative to the primary (the heaviest starting body alive); NaN without fragments or primary.
    pub speed_q: [f64; 3],
    /// m, from the primary's centre.
    pub distance_q: [f64; 3],
    /// The `FragmentKind::Shed` fragments: count, kg.
    pub shed_count: usize,
    pub shed_mass: f64,
    /// The `FragmentKind::Volatile` fragments: count, kg.
    pub volatile_count: usize,
    pub volatile_mass: f64,
}

fn quantiles(mut values: Vec<f64>) -> [f64; 3] {
    if values.is_empty() {
        return [f64::NAN; 3];
    }
    values.sort_by(f64::total_cmp);
    QUANTILES.map(|q| values[((values.len() - 1) as f64 * q).round() as usize])
}

impl FragmentStats {
    /// From each fragment and the primary's (position, velocity).
    pub(super) fn new(frame: i64, fragments: impl Iterator<Item = FragmentSample>, primary: Option<(DVec3, DVec3)>) -> FragmentStats {
        let (mut count, mut mass, mut momentum, mut gas_count, mut gas_mass) = (0, 0.0, DVec3::ZERO, 0, 0.0);
        let (mut shed_count, mut shed_mass, mut volatile_count, mut volatile_mass) = (0, 0.0, 0, 0.0);
        let (mut masses, mut speeds, mut distances) = (Vec::new(), Vec::new(), Vec::new());
        for (m, density, p, v, kind) in fragments {
            match kind {
                FragmentKind::Built => {}
                FragmentKind::Shed => {
                    shed_count += 1;
                    shed_mass += m;
                    continue;
                }
                FragmentKind::Volatile => {
                    volatile_count += 1;
                    volatile_mass += m;
                    continue;
                }
            }
            count += 1;
            mass += m;
            momentum += v * m;
            if density < 2000.0 {
                gas_count += 1;
                gas_mass += m;
            }
            masses.push(m);
            if let Some((pp, pv)) = primary {
                speeds.push((v - pv).length());
                distances.push((p - pp).length());
            }
        }
        FragmentStats {
            frame,
            count,
            mass,
            momentum,
            gas_count,
            gas_mass,
            mass_q: quantiles(masses),
            speed_q: quantiles(speeds),
            distance_q: quantiles(distances),
            shed_count,
            shed_mass,
            volatile_count,
            volatile_mass,
        }
    }

    pub(super) const CSV_HEADER: &'static str = "frame,count,mass,momX,momY,momZ,gas_count,gas_mass,mass_q10,mass_q50,mass_q90,\
        speed_q10,speed_q50,speed_q90,distance_q10,distance_q50,distance_q90,shed_count,shed_mass,volatile_count,volatile_mass";

    pub(super) fn to_csv(&self) -> String {
        let mut cols = vec![self.frame.to_string(), self.count.to_string(), format!("{:e}", self.mass)];
        cols.extend(self.momentum.to_array().iter().map(|x| format!("{x:e}")));
        cols.push(self.gas_count.to_string());
        cols.push(format!("{:e}", self.gas_mass));
        cols.extend(self.mass_q.iter().chain(&self.speed_q).chain(&self.distance_q).map(|x| format!("{x:e}")));
        cols.push(self.shed_count.to_string());
        cols.push(format!("{:e}", self.shed_mass));
        cols.push(self.volatile_count.to_string());
        cols.push(format!("{:e}", self.volatile_mass));
        cols.join(",")
    }

    fn from_csv(line: &str) -> FragmentStats {
        let c: Vec<&str> = line.split(',').collect();
        let q = |i: usize| [num(c[i]), num(c[i + 1]), num(c[i + 2])];
        FragmentStats {
            frame: int(c[0]),
            count: int(c[1]) as usize,
            mass: num(c[2]),
            momentum: DVec3::new(num(c[3]), num(c[4]), num(c[5])),
            gas_count: int(c[6]) as usize,
            gas_mass: num(c[7]),
            mass_q: q(8),
            speed_q: q(11),
            distance_q: q(14),
            shed_count: int(c[17]) as usize,
            shed_mass: num(c[18]),
            volatile_count: int(c[19]) as usize,
            volatile_mass: num(c[20]),
        }
    }
}

pub(super) fn num(s: &str) -> f64 {
    s.parse().unwrap_or_else(|_| panic!("not a number: {s:?}"))
}

pub(super) fn int(s: &str) -> i64 {
    s.parse().unwrap_or_else(|_| panic!("not an integer: {s:?}"))
}

fn opt_f32(s: &str) -> Option<f32> {
    (!s.is_empty()).then(|| s.parse().unwrap_or_else(|_| panic!("not a float: {s:?}")))
}

/// One starting body's row of `frames.csv` (golden-traces §1).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct BodyRow {
    pub frame: i64,
    pub index: i32,
    pub version: i32,
    pub name: String,
    pub mass: f64,
    pub radius: f64,
    pub density: f64,
    pub p: DVec3,
    pub v: DVec3,
    pub w: DVec3,
    pub tcore: Option<f32>,
    pub tsurf: Option<f32>,
    /// `MaterialBucket` masses per material id, in the recorded order.
    pub comp: Vec<(i32, f64)>,
    /// 0 on the frame the body disappeared (its last known values).
    pub alive: bool,
}

/// The columns of `frames.csv` (golden-traces §1), by name.
pub(super) mod col {
    pub const FRAME: usize = 0;
    pub const INDEX: usize = 4;
    pub const VERSION: usize = 5;
    pub const NAME: usize = 7;
    pub const MASS: usize = 8;
    pub const RADIUS: usize = 9;
    pub const DENSITY: usize = 10;
    pub const P: usize = 11;
    pub const V: usize = 14;
    pub const W: usize = 17;
    pub const TCORE: usize = 20;
    pub const TSURF: usize = 21;
    pub const COMP: usize = 22;
    pub const ALIVE: usize = 23;
    pub const INITIAL: usize = 24;
}

pub(super) fn vec3(c: &[&str], i: usize) -> DVec3 {
    DVec3::new(num(c[i]), num(c[i + 1]), num(c[i + 2]))
}

impl BodyRow {
    pub(super) fn parse(line: &str) -> BodyRow {
        let c: Vec<&str> = line.split(',').collect();
        let comp = c[col::COMP]
            .split(';')
            .filter(|s| !s.is_empty())
            .map(|kv| {
                let (id, mass) = kv.split_once(':').expect("id:mass");
                (int(id) as i32, num(mass))
            })
            .collect();
        BodyRow {
            frame: int(c[col::FRAME]),
            index: int(c[col::INDEX]) as i32,
            version: int(c[col::VERSION]) as i32,
            name: c[col::NAME].to_string(),
            mass: num(c[col::MASS]),
            radius: num(c[col::RADIUS]),
            density: num(c[col::DENSITY]),
            p: vec3(&c, col::P),
            v: vec3(&c, col::V),
            w: vec3(&c, col::W),
            tcore: opt_f32(c[col::TCORE]),
            tsurf: opt_f32(c[col::TSURF]),
            comp,
            alive: c[col::ALIVE] == "1",
        }
    }
}

/// The columns of `summary.csv` the trimmed copy keeps, in this order (golden-traces §1's names).
pub(super) const SUMMARY_COLUMNS: [&str; 13] = [
    "frame", "step", "stepCount", "advance", "simtime", "unityDeltaTime", "targetSpeed", "bodies", "totalMass", "momX",
    "momY", "momZ", "unbudgeted",
];

/// One row of `summary.csv` (golden-traces §1).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct SummaryRow {
    pub frame: i64,
    /// `ElapsedStepCount`.
    pub step: i64,
    /// Substeps this frame.
    pub step_count: i32,
    pub advance: f64,
    pub simtime: f64,
    pub unity_delta_time: f32,
    pub target_speed: f64,
    pub bodies: usize,
    pub total_mass: f64,
    /// Σ m v over every body, kg m/s.
    pub momentum: DVec3,
    pub unbudgeted: bool,
}

impl SummaryRow {
    /// A trimmed row (`SUMMARY_COLUMNS`).
    fn parse(line: &str) -> SummaryRow {
        let c: Vec<&str> = line.split(',').collect();
        assert_eq!(c.len(), SUMMARY_COLUMNS.len(), "{line}");
        SummaryRow {
            frame: int(c[0]),
            step: int(c[1]),
            step_count: int(c[2]) as i32,
            advance: num(c[3]),
            simtime: num(c[4]),
            unity_delta_time: c[5].parse().expect("unityDeltaTime"),
            target_speed: num(c[6]),
            bodies: int(c[7]) as usize,
            total_mass: num(c[8]),
            momentum: vec3(&c, 9),
            unbudgeted: c[12] == "1",
        }
    }
}

/// The births and deaths of the bodies that are not starting bodies, in one frame. The fragments of later phases
/// (`FragmentKind`; their deaths by their ids) are counted only in the `shed_*` and `volatile_*` columns; `gas_*` count
/// the other ones whose `density` (constant in US, golden-traces §4) is below 2000 kg/m³ (`Density.IsGas`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct FragmentEvents {
    pub births: usize,
    /// kg, summed in file order.
    pub birth_mass: f64,
    pub deaths: usize,
    pub death_mass: f64,
    pub gas_births: usize,
    pub gas_deaths: usize,
    pub shed_births: usize,
    /// kg, summed in file order.
    pub shed_birth_mass: f64,
    pub shed_deaths: usize,
    pub volatile_births: usize,
    /// kg, summed in file order.
    pub volatile_birth_mass: f64,
    pub volatile_deaths: usize,
}

impl FragmentEvents {
    pub(super) const CSV_HEADER: &'static str =
        "frame,births,birth_mass,deaths,death_mass,gas_births,gas_deaths,shed_births,shed_birth_mass,shed_deaths,\
         volatile_births,volatile_birth_mass,volatile_deaths";

    pub(super) fn to_csv(&self, frame: i64) -> String {
        format!(
            "{frame},{},{:e},{},{:e},{},{},{},{:e},{},{},{:e},{}",
            self.births,
            self.birth_mass,
            self.deaths,
            self.death_mass,
            self.gas_births,
            self.gas_deaths,
            self.shed_births,
            self.shed_birth_mass,
            self.shed_deaths,
            self.volatile_births,
            self.volatile_birth_mass,
            self.volatile_deaths
        )
    }

    fn from_csv(line: &str) -> (i64, FragmentEvents) {
        let c: Vec<&str> = line.split(',').collect();
        let e = FragmentEvents {
            births: int(c[1]) as usize,
            birth_mass: num(c[2]),
            deaths: int(c[3]) as usize,
            death_mass: num(c[4]),
            gas_births: int(c[5]) as usize,
            gas_deaths: int(c[6]) as usize,
            shed_births: int(c[7]) as usize,
            shed_birth_mass: num(c[8]),
            shed_deaths: int(c[9]) as usize,
            volatile_births: int(c[10]) as usize,
            volatile_birth_mass: num(c[11]),
            volatile_deaths: int(c[12]) as usize,
        };
        (int(c[0]), e)
    }
}

/// One `masschange` row of `events.csv`: a starting body's mass at the end of a frame and that frame's change.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct MassChange {
    pub frame: i64,
    pub index: i32,
    pub version: i32,
    /// kg.
    pub mass: f64,
    /// kg (`detail`).
    pub change: f64,
}

impl MassChange {
    pub(super) const CSV_HEADER: &'static str = "frame,index,version,mass,detail";

    fn from_csv(line: &str) -> MassChange {
        let c: Vec<&str> = line.split(',').collect();
        MassChange { frame: int(c[0]), index: int(c[1]) as i32, version: int(c[2]) as i32, mass: num(c[3]), change: num(c[4]) }
    }
}

/// One scene's trimmed recording.
pub(super) struct Trace {
    pub scene: String,
    /// The starting bodies' rows, in file order (frame by frame; within a frame in the recording's order).
    pub bodies: Vec<BodyRow>,
    /// By frame.
    pub summary: Vec<SummaryRow>,
    pub fragment_events: BTreeMap<i64, FragmentEvents>,
    /// (frame, index, version) of each starting body's `death` event.
    pub starting_deaths: Vec<(i64, i32, i32)>,
    pub masschange: Vec<MassChange>,
    pub fragments: Vec<FragmentStats>,
    pub values: BTreeMap<String, String>,
    /// The other bodies present at frame 0 (`INITIAL`, R8 only; empty for every other scene).
    pub initial: Vec<BodyRow>,
}

/// The lines of a trimmed file after its tool line and its column header.
fn data_lines(scene: &str, file: &str) -> Vec<String> {
    let path = data_dir().join(scene).join(file);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut lines = text.lines();
    assert_eq!(lines.next(), Some(HEADER), "{}", path.display());
    lines.next().expect("a column header");
    lines.map(str::to_string).collect()
}

impl Trace {
    pub(super) fn load(scene: &str) -> Trace {
        let fragment_events = data_lines(scene, FRAGMENT_EVENTS).iter().map(|l| FragmentEvents::from_csv(l)).collect();
        let starting_deaths = data_lines(scene, STARTING_DEATHS)
            .iter()
            .map(|l| {
                let c: Vec<&str> = l.split(',').collect();
                (int(c[0]), int(c[3]) as i32, int(c[4]) as i32)
            })
            .collect();
        let values = data_lines(scene, SCENE)
            .iter()
            .map(|l| {
                let (k, v) = l.split_once(',').expect("key,value");
                (k.to_string(), v.to_string())
            })
            .collect();
        let summary: Vec<SummaryRow> = data_lines(scene, SUMMARY).iter().map(|l| SummaryRow::parse(l)).collect();
        assert!(summary.iter().enumerate().all(|(i, r)| r.frame == i as i64), "{scene}: summary rows by frame");
        Trace {
            scene: scene.to_string(),
            bodies: data_lines(scene, BODIES).iter().map(|l| BodyRow::parse(l)).collect(),
            summary,
            fragment_events,
            starting_deaths,
            masschange: data_lines(scene, MASSCHANGE).iter().map(|l| MassChange::from_csv(l)).collect(),
            fragments: data_lines(scene, FRAGMENTS).iter().map(|l| FragmentStats::from_csv(l)).collect(),
            values,
            initial: if data_dir().join(scene).join(INITIAL).exists() {
                data_lines(scene, INITIAL).iter().map(|l| BodyRow::parse(l)).collect()
            } else {
                Vec::new()
            },
        }
    }

    /// A `scene.csv` value, as recorded.
    pub(super) fn value(&self, key: &str) -> &str {
        self.values.get(key).unwrap_or_else(|| panic!("{}: no {key} in {SCENE}", self.scene))
    }

    pub(super) fn value_f64(&self, key: &str) -> f64 {
        num(self.value(key))
    }

    pub(super) fn value_bool(&self, key: &str) -> bool {
        match self.value(key) {
            "true" | "True" => true,
            "false" | "False" => false,
            v => panic!("{}: {key} = {v:?} is not a bool", self.scene),
        }
    }

    /// The starting bodies' rows at frame 0, in the recording's order: the order every replay keeps.
    pub(super) fn starting(&self) -> Vec<&BodyRow> {
        self.bodies.iter().filter(|r| r.frame == 0).collect()
    }

    /// Starting body `k`'s row at `frame` (its `alive = 0` row on the frame it disappeared); `None` after that.
    pub(super) fn row(&self, k: usize, frame: i64) -> Option<&BodyRow> {
        let start = self.starting()[k];
        self.bodies.iter().find(|r| r.frame == frame && r.index == start.index && r.version == start.version)
    }

    pub(super) fn last_frame(&self) -> i64 {
        self.summary.last().map_or(0, |r| r.frame)
    }
}
