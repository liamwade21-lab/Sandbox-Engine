//! Sample the same rain shaft as the particles, plus the GPU's existing lightning channels.
//! One thread at about 12 Hz. Never wait for the GPU or allocate another buffer on a slow frame.

use super::super::*;
use std::sync::{Mutex, atomic::AtomicBool};

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct StormFlash {
    pub source: Vec4,
    pub event: Vec4,
    pub bend: Vec4,
    pub tip: Vec4,
}

#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct WeatherSample {
    // precipitation, snow fraction, fog and dust
    pub local: Vec4,
    pub bolts: [StormFlash; 8],
}

#[derive(Clone, Copy)]
pub(super) struct Stamp {
    pub generation: u64,
    pub clock: f64,
}

#[derive(Resource, Clone, Default, ExtractResource)]
#[extract_app(RenderApp)]
pub(in crate::volumetric_clouds) struct Probe {
    pub(super) request: Option<Stamp>,
    pub(super) inbox: Arc<Mutex<Option<(Stamp, WeatherSample)>>>,
}

pub(in crate::volumetric_clouds) struct Pipeline {
    layout: BindGroupLayoutDescriptor,
    id: CachedComputePipelineId,
}

impl Pipeline {
    pub(in crate::volumetric_clouds) fn new(cache: &PipelineCache, shader: Handle<Shader>) -> Self {
        let cube = || texture_cube(TextureSampleType::Float { filterable: true });
        let layout = BindGroupLayoutDescriptor::new(
            "weather_listener",
            &BindGroupLayoutEntries::with_indices(
                ShaderStages::COMPUTE,
                (
                    (0, uniform_buffer::<CloudView>(true)),
                    (3, texture_3d(TextureSampleType::Float { filterable: true })),
                    (5, sampler(SamplerBindingType::Filtering)),
                    (9, sampler(SamplerBindingType::Filtering)),
                    (15, cube()),
                    (16, cube()),
                    (17, cube()),
                    (18, storage_buffer_read_only_sized(false, None)),
                    (19, texture_2d_array(TextureSampleType::Float { filterable: true })),
                    (27, cube()),
                    (37, storage_buffer_sized(false, None)),
                ),
            ),
        );
        let id = cache.queue_compute_pipeline(ComputePipelineDescriptor {
            label: Some("weather_listener".into()),
            layout: vec![layout.clone()],
            shader,
            shader_defs: vec!["NO_MSAA".into()],
            entry_point: Some("weather_listener".into()),
            ..default()
        });
        Self { layout, id }
    }
}

#[derive(Resource, Default)]
pub(in crate::volumetric_clouds) struct Readback {
    buffers: Option<(Buffer, Buffer)>,
    busy: Arc<AtomicBool>,
}

impl Readback {
    #[allow(clippy::too_many_arguments)]
    pub(in crate::volumetric_clouds) fn sample(
        &mut self,
        probe: &Probe,
        encoder: &mut CommandEncoder,
        device: &RenderDevice,
        pipes: &CloudPipelines,
        cache: &PipelineCache,
        view: BindingResource<'_>,
        offset: u32,
        shape: &TextureView,
        cube: &TextureView,
        weather: &TextureView,
        fx: &TextureView,
        flashes: &Buffer,
        detail: &TextureView,
        pattern: &TextureView,
    ) {
        let Some(stamp) = probe.request else { return };
        let Some(pipe) = cache.get_compute_pipeline(pipes.listener.id) else { return };
        if self.busy.swap(true, Ordering::AcqRel) {
            return;
        }
        const SIZE: u64 = size_of::<WeatherSample>() as u64;
        let (out, staging) = self.buffers.get_or_insert_with(|| {
            let buffer =
                |label, usage| device.create_buffer(&BufferDescriptor { label: Some(label), size: SIZE, usage, mapped_at_creation: false });
            (
                buffer("weather_listener", BufferUsages::STORAGE | BufferUsages::COPY_SRC),
                buffer("weather_listener_copy", BufferUsages::MAP_READ | BufferUsages::COPY_DST),
            )
        });
        let group = device.create_bind_group(
            "weather_listener",
            &cache.get_bind_group_layout(&pipes.listener.layout),
            &BindGroupEntries::with_indices((
                (0, view),
                (3, shape),
                (5, &pipes.repeat),
                (9, &pipes.clamp),
                (15, cube),
                (16, weather),
                (17, fx),
                (18, flashes.as_entire_binding()),
                (19, detail),
                (27, pattern),
                (37, out.as_entire_binding()),
            )),
        );
        {
            let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor { label: Some("weather_listener"), ..default() });
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, &group, &[offset]);
            pass.dispatch_workgroups(1, 1, 1);
        }
        encoder.copy_buffer_to_buffer(out, 0, staging, 0, SIZE);
        let (buffer, busy, inbox) = (staging.clone(), self.busy.clone(), probe.inbox.clone());
        encoder.map_buffer_on_submit(staging, MapMode::Read, .., move |result| {
            if result.is_ok() {
                if let Ok(data) = buffer.slice(..).get_mapped_range()
                    && let Ok(mut slot) = inbox.try_lock()
                {
                    *slot = Some((stamp, bytemuck::pod_read_unaligned(&data)));
                }
                buffer.unmap();
            }
            busy.store(false, Ordering::Release);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shader_text::{assert_same_record, shader, source};
    #[test]
    fn listener_matches_both_weather_shaders() {
        let rust = source("volumetric_clouds/audio/probe.rs");
        assert_same_record(&rust, "StormFlash", &shader("weather_geometry.wesl"), "StormFlash", &[], &[]);
        assert_same_record(
            &rust,
            "WeatherSample",
            &shader("volumetric_clouds.wesl"),
            "WeatherSample",
            &[],
            &[("StormFlash", "StormFlash")],
        );
        assert_eq!(size_of::<WeatherSample>(), 528);
    }
}
