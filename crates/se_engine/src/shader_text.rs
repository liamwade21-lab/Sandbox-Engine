//! For tests only: a shader's text and a Rust file's text, read so a GPU record and its WGSL twin can be compared field
//! for field. A record changed on one side alone still builds; without such a test it shows only as a wrong picture, or as
//! a pipeline that fails the first time it is made. A new record's test is one `assert_same_record` line.

use std::collections::BTreeMap;
use std::path::Path;

fn read(dir: &str, rel: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(dir).join(rel);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// A shader's text (`assets/shaders/NAME`).
pub fn shader(name: &str) -> String {
    read("assets/shaders", name)
}

/// One of this crate's source files' text (`src/REL`).
pub fn source(rel: &str) -> String {
    read("src", rel)
}

/// The fields between `struct NAME {` and its closing brace, in order, as (name, type): comments, attributes and `pub`
/// left out. The same reader serves both languages (a field is `name: type,` in each).
fn fields(src: &str, name: &str) -> Vec<(String, String)> {
    let head = format!("struct {name} {{");
    let start = src.find(&head).unwrap_or_else(|| panic!("no struct {name}"));
    src[start + head.len()..]
        .lines()
        .map(|l| l.split("//").next().unwrap_or("").trim())
        .take_while(|l| !l.starts_with('}'))
        .filter(|l| !l.is_empty() && !l.starts_with("#[") && !l.starts_with('@'))
        .map(|l| {
            let (n, t) = l.trim_end_matches(',').split_once(':').unwrap_or_else(|| panic!("struct {name}: not a field: {l}"));
            (n.trim().rsplit(' ').next().unwrap_or("").to_string(), t.trim().to_string())
        })
        .collect()
}

/// A WGSL struct's fields, in order, as (name, type).
pub fn wgsl_fields(src: &str, name: &str) -> Vec<(String, String)> {
    fields(src, name)
}

/// A Rust struct's fields, in order, as (name, type), from its file's text.
pub fn rust_fields(src: &str, name: &str) -> Vec<(String, String)> {
    fields(src, name)
}

/// An array's length as Rust writes it: a number, a constant's name from `consts`, or those times or over one another,
/// less another (`PARTS * 2`, `BEAM_PROFILE_TEXELS / 4`, `MAX_LIGHTS - 1`).
fn length(expr: &str, consts: &[(&str, usize)]) -> usize {
    let value = |f: &str| {
        let f = f.trim();
        f.parse().ok().or_else(|| consts.iter().find(|c| c.0 == f).map(|c| c.1)).unwrap_or_else(|| panic!("no length for {f}"))
    };
    let product = |e: &str| e.split('*').map(value).product::<usize>();
    let term = |e: &str| match e.split_once('/') {
        Some((over, under)) => product(over) / product(under),
        None => product(e),
    };
    let mut terms = expr.split('-').map(term);
    let first = terms.next().unwrap_or(0);
    terms.fold(first, |left, t| left - t)
}

/// A Rust field's type as WGSL spells it: `Vec4` is `vec4<f32>`, `[T; N]` is `array<T, N>`. `consts` gives the array
/// lengths' names their values, `structs` the Rust records' names their WGSL names.
pub fn as_wgsl(ty: &str, consts: &[(&str, usize)], structs: &[(&str, &str)]) -> String {
    let ty = ty.trim();
    if let Some(inner) = ty.strip_prefix('[').and_then(|t| t.strip_suffix(']')) {
        let (element, len) = inner.rsplit_once(';').unwrap_or_else(|| panic!("not an array: {ty}"));
        return format!("array<{}, {}>", as_wgsl(element, consts, structs), length(len, consts));
    }
    let known = match ty {
        "f32" | "u32" | "i32" => ty,
        "Vec2" => "vec2<f32>",
        "Vec3" => "vec3<f32>",
        "Vec4" => "vec4<f32>",
        "UVec2" => "vec2<u32>",
        "UVec3" => "vec3<u32>",
        "UVec4" => "vec4<u32>",
        "IVec4" => "vec4<i32>",
        "Mat4" => "mat4x4<f32>",
        other => structs.iter().find(|s| s.0 == other).map(|s| s.1).unwrap_or_else(|| panic!("no WGSL name for {other}")),
    };
    known.to_string()
}

/// A Rust record's fields as WGSL would declare them.
pub fn rust_as_wgsl(src: &str, name: &str, consts: &[(&str, usize)], structs: &[(&str, &str)]) -> Vec<(String, String)> {
    rust_fields(src, name).into_iter().map(|(n, t)| (n, as_wgsl(&t, consts, structs))).collect()
}

/// Fails unless the Rust record and the WGSL struct have the same fields, in order, of the same types.
pub fn assert_same_record(rust_src: &str, rust_name: &str, wgsl_src: &str, wgsl_name: &str, consts: &[(&str, usize)], structs: &[(&str, &str)]) {
    assert_eq!(rust_as_wgsl(rust_src, rust_name, consts, structs), wgsl_fields(wgsl_src, wgsl_name), "{rust_name} against the shader's {wgsl_name}");
}

/// One field as bytes: its name, the byte it starts at, its scalars' kind (`f32`, `u32`, `i32`) and how many of them.
type Leaf = (String, usize, String, usize);

fn round_up(at: usize, align: usize) -> usize {
    at.div_ceil(align) * align
}

/// A plain-bytes Rust record's fields and its size (`#[repr(C)]` with `bytemuck::Pod`: 4-byte scalars and arrays of
/// them, so nothing is padded and each field starts where the last ended).
fn pod_layout(src: &str, name: &str) -> (Vec<Leaf>, usize) {
    let mut at = 0;
    let leaves = rust_fields(src, name)
        .into_iter()
        .map(|(n, t)| {
            let (kind, count) = match t.strip_prefix('[').and_then(|t| t.strip_suffix(']')).and_then(|t| t.split_once(';')) {
                Some((kind, count)) => (kind.trim().to_string(), count.trim().parse().unwrap_or_else(|_| panic!("{name}.{n}: no length in {t}"))),
                None => (t.clone(), 1),
            };
            assert!(["f32", "u32", "i32"].contains(&kind.as_str()), "{name}.{n}: not a 4-byte scalar: {t}");
            let leaf = (n, at, kind, count);
            at += 4 * count;
            leaf
        })
        .collect();
    (leaves, at)
}

/// A WGSL struct's fields as bytes by WGSL's own rules (a vec2 aligns to 8, a vec3 and a vec4 to 16, and a scalar may
/// follow a vec3 in its last four bytes; a struct aligns to its widest member and its size is rounded up to that), a
/// nested struct's fields taken in place: the fields, the size and the alignment.
fn wgsl_layout(src: &str, name: &str) -> (Vec<Leaf>, usize, usize) {
    let (mut leaves, mut at, mut widest) = (Vec::new(), 0, 4);
    for (n, t) in wgsl_fields(src, name) {
        let vector = |len: &str| t.strip_prefix(len).and_then(|k| k.strip_prefix('<')).and_then(|k| k.strip_suffix('>')).map(str::to_string);
        let (kind, count, size, align) = if let Some(k) = vector("vec2") {
            (k, 2, 8, 8)
        } else if let Some(k) = vector("vec3") {
            (k, 3, 12, 16)
        } else if let Some(k) = vector("vec4") {
            (k, 4, 16, 16)
        } else if ["f32", "u32", "i32"].contains(&t.as_str()) {
            (t.clone(), 1, 4, 4)
        } else if t == "atomic<u32>" {
            ("u32".to_string(), 1, 4, 4)
        } else {
            let (inner, size, align) = wgsl_layout(src, &t);
            at = round_up(at, align);
            leaves.extend(inner.into_iter().map(|(n, o, k, c)| (n, at + o, k, c)));
            at += size;
            widest = widest.max(align);
            continue;
        };
        at = round_up(at, align);
        leaves.push((n, at, kind, count));
        at += size;
        widest = widest.max(align);
    }
    (leaves, round_up(at, widest), widest)
}

/// Fails unless a plain-bytes Rust record (`#[repr(C)]`, `bytemuck::Pod`: `assert_same_record`'s layout rule does not
/// hold for these) and a WGSL struct are the same bytes: every 4-byte scalar of the one is a scalar of the same kind at
/// the same byte of the other, fields that start at the same byte have the same name (or are a pair in `renamed`, the
/// Rust name first), and the sizes agree. Padding fields (`pad` or `_pad`, with or without a number after it) count as
/// nothing on either side, and a nested WGSL struct as its fields. Gives the size in bytes.
pub fn assert_same_bytes(rust_src: &str, rust_name: &str, wgsl_src: &str, wgsl_name: &str, renamed: &[(&str, &str)]) -> usize {
    let (rust, rust_size) = pod_layout(rust_src, rust_name);
    let (wgsl, wgsl_size, _) = wgsl_layout(wgsl_src, wgsl_name);
    // (Padding by its exact names only, `pad`, `_pad`, `pad1`, `_pad2`: a real field called `padding_m` is a field.)
    let pad = |n: &str| n.trim_start_matches('_').strip_prefix("pad").is_some_and(|rest| rest.chars().all(|c| c.is_ascii_digit()));
    let scalars = |leaves: &[Leaf]| -> BTreeMap<usize, String> {
        leaves.iter().filter(|l| !pad(&l.0)).flat_map(|(_, at, kind, count)| (0..*count).map(move |i| (*at + 4 * i, kind.clone()))).collect()
    };
    assert_eq!(scalars(&rust), scalars(&wgsl), "{rust_name} against the shader's {wgsl_name}: the scalars at each byte");
    for (name, at, ..) in rust.iter().filter(|l| !pad(&l.0)) {
        if let Some((twin, ..)) = wgsl.iter().find(|w| w.1 == *at && !pad(&w.0)) {
            assert!(name == twin || renamed.contains(&(name.as_str(), twin.as_str())), "{rust_name}.{name} is {wgsl_name}.{twin} at byte {at}");
        }
    }
    assert_eq!(rust_size, wgsl_size, "{rust_name} against the shader's {wgsl_name}: the size");
    rust_size
}

/// The length of a WGSL `array<T, N>` type.
pub fn array_len(ty: &str) -> usize {
    let n = ty.trim().trim_end_matches('>').rsplit(',').next().unwrap_or("").trim();
    n.parse().unwrap_or_else(|_| panic!("not a sized array: {ty}"))
}

/// The type a shader declares a variable of a bind group with: `var<storage, read> NAME: TYPE;`.
pub fn var_type(src: &str, name: &str) -> String {
    let key = format!(" {name}: ");
    let line = src.lines().find(|l| l.contains("var") && l.contains("@binding") && l.contains(&key)).unwrap_or_else(|| panic!("no bound variable {name}"));
    let at = line.find(&key).unwrap_or(0) + key.len();
    line[at..].trim().trim_end_matches(';').to_string()
}

/// A shader constant's value as written: `const NAME: TYPE = VALUE;`.
pub fn const_value(src: &str, name: &str) -> String {
    let key = format!("const {name}:");
    let line = src.lines().map(str::trim).find(|l| l.starts_with(&key)).unwrap_or_else(|| panic!("no const {name}"));
    let value = line.split_once('=').map(|(_, v)| v).unwrap_or_else(|| panic!("const {name} has no value"));
    value.split("//").next().unwrap_or("").trim().trim_end_matches(';').trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_readers_read_both_languages() {
        let wgsl = "struct Light {\n    // where\n    pos: vec4<f32>,\n    many: array<vec4<f32>, 6>, // six\n};\nconst N: u32 = 6; // n\n@group(0) @binding(1) var<storage, read> lights: array<Light, 12>;\n";
        let rust = "/// A light.\n#[derive(Clone)]\npub struct LightGpu {\n    /// Where.\n    pub pos: Vec4,\n    pub(crate) many: [Vec4; PARTS * 2],\n}\n";
        assert_eq!(wgsl_fields(wgsl, "Light"), [("pos".to_string(), "vec4<f32>".to_string()), ("many".to_string(), "array<vec4<f32>, 6>".to_string())]);
        assert_same_record(rust, "LightGpu", wgsl, "Light", &[("PARTS", 3)], &[]);
        assert_eq!(const_value(wgsl, "N"), "6");
        assert_eq!(array_len(&var_type(wgsl, "lights")), 12);
        assert_eq!(as_wgsl("[[Vec4; 3]; BONES]", &[("BONES", 128)], &[]), "array<array<vec4<f32>, 3>, 128>");
        assert_eq!(as_wgsl("[Vec4; TEXELS / 4]", &[("TEXELS", 1024)], &[]), "array<vec4<f32>, 256>");
        assert_eq!(as_wgsl("[Vec4; LIGHTS - 1]", &[("LIGHTS", 4)], &[]), "array<vec4<f32>, 3>");
        assert_eq!(as_wgsl("LightGpu", &[], &[("LightGpu", "Light")]), "Light");
    }

    const WGSL_BYTES: &str = "struct Inner {\n    pos: vec3<f32>,\n    bits: u32,\n}\nstruct Rec {\n    inner: Inner,\n    id: vec2<i32>,\n    count: atomic<u32>,\n    pad0: u32,\n    tint: vec4<f32>,\n}\n";

    #[test]
    fn plain_bytes_records_are_compared_byte_for_byte() {
        // (A vec3 with a scalar in its last four bytes, a nested struct, a renamed field, padding named differently.)
        let rust = "#[repr(C)]\npub struct RecGpu {\n    pub pos: [f32; 3],\n    pub packed: u32,\n    pub id: [i32; 2],\n    pub count: u32,\n    pub _pad: u32,\n    pub tint: [f32; 4],\n}\n";
        assert_eq!(assert_same_bytes(rust, "RecGpu", WGSL_BYTES, "Rec", &[("packed", "bits")]), 48);
        // (Two scalars a vector spells out: `id_x`, `id_y` for `id`.)
        let split = WGSL_BYTES.replace("    id: vec2<i32>,\n", "    id_x: i32,\n    id_y: i32,\n");
        assert_eq!(assert_same_bytes(rust, "RecGpu", &split, "Rec", &[("packed", "bits"), ("id", "id_x")]), 48);
    }

    #[test]
    #[should_panic(expected = "the scalars at each byte")]
    fn a_field_of_another_kind_fails() {
        let rust = "pub struct RecGpu {\n    pub pos: [f32; 3],\n    pub bits: u32,\n    pub id: [u32; 2],\n    pub count: u32,\n    pub pad: u32,\n    pub tint: [f32; 4],\n}\n";
        assert_same_bytes(rust, "RecGpu", WGSL_BYTES, "Rec", &[]);
    }

    #[test]
    #[should_panic(expected = "the scalars at each byte")]
    fn a_field_whose_name_only_starts_with_pad_is_compared() {
        // (`padding` here is a float where the shader has a u32 it calls `padding` too: not padding, so it must match.)
        let rust = "pub struct RecGpu {\n    pub pos: [f32; 3],\n    pub bits: u32,\n    pub id: [i32; 2],\n    pub count: u32,\n    pub padding: f32,\n    pub tint: [f32; 4],\n}\n";
        let wgsl = WGSL_BYTES.replace("    pad0: u32,\n", "    padding: u32,\n");
        assert_same_bytes(rust, "RecGpu", &wgsl, "Rec", &[]);
    }

    #[test]
    #[should_panic(expected = "RecGpu.count is Rec.id at byte 16")]
    fn two_fields_swapped_fail_by_their_names() {
        let rust = "pub struct RecGpu {\n    pub pos: [f32; 3],\n    pub bits: u32,\n    pub count: [i32; 2],\n    pub id: u32,\n    pub pad: u32,\n    pub tint: [f32; 4],\n}\n";
        assert_same_bytes(rust, "RecGpu", WGSL_BYTES, "Rec", &[]);
    }

    #[test]
    #[should_panic(expected = "the scalars at each byte")]
    fn padding_the_shader_adds_by_itself_fails() {
        // (A vec4 after 20 bytes starts at byte 32 in WGSL; the Rust record without a pad field has it at 24.)
        let rust = "pub struct RecGpu {\n    pub pos: [f32; 3],\n    pub bits: u32,\n    pub id: [i32; 2],\n    pub tint: [f32; 4],\n}\n";
        let wgsl = WGSL_BYTES.replace("    count: atomic<u32>,\n    pad0: u32,\n", "");
        assert_same_bytes(rust, "RecGpu", &wgsl, "Rec", &[]);
    }
}
