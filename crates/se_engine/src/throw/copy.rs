//! Making `assets/usim/` (Universe Sandbox's files for Throw's look and sound, spec D13) from the user's Universe
//! Sandbox 2 install: `cargo test -p se_engine --release copy_universe_sandbox -- --ignored --nocapture`.
//!
//! Runs the decompile's checked extractor (`tools/extract_usim_assets.py`, `--groups required`) into
//! `.optimize/scratch/usim_extract/out`, checks every file it wrote against its `manifest.json` (sha256 and size), then
//! writes exactly the files `assets.rs` lists: textures, sounds, materials and tables as the extractor wrote them
//! (bytes unchanged), meshes converted from its `.glb` to our `.usm` (values unchanged, Unity's space kept), and the
//! physics' stellar tables copied from the decompile's `data/t12/`. Then it reads everything back, and writes
//! `SOURCES.txt` and `README.md`. Deterministic: a second run writes the same bytes.
//!
//! Inputs: `US_PATH` (the install, default below) and `US_DECOMP` (the decompile, default below); Python 3 with UnityPy
//! on the PATH. Both folders are only read; the extractor writes only into the scratch folder (and Python is told not to
//! write its bytecode cache into the decompile's `tools/`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::Value;

use super::assets::{
    self, README, SOURCES, USIM_MATERIALS, USIM_MESHES, USIM_SOUNDS, USIM_STELLAR_TABLES, USIM_TABLES, USIM_TEXTURES,
    UsmMesh,
};

const DEFAULT_US_PATH: &str = "D:/SteamLibrary/steamapps/common/Universe Sandbox 2";
const DEFAULT_US_DECOMP: &str = "C:/Users/liamw/Desktop/us decomp";
/// No shipped file may be larger (GitHub refuses files over 100 MB: the top CLAUDE.md).
const MAX_FILE_BYTES: usize = 90_000_000;

fn env_dir(var: &str, default: &str) -> PathBuf {
    let dir = std::env::var_os(var).map(PathBuf::from).unwrap_or_else(|| PathBuf::from(default));
    assert!(dir.is_dir(), "{var}: no folder at {} (set {var} to it)", dir.display());
    dir
}

fn project_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn out_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("assets").join(assets::USIM_DIR)
}

/// Runs the decompile's extractor into `scratch/out` (its log in `scratch/extract.log`) and returns that folder.
fn run_extractor(install: &Path, decomp: &Path, scratch: &Path) -> PathBuf {
    let tools = decomp.join("tools");
    assert!(tools.join("extract_usim_assets.py").is_file(), "US_DECOMP: no tools/extract_usim_assets.py in {}", decomp.display());
    match Command::new("python").args(["-c", "import UnityPy"]).stdout(Stdio::null()).stderr(Stdio::null()).status() {
        Err(e) => panic!("Python 3 is needed on the PATH to run the extractor ({e})"),
        Ok(s) if !s.success() => panic!("UnityPy is not installed for that Python (`python -m pip install UnityPy==1.25.4`)"),
        Ok(_) => {}
    }
    let out = scratch.join("out");
    std::fs::create_dir_all(&out).unwrap();
    // Only a manifest from this run counts (the extractor writes it last, and only when everything checked out).
    let _ = std::fs::remove_file(out.join("manifest.json"));
    let log_path = scratch.join("extract.log");
    let log = std::fs::File::create(&log_path).unwrap();
    let status = Command::new("python")
        .arg("extract_usim_assets.py")
        .arg(install)
        .arg(&out)
        .args(["--groups", "required"])
        .current_dir(&tools)
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .stdout(log.try_clone().unwrap())
        .stderr(log)
        .status()
        .expect("python");
    let text = std::fs::read_to_string(&log_path).unwrap_or_default();
    let tail: Vec<&str> = text.lines().rev().take(30).collect::<Vec<_>>().into_iter().rev().collect();
    assert!(status.success(), "the extractor failed ({status}); the end of {}:\n{}", log_path.display(), tail.join("\n"));
    println!("extractor: {}", tail.last().unwrap_or(&""));
    out
}

/// The extractor's manifest, by output path; every file it lists is checked against its sha256 and size.
fn checked_manifest(out: &Path) -> BTreeMap<String, Value> {
    let man: Value = serde_json::from_slice(&std::fs::read(out.join("manifest.json")).expect("the extractor's manifest.json")).unwrap();
    let mut by_output = BTreeMap::new();
    let mut bad = Vec::new();
    for a in man["assets"].as_array().expect("manifest assets") {
        let rel = a["output"].as_str().unwrap().to_string();
        let bytes = std::fs::read(out.join(&rel)).unwrap_or_else(|e| panic!("{rel}: {e}"));
        if a["sha256"].as_str() != Some(sha256(&bytes).as_str()) || a["bytes"].as_u64() != Some(bytes.len() as u64) {
            bad.push(rel.clone());
        }
        by_output.insert(rel, a.clone());
    }
    assert!(bad.is_empty(), "files that differ from the extractor's manifest: {bad:?}");
    by_output
}

/// Where an extracted file came from in the install, from its manifest entry.
fn install_source(entry: &Value) -> String {
    let s = &entry["source"];
    if let Some(d) = s["derived_from"].as_str() {
        return format!("derived from {d}");
    }
    let object = format!("{} #{}", s["file"].as_str().unwrap(), s["path_id"]);
    match s["resource"].as_str() {
        None | Some("inline") => format!("{object}, inline"),
        Some(r) => format!("{object}, data {r} @{} ({} B)", s["offset"], s["size"]),
    }
}

/// The facts AL gives for a file, checked against what the extractor says it wrote.
fn check_facts(rel: &str, entry: &Value) {
    let f = &entry["format"];
    if let Some(t) = USIM_TEXTURES.iter().find(|t| t.file == rel) {
        let got = (f["width"].as_u64(), f["height"].as_u64(), f["mips"].as_u64(), f["colour_space"].as_str());
        let want = (Some(t.size.0 as u64), Some(t.size.1 as u64), Some(t.mips as u64), Some(if t.srgb { "sRGB" } else { "linear" }));
        assert_eq!(got, want, "{rel}");
        assert_eq!(f["vk_format"].as_u64().and_then(|vk| assets::vk_is_srgb(vk as u32)), Some(t.srgb), "{rel}'s vkFormat");
    } else if let Some(s) = USIM_SOUNDS.iter().find(|s| s.file == rel) {
        assert_eq!((f["rate"].as_u64(), f["channels"].as_u64(), f["frames"].as_u64()), (Some(s.rate as u64), Some(s.channels as u64), Some(s.frames as u64)), "{rel}");
    }
}

#[test]
#[ignore]
fn copy_universe_sandbox() {
    let started = std::time::Instant::now();
    let install = env_dir("US_PATH", DEFAULT_US_PATH);
    let decomp = env_dir("US_DECOMP", DEFAULT_US_DECOMP);
    let scratch = project_root().join(".optimize/scratch/usim_extract");
    let extracted = run_extractor(&install, &decomp, &scratch);
    let manifest = checked_manifest(&extracted);

    // What to write: (file inside usim/, bytes, "AL row | what it is", where it came from).
    let mut files: Vec<(String, Vec<u8>, String, String)> = Vec::new();
    let mut meshes: BTreeMap<String, UsmMesh> = BTreeMap::new();
    let entry = |rel: &str| manifest.get(rel).unwrap_or_else(|| panic!("the extractor wrote no {rel}"));
    let as_extracted = |rel: &str| {
        let e = entry(rel);
        check_facts(rel, e);
        (std::fs::read(extracted.join(rel)).unwrap(), install_source(e))
    };
    for t in USIM_TEXTURES {
        let (bytes, from) = as_extracted(t.file);
        files.push((t.file.to_string(), bytes, format!("tex #{} | {}: {}", t.al_row, t.name, t.what), from));
    }
    for s in USIM_SOUNDS {
        let (bytes, from) = as_extracted(s.file);
        files.push((s.file.to_string(), bytes, format!("clip #{} | {}: {}", s.al_row, s.name, s.what), from));
    }
    for (kind, list) in [("mat", USIM_MATERIALS), ("table", USIM_TABLES)] {
        for d in list {
            let (bytes, from) = as_extracted(d.file);
            files.push((d.file.to_string(), bytes, format!("{kind} #{} | {}", d.al_row.unwrap(), d.what), from));
        }
    }
    for m in USIM_MESHES {
        let glb_rel = m.file.replace(".usm", ".glb");
        let e = entry(&glb_rel);
        assert_eq!(e["format"]["vertices"].as_u64(), Some(m.vertices as u64), "{glb_rel}");
        let glb = std::fs::read(extracted.join(&glb_rel)).unwrap();
        let mesh = glb_to_usm(&glb).unwrap_or_else(|err| panic!("{glb_rel}: {err}"));
        assert_eq!((mesh.positions.len(), mesh.indices.len() / 3, mesh.tangents.is_some()), (m.vertices, m.triangles, m.tangents), "{glb_rel} against AL");
        let from = format!("{}; converted from the extractor's {glb_rel} (sha256 {})", install_source(e), sha256(&glb));
        files.push((m.file.to_string(), write_usm(&mesh), format!("mesh #{} | {}: {}", m.al_row, m.name, m.what), from));
        meshes.insert(m.file.to_string(), mesh);
    }
    for d in USIM_STELLAR_TABLES {
        let name = Path::new(d.file).file_name().unwrap().to_string_lossy().to_string();
        let src = decomp.join("data/t12").join(&name);
        let bytes = std::fs::read(&src).unwrap_or_else(|e| panic!("US_DECOMP: {}: {e}", src.display()));
        let from = format!("the decompile's data/t12/{name}, parsed from that TextAsset of the install by its tools/t12_stellar_lookup.py");
        files.push((d.file.to_string(), bytes, format!("- | {}", d.what), from));
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let mut listed: Vec<&str> = assets::shipped_files();
    listed.sort();
    assert_eq!(files.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(), listed, "the files made and assets.rs's lists");
    for (rel, bytes, ..) in &files {
        assert!(bytes.len() <= MAX_FILE_BYTES, "{rel} is {} bytes, over {MAX_FILE_BYTES}", bytes.len());
    }

    // The notes.
    let mut sources = String::from(
        "Written by copy_universe_sandbox (crates/se_engine/src/throw/copy.rs): never edit by hand.\n\
         Universe Sandbox is by Giant Army. These files are copied from the user's Universe Sandbox 2 install by the\n\
         decompile's tools/extract_usim_assets.py (meshes converted from its .glb to .usm, values unchanged), and the\n\
         stellar tables from the decompile's data/t12.\n\
         AL row = the decompile's docs/systems/asset-list.md section 3 (the port guide's section 9.2 numbers the textures\n\
         and materials as an earlier AL did, with the atmosphere rows among them). In \"what it is\", \"row N\" is the\n\
         port guide's section 9.2 row (docs/sandbox-engine-port.md in the decompile).\n\
         file | AL row | what it is | where it came from | bytes | sha256\n",
    );
    for (rel, bytes, row, from) in &files {
        sources.push_str(&format!("{rel} | {row} | {from} | {} | {}\n", bytes.len(), sha256(bytes)));
    }
    let readme = "Universe Sandbox's files for Throw's look and sound (Universe Sandbox is by Giant Army): written by a tool, never edit by hand.\n\
                  Made by `cargo test -p se_engine --release copy_universe_sandbox -- --ignored --nocapture` (needs Universe Sandbox 2 installed, the decompile and Python with UnityPy); SOURCES.txt says where each file came from.\n";
    files.push((SOURCES.to_string(), sources.into_bytes(), String::new(), String::new()));
    files.push((README.to_string(), readme.as_bytes().to_vec(), String::new(), String::new()));

    // Write, take away what is no longer listed, then read everything back.
    let out = out_dir();
    for (rel, bytes, ..) in &files {
        let p = out.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, bytes).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    }
    let wanted: Vec<&str> = files.iter().map(|f| f.0.as_str()).collect();
    for stale in assets::files_under(&out).into_iter().filter(|f| !wanted.contains(&f.as_str())) {
        println!("  removed {stale} (no longer listed)");
        std::fs::remove_file(out.join(&stale)).unwrap();
    }
    let mut want_all: Vec<String> = wanted.iter().map(|s| s.to_string()).collect();
    want_all.sort();
    assert_eq!(assets::files_under(&out), want_all, "assets/usim after writing");
    for (rel, bytes, ..) in &files {
        let back = std::fs::read(out.join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"));
        assert!(back == *bytes, "{rel} reads back different");
        if let Some(mesh) = meshes.get(rel) {
            assert_eq!(assets::load_usm(&back).as_ref(), Ok(mesh), "{rel}: the reader and the writer disagree");
        }
    }

    // What the folder holds.
    let mut kinds: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    for (rel, bytes, ..) in &files {
        let k = kinds.entry(rel.split_once('/').map_or("notes", |p| p.0)).or_default();
        k.0 += 1;
        k.1 += bytes.len();
    }
    for (k, (n, b)) in &kinds {
        println!("  {k}: {n} files, {:.2} MB", *b as f64 / 1e6);
    }
    let mut by_size: Vec<(&str, usize)> = files.iter().map(|f| (f.0.as_str(), f.1.len())).collect();
    by_size.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    for (rel, b) in by_size.iter().take(5) {
        println!("  largest: {rel} {:.2} MB", *b as f64 / 1e6);
    }
    let total: usize = files.iter().map(|f| f.1.len()).sum();
    println!(
        "assets/usim: {} files, {:.2} MB ({total} bytes) in {}; {:.0} s",
        files.len(),
        total as f64 / 1e6,
        out.display(),
        started.elapsed().as_secs_f64()
    );
}

// --- The .usm writer (the twin of `assets::load_usm`) -----------------------------------------------------------------

fn write_usm(m: &UsmMesh) -> Vec<u8> {
    let mut out = Vec::with_capacity(assets::USM_HEADER + 4 * (12 * m.positions.len() + m.indices.len()));
    out.extend_from_slice(assets::USM_MAGIC);
    for w in [m.positions.len() as u32, m.indices.len() as u32, m.flags()] {
        out.extend_from_slice(&w.to_le_bytes());
    }
    let mut floats = |v: &mut dyn Iterator<Item = f32>| v.for_each(|f| out.extend_from_slice(&f.to_le_bytes()));
    floats(&mut m.positions.iter().flatten().copied());
    floats(&mut m.normals.iter().flatten().flatten().copied());
    floats(&mut m.tangents.iter().flatten().flatten().copied());
    floats(&mut m.uv0.iter().flatten().flatten().copied());
    floats(&mut m.uv1.iter().flatten().flatten().copied());
    for i in &m.indices {
        out.extend_from_slice(&i.to_le_bytes());
    }
    out
}

// --- The tiny glTF binary reader the conversion needs ---------------------------------------------------------------

/// The one triangle primitive of an extractor `.glb` as a [`UsmMesh`]: POSITION, NORMAL, TANGENT, TEXCOORD_0 and
/// TEXCOORD_1 as f32, indices as u16 or u32, the values as stored. Anything else (another attribute, a second
/// primitive, another component type) is an `Err`, so nothing is dropped unseen.
fn glb_to_usm(glb: &[u8]) -> Result<UsmMesh, String> {
    let word = |i: usize| -> Result<usize, String> {
        glb.get(i..i + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize).ok_or_else(|| "cut short".to_string())
    };
    if glb.get(0..4) != Some(b"glTF") || word(4)? != 2 {
        return Err("not a glTF 2 binary".to_string());
    }
    let jlen = word(12)?;
    if word(16)? != 0x4E4F_534A {
        return Err("no JSON chunk".to_string());
    }
    let json: Value = serde_json::from_slice(glb.get(20..20 + jlen).ok_or("cut short")?).map_err(|e| e.to_string())?;
    let b = 20 + jlen;
    let blen = word(b)?;
    if word(b + 4)? != 0x004E_4942 {
        return Err("no BIN chunk".to_string());
    }
    let glb = Glb { bin: glb.get(b + 8..b + 8 + blen).ok_or("cut short")?, json };
    let prims = glb.json["meshes"].as_array().filter(|m| m.len() == 1).and_then(|m| m[0]["primitives"].as_array()).ok_or("not one mesh")?;
    let [p] = prims.as_slice() else { return Err(format!("{} primitives", prims.len())) };
    if p["mode"].as_u64().unwrap_or(4) != 4 {
        return Err("not triangles".to_string());
    }
    let attrs = p["attributes"].as_object().ok_or("no attributes")?;
    if let Some(k) = attrs.keys().find(|k| !["POSITION", "NORMAL", "TANGENT", "TEXCOORD_0", "TEXCOORD_1"].contains(&k.as_str())) {
        return Err(format!("attribute {k} would be dropped"));
    }
    fn floats<const N: usize>(data: &[u8]) -> Vec<[f32; N]> {
        data.chunks_exact(4 * N).map(|c| std::array::from_fn(|k| f32::from_le_bytes([c[4 * k], c[4 * k + 1], c[4 * k + 2], c[4 * k + 3]]))).collect()
    }
    let (pos, nv, _) = glb.accessor(&attrs["POSITION"], "VEC3", &[5126])?;
    // An optional vertex attribute's bytes, one element a vertex.
    let attr = |name: &str, ty: &str| -> Result<Option<Vec<u8>>, String> {
        let Some(i) = attrs.get(name) else { return Ok(None) };
        let (data, count, _) = glb.accessor(i, ty, &[5126])?;
        if count != nv {
            return Err(format!("{name} has {count} elements for {nv} vertices"));
        }
        Ok(Some(data.to_vec()))
    };
    let normals = attr("NORMAL", "VEC3")?.map(|d| floats::<3>(&d));
    let tangents = attr("TANGENT", "VEC4")?.map(|d| floats::<4>(&d));
    let uv0 = attr("TEXCOORD_0", "VEC2")?.map(|d| floats::<2>(&d));
    let uv1 = attr("TEXCOORD_1", "VEC2")?.map(|d| floats::<2>(&d));
    let (idx, _, size) = glb.accessor(&p["indices"], "SCALAR", &[5123, 5125])?;
    let indices: Vec<u32> = if size == 2 {
        idx.chunks_exact(2).map(|c| u32::from(u16::from_le_bytes([c[0], c[1]]))).collect()
    } else {
        idx.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
    };
    Ok(UsmMesh { positions: floats::<3>(pos), normals, tangents, uv0, uv1, indices })
}

/// A `.glb`'s JSON and its BIN chunk.
struct Glb<'a> {
    json: Value,
    bin: &'a [u8],
}

impl<'a> Glb<'a> {
    /// Accessor `i`'s tightly packed elements: (bytes, count, component size). It must be of type `ty` with one of the
    /// `components` types, not sparse, not interleaved.
    fn accessor(&self, i: &Value, ty: &str, components: &[u64]) -> Result<(&'a [u8], usize, usize), String> {
        let a = &self.json["accessors"][i.as_u64().ok_or("no accessor")? as usize];
        let ct = a["componentType"].as_u64().unwrap_or(0);
        if a["type"].as_str() != Some(ty) || !components.contains(&ct) || a.get("sparse").is_some() {
            return Err(format!("accessor {i}: {} of component type {ct}, wanted {ty}", a["type"]));
        }
        let size = if ct == 5123 { 2 } else { 4 };
        let n = match ty {
            "SCALAR" => 1,
            "VEC2" => 2,
            "VEC3" => 3,
            _ => 4,
        };
        let v = &self.json["bufferViews"][a["bufferView"].as_u64().ok_or("no buffer view")? as usize];
        if v["byteStride"].as_u64().is_some_and(|s| s as usize != n * size) {
            return Err(format!("accessor {i} is interleaved"));
        }
        let count = a["count"].as_u64().ok_or("no count")? as usize;
        let start = v["byteOffset"].as_u64().unwrap_or(0) as usize + a["byteOffset"].as_u64().unwrap_or(0) as usize;
        let data = self.bin.get(start..start + count * n * size).ok_or(format!("accessor {i} runs past the buffer"))?;
        Ok((data, count, size))
    }
}

// --- SHA-256 (FIPS 180-4), for checking the extractor's manifest and listing each file in SOURCES.txt -------------------

fn sha256(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01,
        0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc,
        0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147,
        0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08,
        0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208,
        0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&((data.len() as u64) * 8).to_be_bytes());
    for block in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (i, c) in block.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([c[0], c[1], c[2], c[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let t1 = hh
                .wrapping_add(e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25))
                .wrapping_add((e & f) ^ (!e & g))
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let t2 = (a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22)).wrapping_add((a & b) ^ (a & c) ^ (b & c));
            (hh, g, f, e, d, c, b, a) = (g, f, e, d.wrapping_add(t1), c, b, a, t1.wrapping_add(t2));
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *x = x.wrapping_add(y);
        }
    }
    h.iter().map(|x| format!("{x:08x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_gives_the_standard_digests() {
        assert_eq!(sha256(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(sha256(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let long = b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq";
        assert_eq!(sha256(long), "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1");
    }

    /// A mesh with every attribute goes through the tool's writer and the game's reader unchanged, bit for bit (a
    /// negative zero and a NaN payload included); a mesh with only positions too.
    #[test]
    fn a_mesh_round_trips_through_the_usm_writer_and_reader() {
        let full = UsmMesh {
            positions: vec![[0.0, 1.0, -2.5], [-0.0, f32::MIN_POSITIVE, 3.0e7], [1.5, -1.0, f32::from_bits(0x7fc0_1234)]],
            normals: Some(vec![[0.0, 1.0, 0.0]; 3]),
            tangents: Some(vec![[1.0, 0.0, 0.0, -1.0]; 3]),
            uv0: Some(vec![[0.0, 0.0], [1.0, 0.0], [0.5, 1.0]]),
            uv1: Some(vec![[0.25, 0.75]; 3]),
            indices: vec![0, 2, 1],
        };
        let back = assets::load_usm(&write_usm(&full)).unwrap();
        let bits = |m: &UsmMesh| m.positions.iter().flatten().map(|f| f.to_bits()).collect::<Vec<_>>();
        assert_eq!(bits(&back), bits(&full));
        assert_eq!((&back.normals, &back.tangents, &back.uv0, &back.uv1, &back.indices), (&full.normals, &full.tangents, &full.uv0, &full.uv1, &full.indices));
        let bare = UsmMesh { positions: vec![[1.0, 2.0, 3.0]; 3], normals: None, tangents: None, uv0: None, uv1: None, indices: vec![0, 1, 2] };
        assert_eq!(assets::load_usm(&write_usm(&bare)), Ok(bare));
    }
}
