// `MaterialPhaseChange/MaterialPhaseChange` (STF §5.5.1; MaterialPhaseChange__v0.asm): each slot's evaporation and
// condensation (Hertz-Knudsen toward its vapour pressure), sublimation and deposition, melting, freezing and boiling
// (radiative), and snow, with the latent heat never touching the temperature. FR T2.7's two fixes (the joint
// freeze/boil cap and the boiling point) sit beside US's behind their quirk bits. The f32 constants are the binary's
// (the naga translation's literals; the disassembly prints σ as 0.000000).
import super::grid::{tile_texel, inside, atlas_skip, d3d_ftoi, d3d_ftou, d3d_max, d3d_min, d3d_sat, band_area, cell_angles,
    QUIRK_T2_7_JOINT_PHASE_CAP, QUIRK_T2_7_BOILING_POINT};
import super::records::{PerObjectData, MaterialParams, MaterialIndices};

// se_core `PhaseChangeConstants`.
struct PhaseChangeConstants {
    grid_size: f32,
    tile_size_0: f32,
    tile_size_1: f32,
    pad0: f32,
    pad1: f32,
    pad2: f32,
    pad3: f32,
    delta: f32,
    map_index_offset: f32,
    pad4: f32,
    pad5: f32,
    pad6: f32,
    quirks: u32,
    pad7: u32,
    pad8: u32,
    pad9: u32,
}

@group(0) @binding(0) var<uniform> c: PhaseChangeConstants;
@group(0) @binding(1) var datamap: texture_2d<f32>;
@group(0) @binding(2) var totalmaterialmap: texture_2d<f32>;
@group(0) @binding(3) var<storage, read> material_indices: array<MaterialIndices>;
@group(0) @binding(4) var<storage, read> per_object_data: array<PerObjectData>;
@group(0) @binding(5) var<storage, read> material_data: array<MaterialParams>;
@group(0) @binding(6) var<storage, read> index_buffer: array<i32>;
@group(0) @binding(7) var map0: texture_storage_2d<rgba32float, read_write>;
@group(0) @binding(8) var map1: texture_storage_2d<rgba32float, read_write>;
@group(0) @binding(9) var map2: texture_storage_2d<rgba32float, read_write>;
@group(0) @binding(10) var map3: texture_storage_2d<rgba32float, read_write>;

const SIGMA_F: f32 = 0.000000056704;
const HK: f32 = 0.01857;
const CAP: f32 = 0.999;
const SUBLIMATION: f32 = 7.2217226;
const SNOW_RATE: f32 = 0.000007;
const ONE_ATM: f32 = 101325.0;

fn flag(b: bool) -> f32 {
    return select(0.0, 1.0, b);
}

fn fourth(x: f32) -> f32 {
    let x2 = x * x;
    return x2 * x2;
}

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let index = index_buffer[id.z];
    // D3D reads 0 for a record outside the buffer.
    var o = PerObjectData();
    if index >= 0 {
        o = per_object_data[index];
    }
    let er = o.elevation_range;
    // (`ge 0, ER`: a NaN ER passes.)
    if 0.0 >= er {
        return;
    }
    if 0 >= (o.material_flags & 1) {
        return;
    }
    let a = f32(index);
    if atlas_skip(a, c.grid_size, c.quirks) {
        return;
    }
    let ts = vec2<f32>(c.tile_size_0, c.tile_size_1);
    let p = tile_texel(a, c.grid_size, ts, id.xy);
    var p_tot = 0.0;
    var t = 0.0;
    var e_n = 0.0;
    if inside(p, textureDimensions(totalmaterialmap)) {
        p_tot = textureLoad(totalmaterialmap, p, 0).y;
    }
    if inside(p, textureDimensions(datamap)) {
        let d = textureLoad(datamap, p, 0);
        t = d.x;
        e_n = d.y;
    }
    var mi = MaterialIndices();
    if index >= 0 {
        mi = material_indices[index];
    }
    let ang = cell_angles(ts);
    let area = band_area(f32(p.y), ang.y, ang.x) * (o.radius * o.radius);
    let a_og = area / o.surface_gravity;
    let g_oa = o.surface_gravity / area;
    let ad = area * c.delta;
    let k_hk = HK / sqrt(t);
    let aer = area * er;
    let st4 = fourth(t) * SIGMA_F;
    let snow_step = c.delta * SNOW_RATE;
    for (var s = 0; s < 4; s++) {
        let idx = d3d_ftoi(f32(s) + c.map_index_offset);
        var mat_f = 0.0;
        if 0 <= idx && idx < 16 {
            mat_f = mi.value[idx];
        }
        let mp = material_data[d3d_ftou(mat_f)];
        let m = load_slot(s, p);
        // (D3D's max and min drop a NaN: every one below is written out.)
        let h = d3d_max((e_n * er + er * (m.z + m.x)) - o.sea_level_elevation, 0.0);
        let t_loc = -o.lapse_rate * h + t;
        let k_l = aer * mp.liquid_density;
        let k_s = aer * mp.solid_density;
        let ttp = mp.triple_point_temp;
        let ptp = mp.triple_point_pressure;
        let tm = mp.normal_melting_point;
        let tb = mp.normal_boiling_point;
        let tc = mp.critical_point_temp;
        let pc = mp.critical_point_pressure;
        let pv_lo = ((t - ttp) / (tb - ttp)) * (ONE_ATM - ptp) + ptp;
        let tb2 = d3d_max(tb, ttp);
        let p1 = d3d_max(ptp, ONE_ATM);
        let pv_hi = ((t - tb2) / (tc - tb2)) * (pc - p1) + p1;
        let pv = d3d_max(flag(t < tb2) * (pv_lo - pv_hi) + pv_hi, 0.0);
        let p_sub = exp2((t / ttp) * SUBLIMATION);
        let tb_lo = ((p_tot - ptp) / (ONE_ATM - ptp)) * (tb - ttp) + ttp;
        // STF §5.5.1 (quirk kept, FR T2.7 boiling point): US's shader swaps the roles of Tb2 and P1.
        var tb_hi = ((p_tot - tb2) / (pc - tb2)) * (tc - p1) + p1;
        if (c.quirks & QUIRK_T2_7_BOILING_POINT) != 0u {
            // FR T2.7 (boiling point): `TbHi = min(((Ptot − P1)/(Pc − P1))·(Tc − Tb2) + Tb2, Tc)`.
            tb_hi = d3d_min(((p_tot - p1) / (pc - p1)) * (tc - tb2) + tb2, tc);
        }
        let tbe = d3d_max(flag(p_tot < p1) * (tb_lo - tb_hi) + tb_hi, 0.0);
        let m_l = k_l * m.x;
        let m_s = k_s * m.z;
        let m_g = a_og * m.y;
        let em = (-fourth(tm) * SIGMA_F + st4) * ad;
        let eb = (-fourth(tbe) * SIGMA_F + st4) * ad;
        let cond = pv < m.y;
        let dep = p_sub < m.y;
        let q_v = (k_hk * (pv - m.y)) * ad;
        let q_s = (k_hk * (p_sub - m.y)) * ad;
        let bl = flag(t < tbe);
        let am = flag(tm < t);
        let bm = flag(t < tm);
        // A, evaporation (never past Pv).
        let ev = d3d_min(m_l * CAP, ((bl * q_v) * am) * select(1.0, 0.0, cond));
        let pn_a = g_oa * (m.y * a_og + ev);
        let dv = pv * a_og - m_g;
        let ev1 = flag(cond != (pv < pn_a)) * (dv - ev) + ev;
        let m_g1 = m.y * a_og + ev1;
        // B, condensation.
        let co = d3d_min(m_g1 * CAP, ((bl * -q_v) * am) * flag(cond));
        let pn_b = g_oa * (m_g1 - co);
        let xv = -pv * a_og + m_g1;
        let co1 = flag(cond != (pv < pn_b)) * (xv - co) + co;
        var d_liq = co1 - ev1;
        let m_g2 = m_g1 - co1;
        // C, sublimation and deposition (below Tm only).
        let sb = d3d_min(m_s, (bm * q_s) * select(1.0, 0.0, dep));
        let pn_c = g_oa * (m_g2 + d3d_max(sb, 0.0));
        let xs = p_sub * a_og - m_g2;
        let sb1 = d3d_max(flag(dep != (p_sub < pn_c)) * (xs - sb) + sb, 0.0);
        let m_g3 = m_g2 + sb1;
        let dp_min = bm * d3d_min(m_g3, -q_s);
        let dp = flag(dep) * dp_min;
        let pn_d = g_oa * (m_g3 - d3d_max(dp, 0.0));
        let xd = -p_sub * a_og + m_g3;
        let dp1 = d3d_max(flag(dep != (p_sub < pn_d)) * (-dp_min * flag(dep) + xd) + dp, 0.0);
        var d_sol = dp1 - sb1;
        let m_g4 = m_g3 - dp1;
        // D, melting, freezing, boiling.
        let mm = d3d_min(m_s, d3d_max(em, 0.0) / mp.heat_of_fusion);
        d_liq = mm * am + d_liq;
        d_sol = -(am * mm) * flag(0.0 < mm) + d_sol;
        let fz = d3d_min(m_l, d3d_max(-em, 0.0) / mp.heat_of_fusion);
        let bo = d3d_min(m_l, d3d_max(eb, 0.0) / mp.heat_of_vaporization);
        let boils = flag(tbe < t);
        var m_gf = 0.0;
        if (c.quirks & QUIRK_T2_7_JOINT_PHASE_CAP) != 0u {
            // FR T2.7 (joint cap): `fz = Fz·bm; bo = Bo·f(Tbe < T); s = (fz + bo > mL) ? mL/(fz + bo) : 1;
            // dSol += s·fz; dLiq −= s·fz; mGf = s·bo + mG4; dLiq −= s·bo`.
            let fz_b = fz * bm;
            let bo_b = bo * boils;
            let share = select(1.0, m_l / (fz_b + bo_b), fz_b + bo_b > m_l);
            d_sol = d_sol + share * fz_b;
            d_liq = d_liq - share * fz_b;
            m_gf = share * bo_b + m_g4;
            d_liq = d_liq - share * bo_b;
        } else {
            // quirk kept (STF §5.5.1, FR T2.7): freezing and boiling are each capped by mL alone.
            d_sol = fz * bm + d_sol;
            d_liq = -fz * bm + d_liq;
            m_gf = bo * boils + m_g4;
            d_liq = -bo * boils + d_liq;
        }
        // E, snow.
        let w1 = (flag(t_loc < tm) * snow_step) * flag(mp.snow_gas_threshold < m.y) + m.w;
        let wn = d3d_sat(-snow_step * flag(tm < t_loc) + w1);
        let liquid = d_liq / k_l + m.x;
        let solid = d_sol / k_s + m.z;
        let gas = m_gf / a_og;
        store_slot(s, p, vec4<f32>(d3d_max(liquid, 0.0), d3d_max(gas, 0.0), d3d_max(solid, 0.0), wn));
    }
}

// A batch's map by slot: D3D reads 0 outside a texture and drops a write there (a slot past the last material is
// Unity's 4×4 black texture).
fn load_slot(s: i32, p: vec2<u32>) -> vec4<f32> {
    switch s {
        case 0: {
            if inside(p, textureDimensions(map0)) {
                return textureLoad(map0, p);
            }
        }
        case 1: {
            if inside(p, textureDimensions(map1)) {
                return textureLoad(map1, p);
            }
        }
        case 2: {
            if inside(p, textureDimensions(map2)) {
                return textureLoad(map2, p);
            }
        }
        case 3: {
            if inside(p, textureDimensions(map3)) {
                return textureLoad(map3, p);
            }
        }
        default: {}
    }
    return vec4<f32>(0.0);
}

fn store_slot(s: i32, p: vec2<u32>, v: vec4<f32>) {
    switch s {
        case 0: {
            if inside(p, textureDimensions(map0)) {
                textureStore(map0, p, v);
            }
        }
        case 1: {
            if inside(p, textureDimensions(map1)) {
                textureStore(map1, p, v);
            }
        }
        case 2: {
            if inside(p, textureDimensions(map2)) {
                textureStore(map2, p, v);
            }
        }
        case 3: {
            if inside(p, textureDimensions(map3)) {
                textureStore(map3, p, v);
            }
        }
        default: {}
    }
}
