//! Optional agreement check between the gameplay query and the actual GPU
//! water sampler. SE_OCEAN_VERIFY=N samples one frame in N, asynchronously.
//! In ordinary play there is no extra pipeline, staging buffer or readback.
use super::*;
use std::sync::{Arc, OnceLock};

const COUNT: usize = 32;
const BYTES: u64 = (COUNT * 3 * size_of::<[f32; 4]>()) as u64;

fn rate() -> u32 {
    static RATE: OnceLock<u32> = OnceLock::new();
    *RATE.get_or_init(|| std::env::var("SE_OCEAN_VERIFY").ok().and_then(|v| v.parse().ok()).unwrap_or(0))
}

#[derive(Clone, Default)]
pub(super) struct Capture {
    next: Option<Arc<Probe>>,
    tick: u64,
}

struct Probe {
    points: [[f32; 4]; COUNT],
    cpu: [Vec4; COUNT],
    tick: u64,
    seed: u64,
    hs: f32,
    ior: f32,
    coast: bool,
    packets: usize,
}

impl Capture {
    pub(super) fn sample(&mut self, terrain: &Terrain, sea: &State, detail: f32) {
        self.next = None;
        let period = rate();
        if period == 0 || detail < 0.999 { return; }
        self.tick = self.tick.wrapping_add(1);
        if !self.tick.is_multiple_of(period as u64) { return; }

        let f = sea.basis;
        let mut data = Probe {
            points: [[0.; 4]; COUNT], cpu: [Vec4::ZERO; COUNT],
            tick: self.tick, seed: sea.liquid.seed, hs: sea.waves.hs, ior: sea.liquid.ior,
            coast: !sea.coast.texels().is_empty(), packets: sea.pulses.len(),
        };
        let last = sea.pulses.iter().min_by(|a, b| a.age.total_cmp(&b.age));
        for i in 0..COUNT {
            // Sample at the eye, across nearby chop, farther from the
            // camera and, when present, across a recently displaced rim.
            let a = (i + 7 * (self.tick as usize % 11)) as f32 * 2.399_963;
            let unit = Vec2::new(a.cos(), a.sin());
            let mut xy = if i == 0 { Vec2::ZERO } else { unit * [0.9, 5.5, 28., 64.][i / 8] };
            if i >= 24 && let Some(p) = last {
                let (q, _, _) = p.pack(&f);
                if q.xy().length() < 82. { xy = q.xy() + unit * (q.w * (i - 24) as f32 / 6.); }
            }
            let at = f.origin + f.lift(xy);
            let d = at.normalize();
            let bed = terrain.ground_height(d).unwrap_or(-(sea.liquid.depth_m as f64));
            let tide = sea.tide.level(d);
            let (_, wave) = sea.field(bed, at, 0.);
            data.points[i] = [xy.x, xy.y, bed as f32, tide as f32];
            data.cpu[i] = Vec4::new(wave.height, wave.slope.x, wave.slope.y, wave.foam);
        }
        self.next = Some(Arc::new(data));
    }
}

pub(super) struct Pass {
    layout: BindGroupLayoutDescriptor,
    pipeline: CachedComputePipelineId,
    io: Buffer,
}

impl Pass {
    pub(super) fn create(device: &RenderDevice, assets: &AssetServer, cache: &PipelineCache) -> Option<Self> {
        if rate() == 0 { return None; }
        let layout = BindGroupLayoutDescriptor::new("ocean compare", &BindGroupLayoutEntries::sequential(
            ShaderStages::COMPUTE, (
                storage_buffer_read_only_sized(false, Some(OceanFrame::min_size())),
                texture_2d_array(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
                storage_buffer_sized(false, None),
            ),
        ));
        let pipeline = cache.queue_compute_pipeline(ComputePipelineDescriptor {
            label: Some("ocean compare".into()), layout: vec![layout.clone()],
            shader: assets.load("shaders/ocean_verify.wesl"),
            entry_point: Some("compare".into()), ..default()
        });
        let io = device.create_buffer(&BufferDescriptor {
            label: Some("ocean comparison points"), size: BYTES,
            usage: BufferUsages::STORAGE | BufferUsages::COPY_SRC | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Some(Self { layout, pipeline, io })
    }
}

pub(super) struct Pending(Buffer, Arc<Probe>);

#[allow(clippy::too_many_arguments)]
pub(super) fn record(
    encoder: &mut wgpu::CommandEncoder, capture: &Capture, pipe: &Integrate,
    device: &RenderDevice, queue: &RenderQueue, cache: &PipelineCache,
    state: &GpuShaderBuffer, tex: &GpuImage,
) -> Option<Pending> {
    let pass = pipe.compare.as_ref()?;
    let data = capture.next.as_ref()?;
    let pipeline = cache.get_compute_pipeline(pass.pipeline)?;
    queue.write_buffer(&pass.io, 0, bytemuck::cast_slice(&data.points));
    let layout = cache.get_bind_group_layout(&pass.layout);
    let group = device.create_bind_group("ocean compare", &layout,
        &BindGroupEntries::sequential((state.buffer.as_entire_binding(), &tex.texture_view,
            &pipe.linear, pass.io.as_entire_binding())));
    {
        let mut compute = encoder.begin_compute_pass(&ComputePassDescriptor::default());
        compute.set_pipeline(pipeline);
        compute.set_bind_group(0, &group, &[]);
        compute.dispatch_workgroups(1, 1, 1);
    }
    let staging = device.create_buffer(&BufferDescriptor {
        label: Some("ocean compare staging"), size: BYTES,
        usage: BufferUsages::MAP_READ | BufferUsages::COPY_DST, mapped_at_creation: false,
    });
    encoder.copy_buffer_to_buffer(&pass.io, 0, &staging, 0, BYTES);
    Some(Pending(staging, data.clone()))
}

impl Pending {
    pub(super) fn receive(self) {
        let Self(buffer, data) = self;
        let hold = buffer.clone();
        buffer.slice(..).map_async(MapMode::Read, move |result| {
            if let Err(e) = result {
                error!("ocean compare: staging failed {e}");
                return;
            }
            let Ok(bytes) = hold.slice(..).get_mapped_range() else {
                error!("ocean compare: no data");
                return;
            };
            data.report(bytemuck::cast_slice(&bytes));
            drop(bytes);
            hold.unmap();
        });
    }
}

impl Probe {
    fn report(&self, result: &[[f32; 4]]) {
        if result.len() != COUNT * 3 {
            error!("ocean compare: missing samples");
            return;
        }
        let mut power = Vec4::ZERO;
        let mut peak = 0.;
        let mut index = 0;
        let mut reference = 0.;
        let mut eye = 0.;
        for (i, (cpu, v)) in self.cpu.iter().zip(result).enumerate() {
            let actual = Vec4::from_array(*v);
            if !cpu.is_finite() || !actual.is_finite() {
                error!("ocean compare: nonfinite value in sample {i}");
                return;
            }
            let delta = actual - *cpu;
            power += delta * delta;
            reference += cpu.x * cpu.x;
            if i == 0 { eye = delta.x.abs(); }
            if delta.x.abs() > peak {
                peak = delta.x.abs();
                index = i;
            }
        }
        let w = 1. / COUNT as f32;
        let p = self.points[index];
        let mut spume = 0.;
        let mut max_tau = 0_f32;
        for s in &result[COUNT..COUNT * 2] {
            if !s.iter().all(|v| v.is_finite()) || !(0.0..=1.001).contains(&s[0]) || s[2] < 0. {
                error!("ocean compare: invalid airborne column {s:?}");
                return;
            }
            spume += s[0] * w;
            max_tau = max_tau.max(s[0]);
        }
        let (mut power_sky, mut worst_sky) = (0_f64, 0_f64);
        for &[mu, rms, bias, gpu] in &result[2 * COUNT..] {
            if !(0.0..=1.).contains(&mu) || !(0.01..0.46).contains(&rms)
                || !(-0.25..0.25).contains(&bias) || !(0.0..=1.).contains(&gpu) {
                error!("ocean compare: invalid reflection probe {mu} {rms} {bias} {gpu}");
                return;
            }
            let reference = sky_integral(self.ior as f64, mu as f64, rms as f64, bias as f64);
            let diff = (gpu as f64 - reference).abs();
            power_sky += diff * diff;
            worst_sky = worst_sky.max(diff);
        }
        let sky_rms = (power_sky / COUNT as f64).sqrt();
        info!("ocean compare: tick {} seed {} Hs {:.4} coast {} packets {} count {COUNT} rms {:.6} peak {peak:.6} eye {eye:.6} slope {:.6} foam {:.6} reference {:.6} at {:.3} {:.3} cpu {:.5} gpu {:.5} spume {spume:.7} maximum {max_tau:.7} sky_rms {sky_rms:.6} sky_max {worst_sky:.6}",
            self.tick, self.seed, self.hs, self.coast, self.packets, (power.x * w).sqrt(),
            ((power.y + power.z) * w).sqrt(), (power.w * w).sqrt(), (reference * w).sqrt(),
            p[0], p[1], self.cpu[index].x, result[index][0]);
    }
}

// Mean unpolarised air to liquid reflectance over visible Gaussian
// microfacets. The view lies in the x,z plane. Integrate in standard
// deviation units on the CPU, independently of the shader's fit. Skip
// the invisible half space and use symmetry across the viewing plane.
fn sky_integral(eta: f64, mu: f64, rms: f64, bias: f64) -> f64 {
    let sx = rms * (0.5 * (1. + bias)).sqrt();
    let sy = rms * (0.5 * (1. - bias)).sqrt();
    let along = sx * (1. - mu * mu).max(0.).sqrt();
    let lo = (-mu / along.max(1e-15)).max(-5.);
    let eta2 = eta * eta;
    let side: [(f64, f64); 12] = std::array::from_fn(|j| {
        let b = (j as f64 + 0.5) * (5. / 12.);
        ((b * sy).powi(2), (-0.5 * b * b).exp())
    });
    let (mut total, mut area) = (0., 0.);
    for i in 0..40 {
        let a = lo + (5. - lo) * ((i as f64 + 0.5) / 40.);
        let projected = mu + a * along;
        let w = projected * (-0.5 * a * a).exp();
        let den = 1. + (a * sx).powi(2);
        for &(yy, density) in &side {
            let cosine = projected / (den + yy).sqrt();
            let t = (eta2 - 1. + cosine * cosine).sqrt();
            let rs = (cosine - t) / (cosine + t);
            let rp = (eta2 * cosine - t) / (eta2 * cosine + t);
            area += w * density;
            total += w * density * 0.5 * (rs * rs + rp * rp);
        }
    }
    total / area.max(1e-30)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visible_reflection_respects_normal_incidence_and_wind_direction() {
        for n in [1.16_f64, 1.34, 1.58, 1.91] {
            let normal = ((n - 1.) / (n + 1.)).powi(2);
            assert!((sky_integral(n, 1., 0., 0.) - normal).abs() < 1e-12);
            assert!((sky_integral(n, 1e-7, 0., 0.) - 1.).abs() < 1e-5);
            let smooth = sky_integral(n, 0.06, 0.03, 0.);
            let rough = sky_integral(n, 0.06, 0.2, 0.2);
            let cross = sky_integral(n, 0.06, 0.2, -0.2);
            assert!(smooth > cross && cross > rough && rough > normal);
        }
    }
}
