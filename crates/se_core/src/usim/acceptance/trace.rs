//! The trimmed golden traces in `crates/se_core/tests/usim_data/<scene>/` (written by `trim::trim_usim_traces`): their
//! file names, their reader, and the fragment statistics both the tool and the replays compute the same way.
//!
//! Files per scene (golden-traces §1 for the recorded columns):
//! - `bodies.csv`: every row of `frames.csv` whose `initial` is 1 (the starting bodies, every frame), as recorded;
//! - `summary.csv`: `summary.csv` whole;
//! - `fragment_events.csv`: per frame with any, the births and deaths of the other bodies (count and summed `mass`);
//! - `starting_deaths.csv`: the `death` rows of `events.csv` for the starting bodies, as recorded;
//! - `fragments.csv`: every 10th frame, the fragments' statistics of golden-traces §3 (`FragmentStats`);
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
pub(super) const FRAGMENTS: &str = "fragments.csv";
pub(super) const SCENE: &str = "scene.csv";
pub(super) const REPEAT: &str = "repeat.csv";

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

/// Golden-traces §3's fragment statistics at one frame: every body that is not a starting body, alive.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct FragmentStats {
    pub frame: i64,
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
}

fn quantiles(mut values: Vec<f64>) -> [f64; 3] {
    if values.is_empty() {
        return [f64::NAN; 3];
    }
    values.sort_by(f64::total_cmp);
    QUANTILES.map(|q| values[((values.len() - 1) as f64 * q).round() as usize])
}

impl FragmentStats {
    /// From each fragment's (mass, density, position, velocity) and the primary's (position, velocity).
    pub(super) fn new(
        frame: i64,
        fragments: impl Iterator<Item = (f64, f64, DVec3, DVec3)>,
        primary: Option<(DVec3, DVec3)>,
    ) -> FragmentStats {
        let (mut count, mut mass, mut momentum, mut gas_count, mut gas_mass) = (0, 0.0, DVec3::ZERO, 0, 0.0);
        let (mut masses, mut speeds, mut distances) = (Vec::new(), Vec::new(), Vec::new());
        for (m, density, p, v) in fragments {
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
        }
    }

    pub(super) const CSV_HEADER: &'static str = "frame,count,mass,momX,momY,momZ,gas_count,gas_mass,mass_q10,mass_q50,mass_q90,\
        speed_q10,speed_q50,speed_q90,distance_q10,distance_q50,distance_q90";

    pub(super) fn to_csv(&self) -> String {
        let mut cols = vec![self.frame.to_string(), self.count.to_string(), format!("{:e}", self.mass)];
        cols.extend(self.momentum.to_array().iter().map(|x| format!("{x:e}")));
        cols.push(self.gas_count.to_string());
        cols.push(format!("{:e}", self.gas_mass));
        cols.extend(self.mass_q.iter().chain(&self.speed_q).chain(&self.distance_q).map(|x| format!("{x:e}")));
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
    pub momentum: DVec3,
    pub unbudgeted: bool,
}

impl SummaryRow {
    fn parse(line: &str) -> SummaryRow {
        let c: Vec<&str> = line.split(',').collect();
        SummaryRow {
            frame: int(c[0]),
            step: int(c[1]),
            step_count: int(c[2]) as i32,
            advance: num(c[3]),
            simtime: num(c[4]),
            unity_delta_time: c[5].parse().expect("unityDeltaTime"),
            target_speed: num(c[7]),
            bodies: int(c[8]) as usize,
            total_mass: num(c[9]),
            momentum: vec3(&c, 10),
            unbudgeted: c[19] == "1",
        }
    }
}

/// The births and deaths of the bodies that are not starting bodies, in one frame; `gas_*` count those whose
/// `density` (constant in US, golden-traces §4) is below 2000 kg/m³ (`Density.IsGas`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct FragmentEvents {
    pub births: usize,
    /// kg, summed in file order.
    pub birth_mass: f64,
    pub deaths: usize,
    pub death_mass: f64,
    pub gas_births: usize,
    pub gas_deaths: usize,
}

impl FragmentEvents {
    pub(super) const CSV_HEADER: &'static str = "frame,births,birth_mass,deaths,death_mass,gas_births,gas_deaths";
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
    pub fragments: Vec<FragmentStats>,
    pub values: BTreeMap<String, String>,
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
        let fragment_events = data_lines(scene, FRAGMENT_EVENTS)
            .iter()
            .map(|l| {
                let c: Vec<&str> = l.split(',').collect();
                let e = FragmentEvents {
                    births: int(c[1]) as usize,
                    birth_mass: num(c[2]),
                    deaths: int(c[3]) as usize,
                    death_mass: num(c[4]),
                    gas_births: int(c[5]) as usize,
                    gas_deaths: int(c[6]) as usize,
                };
                (int(c[0]), e)
            })
            .collect();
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
            fragments: data_lines(scene, FRAGMENTS).iter().map(|l| FragmentStats::from_csv(l)).collect(),
            values,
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
