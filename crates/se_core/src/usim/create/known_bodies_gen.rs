//! The tool test that writes `known_bodies.rs` from the decompile's decoded database (BC §6.2, `data/t21/addpanel_*.csv`,
//! decoded from `ubox.db` by `tools/t21_db_addbody.py`). Run it with
//! `cargo test -p se_core gen_usim_known_bodies -- --ignored` (decompile path: `US_DECOMP`).
//!
//! Every composition of the Solar System in `ubox.db` is in these CSVs: a query of the whole database finds
//! `CompositionString` only in 10 `Planets` rows and 9 `Moons` rows, all on the Add panel, and SSO fractions in 7
//! rows, of which 4 are on the panel (Ceres, 2014 RC, 1P/Halley, 109P/Swift-Tuttle). Left out, as they are not in the
//! decoded CSVs: 2012 TC4 (rock 1.0), C/2013 A1 (Siding Spring) (rock 0.5, water 0.5) and C/2022 E3 (ZTF) (rock 0.3,
//! water 0.7).

use std::fmt::Write as _;

use crate::usim::materials::materials;

/// One CSV file as rows of named cells. The decoded files have no quoted cells (checked: a cell count mismatch fails).
fn read_csv(path: &std::path::Path) -> Vec<std::collections::HashMap<String, String>> {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut lines = text.lines();
    let header: Vec<String> = lines.next().expect("a header").split(',').map(str::to_string).collect();
    lines
        .filter(|l| !l.is_empty())
        .map(|l| {
            let cells: Vec<&str> = l.split(',').collect();
            assert_eq!(cells.len(), header.len(), "{}: {l}", path.display());
            header.iter().cloned().zip(cells.iter().map(|c| c.to_string())).collect()
        })
        .collect()
}

/// A number from the file's own text (`str::parse`, exact for 17-digit values), written back as a Rust literal.
fn num(row: &std::collections::HashMap<String, String>, key: &str) -> String {
    let text = row.get(key).unwrap_or_else(|| panic!("no column {key}"));
    let v: f64 = text.trim().parse().unwrap_or_else(|e| panic!("{key} = {text:?}: {e}"));
    format!("{v:?}")
}

/// The `materials` constant of a material name (`"Sulfur Dioxide"` → `SULFUR_DIOXIDE`), checked against the table.
fn material_const(name: &str) -> String {
    assert!(materials().iter().any(|m| m.name == name), "no material {name:?}");
    name.to_uppercase().replace(' ', "_")
}

/// BC §5.1: `CompositionString` parts (`"Name: f / Name: f"`, names trimmed, parts without a ':' skipped as
/// `DatabaseToMoon` does).
fn composition_string(text: &str) -> Vec<(String, String)> {
    text.split('/')
        .filter_map(|part| {
            let mut it = part.split(':');
            let name = it.next()?.trim();
            let f: f64 = it.next()?.trim().parse().unwrap_or_else(|e| panic!("{part:?}: {e}"));
            Some((material_const(name), format!("{f:?}")))
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn entry(
    out: &mut String,
    names: &[&str],
    kind: &str,
    row: &std::collections::HashMap<String, String>,
    composition: &[(String, String)],
    temperature: &str,
    ra: &str,
    dec: &str,
    angular_frequency: &str,
) {
    let names: Vec<String> = names.iter().map(|n| format!("{n:?}")).collect();
    let comp: Vec<String> = composition.iter().map(|(m, f)| format!("({m}, {f})")).collect();
    let ratio: f32 = row["ElevationToRadiusRatio"].trim().parse().expect("a ratio");
    writeln!(out, "    KnownBody {{").unwrap();
    writeln!(out, "        names: &[{}],", names.join(", ")).unwrap();
    writeln!(out, "        kind: KnownKind::{kind},").unwrap();
    writeln!(out, "        mass: {},", num(row, "Mass")).unwrap();
    writeln!(out, "        radius: {},", num(row, "Radius")).unwrap();
    writeln!(out, "        composition: &[{}],", comp.join(", ")).unwrap();
    writeln!(out, "        albedo: {},", num(row, "Albedo")).unwrap();
    writeln!(out, "        temperature: {temperature},").unwrap();
    writeln!(out, "        age: {},", num(row, "Age")).unwrap();
    writeln!(out, "        rotation_period: {},", num(row, "RotationPeriod")).unwrap();
    writeln!(out, "        ra_rotation_axis: {ra},").unwrap();
    writeln!(out, "        dec_rotation_axis: {dec},").unwrap();
    writeln!(out, "        angular_frequency: {angular_frequency},").unwrap();
    writeln!(out, "        elevation_to_radius_ratio: {ratio:?},").unwrap();
    writeln!(out, "        j2: {},", num(row, "J2")).unwrap();
    // therm §3.2: the atmosphere's gas and the magnetic field (columns only some tables have; 0 where missing).
    let optional = |key: &str| if row.contains_key(key) { num(row, key) } else { "0.0".to_string() };
    writeln!(out, "        mean_molecular_weight_dry_air: {},", optional("MeanMolecularWeightDryAir")).unwrap();
    writeln!(out, "        degrees_of_freedom: {},", optional("DegreesOfFreedom")).unwrap();
    writeln!(out, "        magnetic_field: {},", optional("MagneticField")).unwrap();
    writeln!(out, "    }},").unwrap();
}

#[test]
#[ignore = "tool: reads the decompile's data/t21 and rewrites create/known_bodies.rs"]
fn gen_usim_known_bodies() {
    let root = std::env::var("US_DECOMP").unwrap_or_else(|_| "C:/Users/liamw/Desktop/us decomp".to_string());
    let data = std::path::Path::new(&root).join("data").join("t21");
    let mut body = String::new();
    let mut count = 0;
    for row in read_csv(&data.join("addpanel_Planets.csv")) {
        if row["CompositionString"].is_empty() {
            continue;
        }
        let comp = composition_string(&row["CompositionString"]);
        let (t, ra, dec) = (num(&row, "Temperature"), num(&row, "RARotationAxis"), num(&row, "DeclinationRotationAxis"));
        entry(&mut body, &[&row["Name"]], "Planet", &row, &comp, &t, &ra, &dec, "0.0");
        count += 1;
    }
    for row in read_csv(&data.join("addpanel_Moons.csv")) {
        if row["CompositionString"].is_empty() {
            continue;
        }
        let comp = composition_string(&row["CompositionString"]);
        let (ra, dec) = (num(&row, "RightAscensionRotationAxis"), num(&row, "DeclinationRotationAxis"));
        let af = num(&row, "AngularFrequency");
        entry(&mut body, &[&row["Name"]], "Moon", &row, &comp, "0.0", &ra, &dec, &af);
        count += 1;
    }
    for row in read_csv(&data.join("addpanel_SolarSystemObjects.csv")) {
        // BC §5.4: `IronFraction@Iron, RockFraction@Silicate, WaterFraction@Water, HydrogenFraction@Hydrogen`.
        let parts = [("IronFraction", "Iron"), ("RockFraction", "Silicate"), ("WaterFraction", "Water"), ("HydrogenFraction", "Hydrogen")];
        let comp: Vec<(String, String)> = parts
            .iter()
            .filter(|(col, _)| row[*col].trim().parse::<f64>().expect("a fraction") > 0.0)
            .map(|(col, mat)| (material_const(mat), num(&row, col)))
            .collect();
        if comp.is_empty() {
            continue;
        }
        let mut names = vec![row["Name"].as_str()];
        if row["FullName"] != row["Name"] {
            names.push(&row["FullName"]);
        }
        let (ra, dec) = (num(&row, "RightAscensionRotationAxis"), num(&row, "DeclinationRotationAxis"));
        let af = num(&row, "AngularFrequency");
        entry(&mut body, &names, "SolarSystemObject", &row, &comp, "0.0", &ra, &dec, &af);
        count += 1;
    }
    let mut used: Vec<String> = Vec::new();
    for line in body.lines().filter(|l| l.contains("composition: ")) {
        for m in materials() {
            let c = material_const(m.name);
            if line.contains(&format!("({c},")) && !used.contains(&c) {
                used.push(c);
            }
        }
    }
    used.sort();
    let mut out = String::new();
    writeln!(out, "// Written by the tool test gen_usim_known_bodies; do not edit.").unwrap();
    writeln!(out, "//! US's Solar System bodies with a composition of their own (BC §6.2), from the decompile's").unwrap();
    writeln!(out, "//! `data/t21/addpanel_*.csv`.").unwrap();
    writeln!(out).unwrap();
    writeln!(out, "use super::known::{{KnownBody, KnownKind}};").unwrap();
    writeln!(out, "use crate::usim::materials::{{{}}};", used.join(", ")).unwrap();
    writeln!(out).unwrap();
    writeln!(out, "pub(super) const KNOWN_BODIES: [KnownBody; {count}] = [").unwrap();
    out.push_str(&body);
    writeln!(out, "];").unwrap();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/usim/create/known_bodies.rs");
    std::fs::write(&path, out).unwrap();
    println!("wrote {count} bodies to {}", path.display());
}
