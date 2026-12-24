import super::ocean_common::{OceanFrame, wave_mode, wave_packet, WAKE_TRACK, TRACK_METRES, principal, CAP_LAYER};
import super::surface_class::hash31;

@group(0) @binding(0) var<storage, read> frame: OceanFrame;
@group(0) @binding(1) var grids: texture_storage_2d_array<rgba16float, write>;
@group(0) @binding(2) var<storage, read> shallow: array<vec4<f32>>;

// A true three-dimensional cellular field cut by the planet. Cache edge
// distance, a plate key and the projected bevel once in two clipmaps. The
// wave grid origin stays close to the observer, independently of rendering
// precision. Ocean/ice.rs evaluates these same centres for the physics mask.
const LONG: u32 = 128u;
const SHORT: u32 = 32u;

fn plates(p: vec2<f32>) -> vec4<f32> {
    let n = cross(frame.east.xyz, frame.north.xyz);
    let space = frame.ice_origin.xyz + frame.east.xyz * p.x + frame.north.xyz * p.y
        - n * (0.5 * frame.ice_origin.w * dot(p, p));
    // Physical leads use the same displacement in ice::deform.
    let h = fract(space * 0.03125) * 32.0;
    let phase = (h.yzx * 2.0 + h.zxy - h) * (6.283185307 / 32.0);
    let q = (space + sin(phase) * 1.18 + sin(2.0 * phase.yzx + phase) * 0.48
        + sin(5.0 * phase.zxy - phase.yzx) * 0.16) * 0.0625;
    let cell = vec3<i32>(floor(q));
    let local = fract(q);
    var r = vec2<f32>(9.0);
    var label = vec3<i32>(0);
    var edge = vec3<f32>(0.0);
    var closest = vec3<f32>(0.0);
    let shift = vec3<i32>(41, 139, 379);
    for (var i = 0; i < 27; i++) {
        let step = vec3<i32>(i % 3 - 1, i / 3 % 3 - 1, i / 9 - 1);
        let key = (cell + step) & vec3<i32>(1023);
        let centre = vec3<f32>(hash31(key), hash31(key + shift), hash31(key - shift)) * 0.72 + 0.14;
        let delta = vec3<f32>(step) + centre - local;
        let d2 = dot(delta, delta);
        if d2 < r.x {
            r = vec2<f32>(d2, r.x);
            edge = closest - delta;
            closest = delta;
            label = key;
        } else if d2 < r.y {
            r.y = d2;
            edge = delta - closest;
        }
    }
    let inv = 1.0 / max(0.001, length(edge));
    let d = (r.y - r.x) * 8.0 * inv;
    let axis = edge * inv;
    return vec4<f32>(d, hash31(label + shift * 2), dot(axis, frame.east.xyz), dot(axis, frame.north.xyz));
}

// Cull once per tile. Each of the first 48 lanes owns one disturbance.
// Scanning the set bits of each mask in ascending index order makes
// overlapping packets accumulate in the same order as gameplay.
var<workgroup> touches: array<atomic<u32>, 2>;

fn reaches_tile(i: u32, centre: vec2<f32>, reach: f32) -> bool {
    let a = frame.rings[i];
    let b = frame.jets[i];
    let q = centre - a.xy;
    let outer = a.w + 4.0 * a.z;
    if b.z < 0.0 {
        let projected = (abs(b.x) + abs(b.y)) * reach;
        let end = min(frame.froth[i].y * 0.92, -0.47 * b.z) + projected;
        let along = dot(q, b.xy);
        let across = abs(q.x * b.y - q.y * b.x);
        return along >= b.z - end && along <= end && across <= outer + projected;
    }
    let delta = max(abs(q) - reach, vec2<f32>(0.0));
    return dot(delta, delta) <= outer * outer;
}

// Complex amplitude of the narrow long wave group. Differentiate
// both quadratures before squaring it. This retains cross harmonics
// with one sine and cosine per mode, in step with spectrum/bound.rs.
struct GroupSum {
    value: vec2<f32>,
    real_slope: vec2<f32>,
    imag_slope: vec2<f32>,
};

fn accumulate(carrier: ptr<function, GroupSum>, k: vec2<f32>, component: vec2<f32>) {
    (*carrier).value += component;
    (*carrier).real_slope -= k * component.y;
    (*carrier).imag_slope += k * component.x;
}

fn second_harmonic(carrier: GroupSum) -> vec3<f32> {
    let z = carrier.value;
    return vec3<f32>(0.5 * (z.x * z.x - z.y * z.y), carrier.real_slope * z.x - carrier.imag_slope * z.y);
}

// Match Fractures::constrain in the body query. The ice carries the
// pressure outside an opening. Taper both displacement and its derivative.
fn ice_response(p: vec2<f32>, input: vec4<f32>) -> vec4<f32> {
    var q = 1.0;
    var grad = vec2<f32>(0.0);
    var standing = vec3<f32>(0.0);
    for (var i = 0u; i < 8u; i++) {
        let h = frame.leads[i];
        if h.z <= 0.0 { break; }
        let d = p - h.xy;
        let f = dot(d, d) / (h.z * h.z);
        // The three disk modes have zero net volume and a clamped
        // boundary. Their pressure, height and gradient are evaluated
        // with the same coefficients as ice/fracture.rs on the CPU.
        if f < 0.85 * 0.85 {
            let span = 0.85 * h.z;
            let v = d / span;
            let t = dot(v, v);
            let u = 1.0 - t;
            let a = frame.rocking[i];
            let tilt = dot(v, a.yz);
            let shape = a.x * (1.0 - 4.0 * t) + tilt + a.w * (1.0 + t * (30.0 * t - 16.0));
            let radial = a.x * (12.0 * t - 6.0) - 2.0 * tilt + a.w * (-18.0 + t * (108.0 - 120.0 * t));
            let slope = (2.0 * v * u * radial + a.yz * (u * u)) / span;
            standing += vec3<f32>(u * u * shape, slope);
        }
        if f < q {
            q = f;
            grad = d * (2.0 / (h.z * h.z));
        }
    }
    let solid = smoothstep(0.54, 0.935, frame.optical.y);
    let u = clamp((q - 0.16) / 0.55, 0.0, 1.0);
    let w = 1.0 - solid * u * u * (3.0 - 2.0 * u);
    let slope = grad * (-solid * 6.0 * u * (1.0 - u) / 0.55);
    return input * w + vec4<f32>(standing.x, standing.yz + slope * input.x, 0.0);
}

@compute @workgroup_size(8, 8, 1)
fn integrate(@builtin(global_invocation_id) id: vec3<u32>, @builtin(workgroup_id) tile: vec3<u32>,
    @builtin(local_invocation_index) lane: u32) {
    let layer = tile.z;
    // Plane 7 writes WAKE_TRACK. Layer 7 itself holds advected foam.
    if layer == 6u {
        if dot(frame.coast_map.zw, frame.coast_map.zw) < 1e-10 { return; }
        let side = u32(sqrt(0.5 * f32(arrayLength(&shallow))) + 0.5);
        if id.x < side && id.y < side {
            let index = id.x + id.y * side;
            textureStore(grids, vec2<i32>(id.xy), 6, shallow[index]);
            // Convert the solver axes to the same tangent frame as the spectrum.
            let m = shallow[index + side * side];
            let rot = frame.coast_map.zw * f32(side);
            let velocity = vec2<f32>(dot(rot, m.xy), rot.x * m.y - rot.y * m.x);
            textureStore(grids, vec2<i32>(id.xy + vec2<u32>(side, 0u)), 6, vec4<f32>(velocity, m.zw));
            // A central difference on the grid commutes with a cardinal
            // spline. Differentiate once per metre, not four more cubic
            // lookups for every pixel of the view. The outer cells have
            // zero surf weight. Store slopes with the velocity rotation.
            let a = index - min(id.x, 1u);
            let b = index + min(side - 1u - id.x, 1u);
            let c = index - min(id.y, 1u) * side;
            let d = index + min(side - 1u - id.y, 1u) * side;
            let grad = 0.5 * vec2<f32>(shallow[b].x - shallow[a].x, shallow[d].x - shallow[c].x);
            let slope = vec2<f32>(dot(rot, grad), rot.x * grad.y - rot.y * grad.x);
            // Share the wet connection to the sea with the slope lookup.
            textureStore(grids, vec2<i32>(id.xy + vec2<u32>(0u, side)), 6, vec4<f32>(slope, m.z, 0.0));
        }
        return;
    }
    if layer >= 4u && layer < 9u && frame.scale.w == 0.0 { return; }
    let uv = (vec2<f32>(id.xy) + 0.5) / vec2<f32>(textureDimensions(grids)) - 0.5;
    var f = vec4<f32>(0.0);
    if layer >= 9u {
        f = plates(uv * select(64.0, 448.0, layer == 10u));
    } else if layer < 4u {
        let p = uv * frame.spans[layer];
        let start = select(0u, LONG + (max(layer, 1u) - 1u) * SHORT, layer > 0u);
        let count = select(LONG, SHORT, layer > 0u);
        var orbital = vec4<f32>(0.0);
        if layer == 0u {
            var carrier: GroupSum;
            for (var i = 0u; i < LONG; i += 1u) {
                let m = frame.modes[i];
                let phase = m.z + dot(p, m.xy);
                let c = cos(phase);
                let s = sin(phase);
                let k = length(m.xy);
                let w = frame.bound[i / 4u][i % 4u];
                let q = 0.5 * m.w * (k - w * w);
                let strain = m.w * k * c;
                f += vec4<f32>(m.w * (c + q * (2.0 * c * c - 1.0)),
                    -m.xy * (m.w * s * (1.0 + 4.0 * q * c)), strain);
                orbital += strain * frame.orbital[i];
                accumulate(&carrier, m.xy, vec2<f32>(c, s) * (m.w * w));
            }
            f += vec4<f32>(second_harmonic(carrier), 0.0);
        } else {
            for (var i = 0u; i < count; i += 1u) {
                let m = wave_mode(frame.modes[start + i], p);
                f += m;
                if layer == 1u { orbital += m.w * frame.orbital[start + i]; }
            }
        }
        if layer < 2u { textureStore(grids, vec2<i32>(id.xy), 13 + i32(layer), orbital); }
    } else {
        let fine = select(TRACK_METRES, frame.adjust.z, layer == 4u);
        let size = select(select(frame.adjust.w, fine, layer == 4u || layer == 7u), frame.spans.y, layer == 8u);
        let p = uv * size;
        let pitch = size / f32(textureDimensions(grids).x);
        let centre = (vec2<f32>(tile.xy) * 8.0 + 4.0) * pitch - 0.5 * size;
        // Native fast pipelines can omit zero initialisation of workgroup
        // storage. Do not inherit any contacts from a previous tile.
        if lane < 2u { atomicStore(&touches[lane], 0u); }
        workgroupBarrier();
        if lane < u32(frame.scale.w) && reaches_tile(lane, centre, 4.0 * pitch) {
            atomicOr(&touches[lane >> 5u], 1u << (lane & 31u));
        }
        workgroupBarrier();
        for (var part = 0u; part < 2u; part += 1u) {
            var mask = atomicLoad(&touches[part]);
            while mask != 0u {
                let i = firstTrailingBit(mask) + 32u * part;
                if i >= u32(frame.scale.w) { break; }
                let pulse = wave_packet(frame.rings[i], frame.jets[i], frame.froth[i], p);
                f = vec4<f32>(f.xyz + pulse.xyz, f.w + (1.0 - f.w) * pulse.w);
                mask &= mask - 1u;
            }
        }
        if frame.leads[0].z > 0.0 { f = ice_response(p, f); }
    }
    textureStore(grids, vec2<i32>(id.xy), select(i32(layer), WAKE_TRACK, layer == 7u), f);
}

// Two separate, coarser windows on the long part of the original
// spectrum. Store their slopes together. Filter before downsampling to
// keep wavelengths below Nyquist from crawling across the glint.
// For the nearer window integrate both geometric bands for breaking,
// but export only the missing high frequencies as a slope correction.
// The extra work shares the same phase and sine/cosine pair. Normalise
// strain by the variance that survived the filter on this particular GPU.
fn long_slopes(p: vec2<f32>, first: u32, pitch: f32) -> vec4<f32> {
    var slope = vec2<f32>(0.0);
    var strain = vec3<f32>(0.0);
    var energy = 0.0;
    var carrier: GroupSum;
    let active_caps = frame.caps.y > 0.0001;
    let start = select(first, 0u, active_caps);
    let stop = select(LONG, LONG + SHORT, first > 0u);
    for (var i = start; i < stop; i += 1u) {
        let m = frame.modes[i];
        let k = length(m.xy);
        let kp = k * pitch;
        if kp >= 3.11 { break; }
        let y = dot(p, vec2<f32>(-m.y, m.x));
        let curvature = frame.curve[i / 4u][i % 4u] * y * y;
        let phase = m.z + dot(p, m.xy) + curvature;
        let gain = 1.0 - smoothstep(1.20, 3.11, kp);
        let c = cos(phase);
        if i >= first {
            let s = sin(phase);
            var harmonic = min(0.65 * k * m.w, 0.09);
            if i < LONG {
                let w = frame.bound[i / 4u][i % 4u];
                harmonic = 0.5 * m.w * gain * (k - w * w);
                accumulate(&carrier, m.xy, vec2<f32>(c, s) * (m.w * w * gain));
            }
            slope -= m.xy * (gain * m.w * s * (1.0 + 4.0 * harmonic * c));
        }
        if active_caps {
            let ak = k * gain * m.w;
            strain += vec3<f32>(1.0, frame.orbital[i].xy) * (ak * c);
            energy += 0.5 * ak * ak;
        }
    }
    slope += second_harmonic(carrier).yz;
    let rms = sqrt(energy);
    return vec4<f32>(slope, principal(strain.x, strain.yz) / max(rms, 0.003), rms);
}

@compute @workgroup_size(8, 8, 1)
fn outer_field(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = vec2<f32>(textureDimensions(grids));
    let uv = (vec2<f32>(id.xy) + 0.5) / size - 0.5;
    let swell = long_slopes(uv * frame.outer.x + frame.lattice.xy, 0u, frame.outer.x / size.x);
    let chop = long_slopes(uv * frame.outer.y + frame.lattice.zw, LONG, frame.outer.y / size.x);
    textureStore(grids, vec2<i32>(id.xy), 12, vec4<f32>(swell.xy, chop.xy));
    if frame.caps.y > 0.0001 {
        textureStore(grids, vec2<i32>(id.xy), CAP_LAYER, vec4<f32>(chop.zw, swell.zw));
    }
}
