//! The tool test `trim_usim_traces`: trims the decompile's golden traces (golden-traces §1) into the small files of
//! `crates/se_core/tests/usim_data/` that the acceptance tests read (`trace.rs` lists them). Run it once after the
//! recordings change: `cargo test -p se_core --release trim_usim_traces -- --ignored` (the decompile's path is the
//! `US_DECOMP` variable, default `C:/Users/liamw/Desktop/us decomp`). Recorded numbers are copied as text, so nothing
//! is re-rounded; computed ones (sums, quantiles, the R5 differences) are parsed with `str::parse` and written in
//! Rust's shortest round-trip form.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;
use std::io::BufRead;
use std::path::{Path, PathBuf};

use glam::DVec3;

use super::compare::spin_rel;
use super::trace::{
    self, col, int, num, rel, vec3, FragmentEvents, FragmentKind, FragmentSample, FragmentStats, MassChange,
    FRAGMENT_STATS_EVERY, HEADER,
};
use super::{BLACK_HOLE_SCENE, BLACK_HOLE_STARTING, ROCHE_SCENES, ROCHE_STARTING, SCENES};

/// The R5 run kept whole, and the other three (golden-traces §2, §4).
const R5_KEPT: &str = "R5/R5_burst1/R5_earth_moon_10kms";
const R5_OTHERS: [(&str, &str); 3] = [
    ("burst2", "R5/R5_burst2/R5_earth_moon_10kms"),
    ("noburst", "R5/R5_noburst/R5_earth_moon_10kms"),
    ("noburst_attempt1", "R5/R5_noburst_attempt1/R5_earth_moon_10kms"),
];

/// Golden-traces §4's frame ranges.
pub(super) const RANGES: [(i64, i64); 3] = [(0, 59), (60, 119), (120, 599)];

/// The `scene.json` values a replay reads: (section, keys). A section `""` is a top-level value.
const SCENE_VALUES: [(&str, &[&str]); 8] = [
    (
        "SimulationConfig",
        &[
            "G", "TimestepTolerance", "DesiredDelta", "EnableSimGravity", "EnableNBodyGravity", "EnableCollision",
            "EnableFragmentation", "EnableVolatiles", "EnableHeating", "EnableDeformation", "FragmentationFlags",
            "EnableGasExpansion", "EnableBlackHoleEvaporation", "Adaptive", "MinSubsteps", "MaxSubsteps", "TargetMinFPS",
            "UnbudgetedSubstepping", "TidalLockingMultiplier", "FrictionCoefficient", "NormalTangentialFrictionRatio",
            "GasFragmentsDensityFactor",
        ],
    ),
    ("HermiteIntegration", &["iterations", "tolerance"]),
    (
        "settings",
        &[
            "EnableGravity", "EnableSimGravity", "SavedNBodyGravity", "EnableCollisions", "EnableFragments",
            "EnableVolatiles", "EnableHeating", "EnableDeformation", "EnableCollisionFragments", "EnableSpinFragmentation",
            "EnableRocheFragmentation", "EnableTotalBodyFragmentation", "EnableSurfaceFragmentation",
            "ParticleExpansionEnabled", "EnableBlackHoleEvaporation", "TidalLockingMultiplier", "PhysicsBreakoutTime",
            "EnhancedOrbitStability", "OrbitalSafeTimestepMode", "MaxCorrectionIterations", "CoolingEnabled",
            "EnableSurfaceHeating", "StarHeating", "SupernovaHeating", "FusionHeating", "AtmosphereHeating", "TidalHeating",
            "GasDragHeating", "RamPressureHeating", "CMBHeating", "CMBTemperature", "EnablePhases",
        ],
    ),
    ("simulation", &["Tolerance", "AdaptiveIntegration", "savedGravity", "TargetTimeStepPerRealSec", "FPS", "EnableBudgetReduction"]),
    ("NBodyGlobalOptions", &["gravitationalConstant", "availableFragments"]),
    ("Budget", &["MaxAttracting", "MaxNonAttracting"]),
    ("FPSCounter", &["FPS"]),
    ("", &["DOTS.ConfigurationSystem.ForceUnbudgetedSubstepping"]),
];

fn decompile() -> PathBuf {
    PathBuf::from(std::env::var("US_DECOMP").unwrap_or_else(|_| "C:/Users/liamw/Desktop/us decomp".to_string()))
        .join("runtime")
        .join("captures")
}

fn lines(path: &Path) -> impl Iterator<Item = String> + use<> {
    let file = std::fs::File::open(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    std::io::BufReader::new(file).lines().map(|l| l.expect("a line"))
}

/// A trimmed file: the tool line, the column header, the rows.
fn write(dir: &Path, name: &str, header: &str, rows: &[String]) -> u64 {
    let mut text = format!("{HEADER}\n{header}\n");
    for r in rows {
        text.push_str(r);
        text.push('\n');
    }
    std::fs::write(dir.join(name), &text).unwrap_or_else(|e| panic!("{name}: {e}"));
    text.len() as u64
}

/// How one recording is trimmed: where its `scene.json` is, the frame the trimmed copy starts at (frame 0 of the copy;
/// earlier frames are dropped and every frame number is shifted down by it), the starting bodies' names (`None`: the
/// bodies present on frame 0, `initial = 1`), and whether the other bodies of that first frame are kept whole in
/// `initial.csv` (a scene whose frame 0 already holds fragments the replay must rebuild: R8).
struct Trim<'a> {
    scene_json: PathBuf,
    first: i64,
    starting: Option<&'a [&'a str]>,
    initial: bool,
}

/// A fragment's (index, version), as recorded (text).
type Key = (String, String);

fn key(c: &[&str]) -> Key {
    (c[col::INDEX].to_string(), c[col::VERSION].to_string())
}

/// One frame's rows of `frames.csv`, split into starting bodies and the rest; `frame` is the recording's.
struct FrameRows {
    frame: i64,
    starting: Vec<String>,
    others: Vec<String>,
}

/// `frames.csv` frame by frame (rows of one frame are consecutive), split by `starting`'s (index, version)s.
fn frames(path: &Path, starting: HashSet<Key>) -> (String, impl Iterator<Item = FrameRows> + use<>) {
    let mut it = lines(path);
    let header = it.next().expect("frames.csv header");
    let mut it = it.peekable();
    let frames = std::iter::from_fn(move || {
        let first = it.next()?;
        let frame = int(first.split(',').next().unwrap());
        let mut rows = vec![first];
        while it.peek().is_some_and(|l| int(l.split(',').next().unwrap()) == frame) {
            rows.push(it.next().unwrap());
        }
        let (starting, others) = rows.into_iter().partition(|l| starting.contains(&key(&l.split(',').collect::<Vec<_>>())));
        Some(FrameRows { frame, starting, others })
    });
    (header, frames)
}

/// A recorded line with its first field (the frame) shifted down by `first`.
fn renumber(line: &str, first: i64) -> String {
    let (frame, rest) = line.split_once(',').expect("frame,...");
    format!("{},{rest}", int(frame) - first)
}

/// golden-traces §3's fragment statistics from one frame's rows: the alive non-starting bodies, about the heaviest
/// starting body alive.
fn fragment_stats(rows: &FrameRows, kinds: &HashMap<Key, FragmentKind>) -> FragmentStats {
    let split = |l: &String| l.split(',').map(str::to_string).collect::<Vec<String>>();
    let alive = |c: &Vec<String>| c[col::ALIVE] == "1";
    let primary = rows
        .starting
        .iter()
        .map(split)
        .filter(alive)
        .max_by(|a, b| num(&a[col::MASS]).total_cmp(&num(&b[col::MASS])))
        .map(|c| {
            let c: Vec<&str> = c.iter().map(String::as_str).collect();
            (vec3(&c, col::P), vec3(&c, col::V))
        });
    let fragments: Vec<FragmentSample> = rows
        .others
        .iter()
        .map(split)
        .filter(alive)
        .map(|c| {
            let kind = kinds.get(&(c[col::INDEX].clone(), c[col::VERSION].clone())).copied().unwrap_or(FragmentKind::Built);
            let c: Vec<&str> = c.iter().map(String::as_str).collect();
            (num(c[col::MASS]), num(c[col::DENSITY]), vec3(&c, col::P), vec3(&c, col::V), kind)
        })
        .collect();
    FragmentStats::new(rows.frame, fragments.into_iter(), primary)
}

/// `FragmentKind::Volatile`'s test: another birth of the frame has the same `mass` and `density` (text).
fn is_volatile_birth(frame_births: &[Vec<String>], birth: &[String]) -> bool {
    frame_births.iter().filter(|b| b[7] == birth[7] && b[9] == birth[9]).count() >= 2
}

/// `FragmentKind::Shed`'s test on a fragment's row of its first frame: its centre is `R − r` from an alive starting
/// body's, to 1e-6 R (impact fragments sit 0.5 r deeper; fragments are made after the frame's integration, so the rows
/// of that frame hold the places they were made at).
fn is_shed(rows: &FrameRows, fragment: &[&str]) -> bool {
    let p = vec3(fragment, col::P);
    let r = num(fragment[col::RADIUS]);
    rows.starting.iter().any(|l| {
        let c: Vec<&str> = l.split(',').collect();
        let radius = num(c[col::RADIUS]);
        c[col::ALIVE] == "1" && ((p - vec3(&c, col::P)).length() - (radius - r)).abs() < 1e-6 * radius
    })
}

/// The starting bodies' (index, version): on the trim's first frame, the rows of `trim.starting`'s names, or with
/// none the rows whose `initial` is 1.
fn starting_ids(path: &Path, trim: &Trim) -> HashSet<Key> {
    let mut it = lines(path);
    it.next().expect("frames.csv header");
    let keys: HashSet<Key> = it
        .map(|l| l.split(',').map(str::to_string).collect::<Vec<String>>())
        .skip_while(|c| int(&c[col::FRAME]) < trim.first)
        .take_while(|c| int(&c[col::FRAME]) == trim.first)
        .filter(|c| match trim.starting {
            Some(names) => names.contains(&c[col::NAME].as_str()),
            None => c[col::INITIAL] == "1",
        })
        .map(|c| (c[col::INDEX].clone(), c[col::VERSION].clone()))
        .collect();
    assert_eq!(keys.len(), trim.starting.map_or(keys.len(), <[&str]>::len), "{}: the starting bodies", path.display());
    keys
}

/// The `SUMMARY_COLUMNS` of every row of `summary.csv` from the trim's first frame on, as recorded but for the frame.
fn summary(path: &Path, first: i64) -> (String, Vec<String>) {
    let mut it = lines(path);
    let header: Vec<String> = it.next().expect("summary header").split(',').map(str::to_string).collect();
    let pick: Vec<usize> = trace::SUMMARY_COLUMNS
        .iter()
        .map(|name| header.iter().position(|h| h == name).unwrap_or_else(|| panic!("summary.csv has no {name}")))
        .collect();
    let rows = it
        .filter(|l| int(l.split(',').next().unwrap()) >= first)
        .map(|l| {
            let c: Vec<&str> = l.split(',').collect();
            renumber(&pick.iter().map(|&i| c[i]).collect::<Vec<_>>().join(","), first)
        })
        .collect();
    (trace::SUMMARY_COLUMNS.join(","), rows)
}

/// `events.csv` (golden-traces §1: `frame,step,kind,index,version,bodyId,name,mass,radius,density,detail`) per frame,
/// each fragment counted by its kind; the starting bodies' `death` rows as recorded and their `masschange` rows' frame,
/// index, version, mass and detail. The events are those from the trim's first frame on, renumbered; a starting
/// body's own birth on that frame (R4's Moon, added by the test) is not a fragment's. With `starting` given by name
/// (`strict` false) the recorder's other `initial` bodies (R4c's ten fragments of frame 0) have mass changes too: they
/// are left out.
fn per_frame_events(
    events: &[Vec<String>],
    starting: &HashSet<Key>,
    kinds: &HashMap<Key, FragmentKind>,
    strict: bool,
) -> (BTreeMap<i64, FragmentEvents>, Vec<String>, Vec<String>) {
    let (mut per_frame, mut starting_deaths, mut masschange) = (BTreeMap::new(), Vec::new(), Vec::new());
    for c in events {
        let key = (c[3].clone(), c[4].clone());
        if starting.contains(&key) && c[2] == "birth" {
            continue;
        }
        let is_starting = starting.contains(&key);
        let kind = kinds.get(&key).copied().unwrap_or(FragmentKind::Built);
        match c[2].as_str() {
            "death" if is_starting => starting_deaths.push(c.join(",")),
            "death" => {
                let f: &mut FragmentEvents = per_frame.entry(int(&c[0])).or_default();
                match kind {
                    FragmentKind::Built => {
                        f.deaths += 1;
                        f.death_mass += num(&c[7]);
                        f.gas_deaths += (num(&c[9]) < 2000.0) as usize;
                    }
                    FragmentKind::Shed => f.shed_deaths += 1,
                    FragmentKind::Volatile => f.volatile_deaths += 1,
                }
            }
            "birth" => {
                assert!(!is_starting, "a starting body born: {c:?}");
                let f: &mut FragmentEvents = per_frame.entry(int(&c[0])).or_default();
                match kind {
                    FragmentKind::Built => {
                        f.births += 1;
                        f.birth_mass += num(&c[7]);
                        f.gas_births += (num(&c[9]) < 2000.0) as usize;
                    }
                    FragmentKind::Shed => {
                        f.shed_births += 1;
                        f.shed_birth_mass += num(&c[7]);
                    }
                    FragmentKind::Volatile => {
                        f.volatile_births += 1;
                        f.volatile_birth_mass += num(&c[7]);
                    }
                }
            }
            "masschange" if !is_starting && !strict => {}
            "masschange" => {
                assert!(is_starting, "a mass change of a body that is not a starting body: {c:?}");
                masschange.push([&c[0], &c[3], &c[4], &c[7], &c[10]].map(String::as_str).join(","));
            }
            kind => panic!("unknown event kind {kind}"),
        }
    }
    (per_frame, starting_deaths, masschange)
}

/// The `scene.json` values of `SCENE_VALUES`, as recorded (strings as they are, booleans `true`/`false`).
fn scene_values(dir: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(dir.join("scene.json")).expect("scene.json");
    let json: serde_json::Value = serde_json::from_str(&text).expect("scene.json parses");
    let mut rows = Vec::new();
    for (section, keys) in SCENE_VALUES {
        for key in keys {
            let value = if section.is_empty() { &json[key] } else { &json[section][key] };
            let text = match value {
                serde_json::Value::String(s) => s.clone(),
                serde_json::Value::Bool(b) => b.to_string(),
                v => panic!("{section}.{key}: {v:?} is neither a string nor a bool"),
            };
            rows.push(if section.is_empty() { format!("{key},{text}") } else { format!("{section}.{key},{text}") });
        }
    }
    rows
}

/// Trims one scene into `out`; returns the bytes written.
fn trim_scene(source: &Path, out: &Path, trim: &Trim) -> u64 {
    std::fs::create_dir_all(out).expect("the scene's folder");
    let mut bytes = 0;
    let first = trim.first;
    let starting = starting_ids(&source.join("frames.csv"), trim);
    let mut it = lines(&source.join("events.csv"));
    let events_header = it.next().expect("events header");
    let events: Vec<Vec<String>> = it
        .map(|l| renumber(&l, first).split(',').map(str::to_string).collect::<Vec<String>>())
        .filter(|c| int(&c[0]) >= 0)
        .collect();
    let mut births: BTreeMap<i64, Vec<Vec<String>>> = BTreeMap::new();
    for c in events.iter().filter(|c| c[2] == "birth") {
        births.entry(int(&c[0])).or_default().push(c.clone());
    }
    // Volatile births from events.csv alone; shed ones from their first frame's rows, met before any later frame's
    // statistics need them.
    let mut kinds: HashMap<Key, FragmentKind> = births
        .values()
        .flat_map(|frame| frame.iter().filter(|b| is_volatile_birth(frame, b)).map(|b| ((b[3].clone(), b[4].clone()), FragmentKind::Volatile)))
        .collect();
    // frames.csv: the starting bodies' rows, and the fragments' statistics every 10th recorded frame (the recordings
    // hold every body only then, golden-traces §1), under the frame's renumbered number.
    let (header, frames) = frames(&source.join("frames.csv"), starting.clone());
    let (mut starting_rows, mut stats) = (Vec::new(), Vec::new());
    for mut rows in frames.skip_while(|rows| rows.frame < first) {
        let recorded = rows.frame;
        rows.frame -= first;
        if trim.initial && rows.frame == 0 {
            // The other bodies of frame 0, every column as recorded: what the replay rebuilds them from.
            let others: Vec<String> = rows.others.iter().map(|l| renumber(l, first)).collect();
            bytes += write(out, trace::INITIAL, &header, &others);
        }
        if let Some(born) = births.get(&rows.frame) {
            let born: HashSet<Key> = born.iter().map(|b| (b[3].clone(), b[4].clone())).collect();
            for l in &rows.others {
                let c: Vec<&str> = l.split(',').collect();
                let key = (c[col::INDEX].to_string(), c[col::VERSION].to_string());
                if born.contains(&key) && !kinds.contains_key(&key) && is_shed(&rows, &c) {
                    kinds.insert(key, FragmentKind::Shed);
                }
            }
        }
        if recorded % FRAGMENT_STATS_EVERY == 0 {
            stats.push(fragment_stats(&rows, &kinds).to_csv());
        }
        starting_rows.extend(rows.starting.iter().map(|l| renumber(l, first)));
    }
    bytes += write(out, trace::BODIES, &header, &starting_rows);
    bytes += write(out, trace::FRAGMENTS, FragmentStats::CSV_HEADER, &stats);
    // events.csv: births and deaths of the others per frame, by kind; the starting bodies' deaths and mass changes.
    let (per_frame, starting_deaths, masschange) = per_frame_events(&events, &starting, &kinds, trim.starting.is_none());
    let rows: Vec<String> = per_frame.iter().map(|(f, x)| x.to_csv(*f)).collect();
    bytes += write(out, trace::FRAGMENT_EVENTS, FragmentEvents::CSV_HEADER, &rows);
    bytes += write(out, trace::STARTING_DEATHS, &events_header, &starting_deaths);
    bytes += write(out, trace::MASSCHANGE, MassChange::CSV_HEADER, &masschange);
    let (summary_header, summary_rows) = summary(&source.join("summary.csv"), first);
    bytes += write(out, trace::SUMMARY, &summary_header, &summary_rows);
    bytes += write(out, trace::SCENE, "key,value", &scene_values(&trim.scene_json));
    bytes
}

/// The starting bodies' values a §4 comparison reads, by (name, frame), from one R5 run (alive rows only).
type Values = BTreeMap<(String, i64), [f64; 14]>;

fn r5_values(source: &Path) -> (Values, usize) {
    let trim = Trim { scene_json: source.to_path_buf(), first: 0, starting: None, initial: false };
    let (_, frames) = frames(&source.join("frames.csv"), starting_ids(&source.join("frames.csv"), &trim));
    let mut values = Values::new();
    for rows in frames {
        for l in &rows.starting {
            let c: Vec<&str> = l.split(',').collect();
            if c[col::ALIVE] != "1" {
                continue;
            }
            let f32_or_nan = |s: &str| if s.is_empty() { f64::NAN } else { s.parse::<f32>().expect("f32") as f64 };
            let p = vec3(&c, col::P);
            let v = vec3(&c, col::V);
            let w = vec3(&c, col::W);
            values.insert(
                (c[col::NAME].to_string(), rows.frame),
                [
                    num(c[col::MASS]),
                    num(c[col::RADIUS]),
                    num(c[col::DENSITY]),
                    f32_or_nan(c[col::TCORE]),
                    f32_or_nan(c[col::TSURF]),
                    p.x,
                    p.y,
                    p.z,
                    v.x,
                    v.y,
                    v.z,
                    w.x,
                    w.y,
                    w.z,
                ],
            );
        }
    }
    let births = lines(&source.join("events.csv")).filter(|l| l.split(',').nth(2) == Some("birth")).count();
    (values, births)
}

/// `repeat.csv`: each other R5 run against the kept one, per quantity of golden-traces §4 and frame range: the largest
/// difference over the starting bodies (position and velocity in m and m/s, spin |Δω| over the kept run's |ω| that
/// frame, the rest "Rel"), and the births.
fn r5_repeat(root: &Path, out: &Path) -> u64 {
    let (kept, kept_births) = r5_values(&root.join(R5_KEPT));
    let mut rows = Vec::new();
    for (run, path) in R5_OTHERS {
        let (other, births) = r5_values(&root.join(path));
        for (first, last) in RANGES {
            let mut worst = [0.0f64; 8];
            for ((name, frame), a) in kept.range((String::new(), first)..) {
                let Some(b) = other.get(&(name.clone(), *frame)) else { continue };
                if *frame < first || *frame > last {
                    continue;
                }
                let d = [
                    rel(a[0], b[0]),
                    rel(a[1], b[1]),
                    rel(a[2], b[2]),
                    if a[3].is_nan() { 0.0 } else { rel(a[3], b[3]) },
                    if a[4].is_nan() { 0.0 } else { rel(a[4], b[4]) },
                    (DVec3::new(a[5], a[6], a[7]) - DVec3::new(b[5], b[6], b[7])).length(),
                    (DVec3::new(a[8], a[9], a[10]) - DVec3::new(b[8], b[9], b[10])).length(),
                    spin_rel(DVec3::new(b[11], b[12], b[13]), DVec3::new(a[11], a[12], a[13])),
                ];
                for (w, x) in worst.iter_mut().zip(d) {
                    *w = w.max(x);
                }
            }
            for (q, w) in ["mass", "radius", "density", "tcore", "tsurf", "position", "velocity", "spin"].iter().zip(worst) {
                rows.push(format!("{run},{q},{first}-{last},{w:e}"));
            }
        }
        rows.push(format!("{run},births,0-599,{births}"));
    }
    rows.push(format!("burst1,births,0-599,{kept_births}"));
    write(out, trace::REPEAT, "run,quantity,frames,value", &rows)
}

#[test]
#[ignore = "a tool: reads the decompile and rewrites tests/usim_data"]
fn trim_usim_traces() {
    let root = decompile();
    let out_root = trace::data_dir();
    let mut report = String::new();
    let mut total = 0;
    for scene in SCENES {
        let source = root.join(scene.source);
        let trim = Trim { scene_json: source.clone(), first: 0, starting: None, initial: false };
        let bytes = trim_scene(&source, &out_root.join(scene.name), &trim);
        total += bytes;
        writeln!(report, "{}: {bytes} bytes", scene.name).unwrap();
    }
    for scene in ROCHE_SCENES {
        let trim = Trim { scene_json: root.join(scene.scene_json), first: scene.first, starting: Some(&ROCHE_STARTING), initial: false };
        let bytes = trim_scene(&root.join(scene.source), &out_root.join(scene.name), &trim);
        total += bytes;
        writeln!(report, "{}: {bytes} bytes", scene.name).unwrap();
    }
    let source = root.join(BLACK_HOLE_SCENE.source);
    let trim = Trim { scene_json: source.clone(), first: 0, starting: Some(&BLACK_HOLE_STARTING), initial: true };
    let bytes = trim_scene(&source, &out_root.join(BLACK_HOLE_SCENE.name), &trim);
    total += bytes;
    writeln!(report, "{}: {bytes} bytes", BLACK_HOLE_SCENE.name).unwrap();
    let bytes = r5_repeat(&root, &out_root.join("R5"));
    total += bytes;
    writeln!(report, "R5 repeat: {bytes} bytes; total {total} bytes").unwrap();
    eprint!("{report}");
    assert!(total < 6_000_000, "the trimmed data must stay under 6 MB: {total} bytes");
}
