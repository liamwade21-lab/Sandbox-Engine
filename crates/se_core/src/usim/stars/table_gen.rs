//! The tool test that writes `table.rs` from the decompile's `data/t12/*.csv` (stars §2.3, §3, §5.1: the four tables as
//! US holds them after parsing, with their unique ages and age indices) and the raw neutron-star file's log
//! luminosities (FR T3.5 (a)'s fixed loader keeps them), copying every number as text.

/// The writer: run `cargo test -p se_core gen_usim_stars -- --ignored --nocapture` with the decompile at `US_DECOMP`
/// (default `C:/Users/liamw/Desktop/us decomp`).
#[test]
#[ignore = "tool: reads the decompile and rewrites table.rs"]
fn gen_usim_stars() {
    use std::fmt::Write as _;

    let root = std::env::var("US_DECOMP").unwrap_or_else(|_| "C:/Users/liamw/Desktop/us decomp".to_string());
    let mut out = String::new();
    out.push_str(
        "//! Written by the tool test `gen_usim_stars` (`table_gen.rs`) from the decompile's `data/t12/*.csv` and\n\
         //! `data/textassets/NeutronStarPropertiesDataTable.txt`, numbers copied as text: never edit by hand.\n\
         //! Each table: `*_ROWS` row-major, six columns (stars §3: log10 age/yr, initial mass kg, current mass kg,\n\
         //! log10 L/Lsun (the neutron stars' linear, as US's loader leaves it), log10 Teff/K, radius m), then its\n\
         //! unique ages and age indices (stars §3).\n\n",
    );
    let mut total = 0usize;
    for (file, name) in [("stars", "STARS"), ("white_dwarfs", "WHITE_DWARFS"), ("neutron_stars", "NEUTRON_STARS"), ("brown_dwarfs", "BROWN_DWARFS")] {
        let text = std::fs::read_to_string(format!("{root}/data/t12/{file}.csv")).expect("a table");
        let mut rows: Vec<Vec<&str>> = Vec::new();
        let (mut ages, mut indices) = (Vec::new(), Vec::new());
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
            if let Some(rest) = line.strip_prefix("# unique_ages,") {
                ages = rest.split(',').collect();
            } else if let Some(rest) = line.strip_prefix("# age_indices,") {
                indices = rest.split(',').collect();
            } else if !line.starts_with('#') {
                let cells: Vec<&str> = line.split(',').collect();
                assert_eq!(cells.len(), 6, "{file}: {line}");
                rows.push(cells);
            }
        }
        assert_eq!(indices.len(), ages.len() + 1, "{file}");
        assert_eq!(indices.last().unwrap().parse::<usize>().unwrap(), rows.len(), "{file}");
        for cell in rows.iter().flatten().chain(&ages) {
            let v: f64 = cell.parse().unwrap_or_else(|_| panic!("{file}: {cell}"));
            assert!(v.is_finite() && (cell.contains('.') || cell.contains('e')), "{file}: {cell} is not a float literal");
        }
        total += rows.len();
        writeln!(out, "pub(super) static {name}_ROWS: [f64; {}] = [", rows.len() * 6).unwrap();
        for r in &rows {
            writeln!(out, "    {},", r.join(", ")).unwrap();
        }
        out.push_str("];\n");
        writeln!(out, "pub(super) static {name}_UNIQUE_AGES: [f64; {}] = [{}];", ages.len(), ages.join(", ")).unwrap();
        writeln!(out, "pub(super) static {name}_AGE_INDICES: [i32; {}] = [{}];\n", indices.len(), indices.join(", ")).unwrap();
    }
    // FR T3.5 (a): the raw file's column 3, log10 L/Lsun, which the fixed loader keeps (`StellarFundamentalProperties.cs:127,151`).
    let text = std::fs::read_to_string(format!("{root}/data/textassets/NeutronStarPropertiesDataTable.txt")).expect("the file");
    let logs: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).map(|l| l.split(',').nth(3).expect("column 3")).collect();
    for cell in &logs {
        assert!(cell.parse::<f64>().is_ok_and(f64::is_finite) && cell.contains('.'), "{cell}");
    }
    writeln!(out, "pub(super) static NEUTRON_STARS_LOG_LUMINOSITY: [f64; {}] = [{}];", logs.len(), logs.join(", ")).unwrap();
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/usim/stars/table.rs");
    std::fs::write(path, &out).expect("write table.rs");
    println!("wrote {total} rows, {} bytes, to {path}", out.len());
}
