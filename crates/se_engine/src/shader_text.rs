//! For tests only: a shader's text and a Rust file's text, read so a GPU record and its WGSL twin can be compared field
//! for field. A record changed on one side alone still builds; without such a test it shows only as a wrong picture, or as
//! a pipeline that fails the first time it is made. A new record's test is one `assert_same_record` line.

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
}
