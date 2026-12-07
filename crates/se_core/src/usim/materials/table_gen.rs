//! The tool test that writes `table.rs` from the decompile's `data/t08/materials.json` (mat §3.1-§3.2), and the check
//! of the written table against values typed in from mat §3 and `materials-and-structure/materials-table.md`.

use super::{material, materials, EosType, MaterialParams, AMMONIA, DEGENERATE_MATTER, HELIUM, HYDROGEN, IRON};
use super::{METHANE, NITROGEN, SILICATE, WATER};

fn rel(a: f64, b: f64) -> f64 {
    ((a - b) / b).abs()
}

#[test]
fn table_matches_the_spec() {
    // mat §3.2: the 13 materials by `MaterialsByDensityDescending` index (all `Density` values differ).
    let names: Vec<&str> = materials().iter().map(|m| m.name).collect();
    assert_eq!(
        names,
        [
            "Iron",
            "Silicate",
            "Argon",
            "Sulfur Dioxide",
            "Oxygen",
            "Carbon Dioxide",
            "Water",
            "Nitrogen",
            "Ammonia",
            "Methane",
            "Helium",
            "Hydrogen",
            "Degenerate Matter"
        ]
    );
    assert!(materials().windows(2).all(|w| w[0].extended.reference_density_gas > w[1].extended.reference_density_gas));
    assert_eq!(std::mem::size_of::<MaterialParams>(), 88, "the GPU record's stride");
    // Hashcodes and flags (materials-table.md "General").
    assert_eq!(
        (IRON, SILICATE, WATER, NITROGEN, DEGENERATE_MATTER),
        (1846167355, -215752588, -2002547578, -326655047, -1136998762)
    );
    let (fe, si, w, h) =
        (material(IRON).unwrap(), material(SILICATE).unwrap(), material(WATER).unwrap(), material(HYDROGEN).unwrap());
    assert!(!fe.surface_simulated && !si.surface_simulated && w.surface_simulated);
    assert!(!material(DEGENERATE_MATTER).unwrap().surface_simulated);
    assert_eq!((fe.cohesion, si.cohesion, w.cohesion), (1e7, 3e6, 2e5));
    // EOS (10 significant digits in the table).
    assert_eq!(fe.extended.eos, EosType::BirchMurnaghan);
    assert!(rel(fe.extended.reference_density_solid, 9224.955116) < 1e-9);
    assert!(rel(fe.extended.reference_density_liquid, 7490.169153) < 1e-9);
    assert!(rel(fe.extended.bulk_modulus_solid, 1.403456404e11) < 1e-9);
    assert_eq!((fe.extended.bulk_modulus_derivative, fe.extended.reference_density_gas), (5.5, 7874.0));
    assert!(rel(si.extended.reference_density_solid, 3725.981982) < 1e-9);
    // 17-digit cells read exactly from the JSON's text (serde_json's own float parsing was one ulp off on these).
    assert_eq!(fe.extended.bulk_modulus_liquid, 52945148380.667404);
    assert_eq!(material(METHANE).unwrap().extended.bulk_modulus_liquid, 4122689850.4123693);
    assert_eq!(h.extended.bulk_modulus_liquid, 258706442.88390338);
    assert_eq!(material(AMMONIA).unwrap().extended.eos, EosType::Vinet);
    assert_eq!(h.extended.eos, EosType::Polytropic);
    assert_eq!((h.extended.polytropic_constant, h.extended.adiabatic_index), (3e8, 2.6));
    assert!(rel(w.extended.greenhouse_emissivity, 0.06926364584) < 1e-9);
    assert_eq!((w.extended.greenhouse_exponent, w.extended.expansivity, fe.extended.expansivity), (0.25, 3.5e-5, 3e-5));
    assert_eq!((fe.extended.proton_number, fe.extended.kinetic_radius), (26.0, 1.26e-10));
    // GPUParams (f32; the four fields CreateBlobAsset overwrites included).
    assert_eq!(fe.params.reference_high_pressure_point, 2.99999986e11f32);
    assert_eq!((fe.params.triple_point_pressure, fe.params.critical_point_temp), (5.0, 8500.0));
    assert_eq!(
        (si.params.heat_of_fusion, si.params.reference_temp),
        (333550.0, 288.149994f32),
        "water's values (mat §3.1)"
    );
    let he = material(HELIUM).unwrap().params;
    assert_eq!((he.eos_type, he.heat_capacity, he.molecular_weight), (6, 20.7800007f32, 4.00260019f32));
    assert_eq!((he.reference_density_liquid, he.layer_depth), (123.607674f32, 0.0));
    assert_eq!(material(DEGENERATE_MATTER).unwrap().params.critical_point_temp, 0.0);
    // Derived (materials-table.md "Derived").
    assert!(rel(fe.extended.specific_heat_capacity, 449.4583191) < 1e-9);
    assert!(rel(h.extended.specific_heat_capacity, 14303.57153) < 1e-9);
    assert!(material(DEGENERATE_MATTER).unwrap().extended.specific_heat_capacity.is_nan());
    assert!(material(12345).is_none());
}

/// Wraps every number literal of a JSON text in quotes, so its exact text survives `serde_json` (which, without its
/// `float_roundtrip` feature, is not exact on 17-digit numbers); the writer parses them with Rust's exact `str::parse`.
fn quote_numbers(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 4);
    let mut chars = text.chars().peekable();
    let (mut in_string, mut escaped) = (false, false);
    while let Some(c) = chars.next() {
        if in_string {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
            out.push(c);
        } else if c == '"' {
            in_string = true;
            out.push(c);
        } else if c == '-' || c.is_ascii_digit() {
            out.push('"');
            out.push(c);
            while let Some(&d) = chars.peek() {
                if !(d.is_ascii_digit() || matches!(d, '.' | 'e' | 'E' | '+' | '-')) {
                    break;
                }
                out.push(d);
                chars.next();
            }
            out.push('"');
        } else {
            out.push(c);
        }
    }
    out
}

/// A number of the JSON (a quoted literal after `quote_numbers`), parsed exactly.
fn num<T: std::str::FromStr>(v: &serde_json::Value, what: &str) -> T {
    v.as_str().and_then(|s| s.parse().ok()).unwrap_or_else(|| panic!("{what}: not a number"))
}

#[test]
fn quote_numbers_keeps_strings_and_exact_text() {
    let json: serde_json::Value =
        serde_json::from_str(&quote_numbers(r#"{"a": -52945148380.667404, "b": "x-1 \"2\"", "c": [1e-5, true]}"#))
            .unwrap();
    assert_eq!(num::<f64>(&json["a"], "a"), -52945148380.667404);
    assert_eq!((json["b"].as_str(), num::<f64>(&json["c"][0], "c")), (Some("x-1 \"2\""), 1e-5));
    assert_eq!(json["c"][1].as_bool(), Some(true));
}

/// The writer: run `cargo test -p se_core gen_usim_materials -- --ignored --nocapture` with the decompile at
/// `US_DECOMP` (default `C:/Users/liamw/Desktop/us decomp`).
#[test]
#[ignore = "tool: reads the decompile and rewrites table.rs"]
fn gen_usim_materials() {
    use serde_json::Value;
    use std::fmt::Write as _;

    let root = std::env::var("US_DECOMP").unwrap_or_else(|_| "C:/Users/liamw/Desktop/us decomp".to_string());
    let text = std::fs::read_to_string(format!("{root}/data/t08/materials.json")).expect("materials.json");
    let json: Value = serde_json::from_str(&quote_numbers(&text)).expect("JSON");
    let mut mats: Vec<&Value> = json.as_array().expect("a list").iter().collect();
    let f = |m: &Value, k: &str| num::<f64>(&m[k], k);
    // `ResourceDB.MaterialsByDensityDescending` (a stable sort by `Density`, descending; no ties).
    mats.sort_by(|a, b| f(b, "Density").partial_cmp(&f(a, "Density")).unwrap());
    const PARAMS: [(&str, &str); 21] = [
        ("liquidDensity", "liquid_density"),
        ("solidDensity", "solid_density"),
        ("heatOfFusion", "heat_of_fusion"),
        ("heatOfVaporization", "heat_of_vaporization"),
        ("specificGasConstant", "specific_gas_constant"),
        ("referenceTemp", "reference_temp"),
        ("referencePressure", "reference_pressure"),
        ("normalMeltingPoint", "normal_melting_point"),
        ("normalBoilingPoint", "normal_boiling_point"),
        ("meltingPointPressure", "melting_point_pressure"),
        ("triplePointTemp", "triple_point_temp"),
        ("triplePointPressure", "triple_point_pressure"),
        ("criticalPointTemp", "critical_point_temp"),
        ("criticalPointPressure", "critical_point_pressure"),
        ("referenceHighPressurePoint", "reference_high_pressure_point"),
        ("referenceHighPressureMeltingTemperature", "reference_high_pressure_melting_temperature"),
        ("referenceDensityLiquid", "reference_density_liquid"),
        ("snowGasThreshold", "snow_gas_threshold"),
        ("heatCapacity", "heat_capacity"),
        ("molecularWeight", "molecular_weight"),
        ("layerDepth", "layer_depth"),
    ];
    let f64s = |x: f64| if x.is_nan() { "f64::NAN".to_string() } else { format!("{x:?}") };
    let const_name = |m: &Value| m["_object_name"].as_str().unwrap().to_uppercase().replace(' ', "_");
    let mut out = String::new();
    out.push_str("// Written by the tool test gen_usim_materials; do not edit.\n");
    out.push_str(
        "//! US's 13 materials (mat §3.1-§3.2) in `MaterialsByDensityDescending` order, from the decompile's\n",
    );
    out.push_str(
        "//! `data/t08/materials.json`, with `CreateBlobAsset`'s four `MaterialParams` overrides applied.\n\n",
    );
    out.push_str("use super::{EosType, Material, MaterialColors, MaterialExtended, MaterialParams};\n\n");
    for m in &mats {
        let name = m["_object_name"].as_str().unwrap();
        let hashcode: i32 = num(&m["Hashcode"], "Hashcode");
        writeln!(out, "/// {name}'s `MaterialID` (`Hashcode`).\npub const {}: i32 = {hashcode};", const_name(m)).unwrap();
    }
    writeln!(out, "\npub(crate) static MATERIALS: [Material; {}] = [", mats.len()).unwrap();
    for (index, m) in mats.iter().enumerate() {
        assert_eq!(num::<usize>(&m["_runtime"]["MaterialsByDensityDescending_index"], "index"), index, "density order");
        let eos = m["EosType"].as_str().unwrap();
        let eos_index = [
            "BirchMurnaghan",
            "Vinet",
            "HubbardMacFarlaneGas",
            "HubbardMacFarlaneIce",
            "HubbardMacFarlaneRock",
            "Iron",
            "Polytropic",
        ]
        .iter()
        .position(|e| *e == eos)
        .expect("an EosType");
        let gpu = &m["GPUParams"];
        let used = &m["_runtime"]["GPUParams_as_used"];
        writeln!(out, "    Material {{").unwrap();
        writeln!(out, "        id: {},", const_name(m)).unwrap();
        writeln!(out, "        name: {:?},", m["_object_name"].as_str().unwrap()).unwrap();
        writeln!(out, "        surface_simulated: {},", m["GridsEnabled"].as_bool().unwrap()).unwrap();
        writeln!(out, "        cohesion: {},", f64s(f(m, "Cohesion"))).unwrap();
        writeln!(out, "        params: MaterialParams {{").unwrap();
        for (key, field) in PARAMS {
            // `CreateBlobAsset` (`CompositionSystem.cs:2964-2968`) overwrites three fields with `(float)` doubles.
            let v = match key {
                "heatCapacity" => f(m, "HeatCapacity") as f32,
                "molecularWeight" => f(m, "MolecularWeight") as f32,
                "referenceDensityLiquid" => f(m, "ReferenceDensityLiquid") as f32,
                _ => num::<f32>(&gpu[key], key),
            };
            assert_eq!(v, num::<f32>(&used[key], key), "{key} as used");
            writeln!(out, "            {field}: {v:?},").unwrap();
        }
        assert_eq!(num::<usize>(&used["eosType"], "eosType"), eos_index);
        writeln!(out, "            eos_type: {eos_index},").unwrap();
        writeln!(out, "        }},").unwrap();
        writeln!(out, "        extended: MaterialExtended {{").unwrap();
        writeln!(out, "            eos: EosType::{eos},").unwrap();
        let ext = [
            ("reference_density_solid", f(m, "ReferenceDensitySolid")),
            ("reference_density_liquid", f(m, "ReferenceDensityLiquid")),
            ("reference_density_gas", f(m, "Density")),
            ("bulk_modulus_solid", f(m, "BulkModulusSolid")),
            ("bulk_modulus_liquid", f(m, "BulkModulusLiquid")),
            ("bulk_modulus_derivative", f(m, "BulkModulusDerivative")),
            ("polytropic_constant", f(m, "PolytropicConstant")),
            ("adiabatic_index", f(m, "AdiabaticIndex")),
            ("specific_heat_capacity", f(m, "HeatCapacity") * 1000.0 / f(m, "MolecularWeight")),
            ("expansivity", f(m, "Expansivity")),
            ("molecular_weight", f(m, "MolecularWeight")),
            ("proton_number", f(m, "ProtonNumber")),
            ("kinetic_radius", f(m, "KineticRadius")),
            ("greenhouse_emissivity", f(m, "GreenhouseEmissivity")),
            ("greenhouse_exponent", f(m, "GreenhouseExponent")),
        ];
        for (field, v) in ext {
            writeln!(out, "            {field}: {},", f64s(v)).unwrap();
        }
        writeln!(out, "        }},").unwrap();
        // `GPUColorParams` and `GasIOR` (rendering-surface.md §3), for the surface grid's `MaterialColors` record.
        let c = &m["GPUColorParams"];
        let rgba = |k: &str| -> String {
            let v: Vec<String> = (0..4).map(|i| format!("{:?}", num::<f32>(&c[k][i], k))).collect();
            format!("[{}]", v.join(", "))
        };
        writeln!(out, "        colors: MaterialColors {{").unwrap();
        writeln!(out, "            gas_color: {},", rgba("gasColor")).unwrap();
        writeln!(out, "            liquid_color: {},", rgba("liquidColor")).unwrap();
        writeln!(out, "            solid_color: {},", rgba("solidColor")).unwrap();
        for (key, field) in [
            ("liquidBackScatterDistance", "liquid_back_scatter_distance"),
            ("rayleighScatteringFactor", "rayleigh_scattering_factor"),
            ("atmosphereOpacityFactor", "atmosphere_opacity_factor"),
        ] {
            writeln!(out, "            {field}: {:?},", num::<f32>(&c[key], key)).unwrap();
        }
        writeln!(out, "        }},").unwrap();
        writeln!(out, "        gas_ior: {:?},", num::<f32>(&m["GasIOR"], "GasIOR")).unwrap();
        writeln!(out, "    }},").unwrap();
    }
    out.push_str("];\n");
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/usim/materials/table.rs");
    std::fs::write(path, out).expect("write table.rs");
    println!("wrote {} materials to {path}", mats.len());
}
