use bevy::math::DVec3;

use super::super::mapping::tile_direction;
use super::*;

/// A copy's staging bytes as the render world lays them out (`Layout::of`), from a dent, a mark and a temperature per
/// texel of the window (by tile column and row) and the two poles' means.
fn bytes_of(map: [u32; 2], window: Window, value: &dyn Fn(u32, u32) -> (f32, f32, f32), poles: [f32; 2]) -> Vec<u8> {
    let l = Layout::of(window);
    let mut b = vec![0u8; l.bytes as usize];
    for y in 0..window.size[1] {
        for x in 0..window.size[0] {
            let (col, row) = ((window.origin[0] + x) % map[0], window.origin[1] + y);
            let (dent, mark, temperature) = value(col, row);
            let at = (y * l.state_pitch + x * STATE_TEXEL) as usize;
            b[at..at + 2].copy_from_slice(&half_bits(dent).to_le_bytes());
            let at = l.start_at as usize + (y * l.start_pitch + x * START_TEXEL) as usize;
            b[at + 8..at + 12].copy_from_slice(&mark.to_le_bytes());
            b[at + 12..at + 16].copy_from_slice(&temperature.to_le_bytes());
        }
    }
    for (k, p) in poles.iter().enumerate() {
        let at = l.poles_at as usize + k * STATE_TEXEL as usize;
        b[at..at + 2].copy_from_slice(&half_bits(*p).to_le_bytes());
    }
    b
}

/// A half float's bits (normal numbers and 0; the mantissa cut, exact for the whole numbers these tests use).
fn half_bits(v: f32) -> u16 {
    if v == 0.0 {
        return 0;
    }
    let b = v.to_bits();
    let exp = ((b >> 23) & 0xff) as i32 - 127 + 15;
    assert!((1..31).contains(&exp), "{v} is not a normal half float");
    (((b >> 16) & 0x8000) | ((exp as u32) << 10) | ((b & 0x7f_ffff) >> 13)) as u16
}

/// The direction of tile coordinates in texels (`c` = (x, y): texel (i, j) at (i, j)).
fn at_texel(map: [u32; 2], c: [f64; 2]) -> DVec3 {
    tile_direction(c[0] / f64::from(map[0]), c[1] / f64::from(map[1]))
}

#[test]
fn a_window_lies_round_its_texel_and_wraps() {
    let map = [256, 128];
    let w = Window::round([10, 60], map);
    assert_eq!(w, Window { origin: [234, 28], size: [64, 64] });
    assert_eq!(w.spans(map), vec![(234, 0, 22), (0, 22, 42)]);
    assert!(w.holds([10, 60], map));
    assert!(w.holds([251, 44], map), "16 texels in from the window's west edge, across the wrap");
    assert!(!w.holds([249, 60], map) && !w.holds([27, 60], map));
    // At a pole the window stops at the tile's edge, and holds everything up to it.
    let s = Window::round([100, 2], map);
    assert_eq!(s.origin[1], 0);
    assert!(s.holds([100, 0], map) && s.holds([100, 47], map) && !s.holds([100, 48], map));
    let n = Window::round([100, 127], map);
    assert_eq!(n.origin[1] + n.size[1], 128);
    assert!(n.holds([100, 127], map));
    // A tile narrower than the window: all of it, every column held.
    let small = Window::round([3, 3], [32, 16]);
    assert_eq!(small, Window { origin: [19, 0], size: [32, 16] });
    assert_eq!(small.spans([32, 16]), vec![(19, 0, 13), (0, 13, 19)]);
    assert!(small.holds([18, 15], [32, 16]));
}

#[test]
fn the_texel_under_a_direction_is_the_mappings() {
    let map = [256, 128];
    assert_eq!(texel_under(at_texel(map, [100.5, 60.5]), map), [100, 60]);
    assert_eq!(texel_under(at_texel(map, [255.9, 127.9]), map), [255, 127]);
    assert_eq!(texel_under(DVec3::Y, map), [128, 127], "the north pole");
}

#[test]
fn a_copy_decodes_and_samples_as_the_ground_does() {
    let map = [256, 128];
    let window = Window::round([250, 64], map);
    // A dent linear in the column across the wrap (Catmull-Rom reproduces a straight line), a mark and temperature.
    let value = |col: u32, row: u32| {
        let x = if col >= 128 { col as f32 - 256.0 } else { col as f32 };
        (2.0 * x - 100.0, row as f32 / 128.0, 300.0 + col as f32)
    };
    let bytes = bytes_of(map, window, &value, [-5.0, 7.0]);
    assert!(DentField::decode(&bytes[..bytes.len() - 1], map, window).is_none(), "too few bytes");
    let f = DentField::decode(&bytes, map, window).unwrap();
    for c in [[250.0, 64.0], [253.25, 70.5], [1.75, 60.2], [255.5, 64.0]] {
        let x = if c[0] >= 128.0 { c[0] - 256.0 } else { c[0] };
        let got = f.dent_at(at_texel(map, c)).unwrap();
        assert!((got - (2.0 * x as f32 - 100.0)).abs() < 1e-3, "{c:?}: {got}");
    }
    let t = f.temperature_k(at_texel(map, [250.5, 64.0])).unwrap();
    assert!((t - 550.5).abs() < 1e-3, "{t}");
    assert!((f.mark(at_texel(map, [250.0, 64.0])).unwrap() - 0.5).abs() < 1e-6);
    // Outside the window (or so near its edge that the filter's texels leave it) the copy says nothing.
    assert!(f.dent_at(at_texel(map, [100.0, 64.0])).is_none());
    assert!(f.dent_at(at_texel(map, [250.0, 31.5])).is_none());
    // The terrain's side of it: the same number in f64.
    let g: &dyn GroundDent = &f;
    assert_eq!(g.dent_m(at_texel(map, [250.0, 64.0])), Some(f64::from(f.dent_at(at_texel(map, [250.0, 64.0])).unwrap())));
}

#[test]
fn at_a_pole_every_direction_reads_its_mean() {
    let map = [64, 32];
    let window = Window::round([0, 0], map);
    let bytes = bytes_of(map, window, &|col, row| (col as f32 + 100.0 * row as f32, 0.0, 0.0), [-40.0, 25.0]);
    let f = DentField::decode(&bytes, map, window).unwrap();
    for col in [0.0, 13.3, 40.0, 63.9] {
        assert!((f.dent_at(at_texel(map, [col, 0.0])).unwrap() + 40.0).abs() < 1e-3, "south {col}");
        assert!((f.dent_at(at_texel(map, [col, 32.0])).unwrap() - 25.0).abs() < 1e-3, "north {col}");
    }
    // Next to a pole the filter reads the far side, half a turn round: still a number, the same from both sides.
    let a = f.dent_at(at_texel(map, [10.0, 0.5])).unwrap();
    let b = f.dent_at(at_texel(map, [10.0, 0.5])).unwrap();
    assert_eq!(a, b);
}

#[test]
fn a_copy_is_asked_for_only_when_something_changed() {
    let map = [256, 128];
    let mut s = WalkState::default();
    let (w, n) = s.order(false, [10, 60], map, 0).expect("the first copy");
    assert_eq!((w.origin, n), ([234, 28], 1));
    assert!(s.order(true, [10, 60], map, 1).is_none(), "one in flight");
    assert!(s.take(1, None) == false && s.copy.is_none(), "a failed map frees the way");
    let (_, n) = s.order(false, [10, 60], map, 2).expect("the fill seen while the first was in flight");
    assert!(!s.take(n + 5, None), "another copy's answer is dropped");
    let bytes = bytes_of(map, w, &|_, _| (1.0, 0.0, 0.0), [0.0, 0.0]);
    assert!(s.take(n, DentField::decode(&bytes, map, w)));
    assert!(s.copy.is_some());
    assert!(s.order(false, [12, 61], map, 3).is_none(), "nothing changed, the camera barely moved");
    assert!(s.order(false, [30, 61], map, 4).is_some(), "the camera near the window's edge");
    // A copy that never comes back is forgotten after a while.
    assert!(s.order(true, [30, 61], map, 4 + LOST_AFTER - 1).is_none());
    assert!(s.order(false, [30, 61], map, 4 + LOST_AFTER).is_some());
    assert_eq!((s.asked, s.received), (4, 1));
}

/// The draw pass keeps the dent in the start's metres, so a merge that rescales the elevation range keeps the crater to
/// the drawn scale (the ground is drawn `scale()` times): `dent_of` takes the start's range, not the range now.
#[test]
fn the_dent_is_kept_in_the_starts_metres() {
    let s = crate::shader_text::shader("usim/surface/draw_maps.wesl");
    assert!(s.contains("return -(d.z * k.surface.w - s0.y);"));
    assert!(s.contains("s0 = vec4<f32>(d.x, d.z * k.surface.w, 0.0, t);"));
}

/// The CPU copy samples as the ground's shader does: `dent.wesl`'s own functions run on this machine's GPU over a small
/// map, against `DentField::dent_at` at the same directions (inside, across the wrap, beside and at the poles). Needs a
/// Vulkan GPU: ignored.
#[test]
#[ignore]
fn the_cpu_copy_samples_as_the_ground_shader_does() {
    use bevy::render::renderer::RenderQueue;
    use bevy::render::settings::{Backends, RenderResources, WgpuSettings};

    use super::super::kernels::compose;

    const KERNEL: &str = "import super::dent::{dent_coord, dent_displacement};
@group(0) @binding(0) var state: texture_2d<f32>;
@group(0) @binding(1) var<storage, read> dirs: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> out: array<f32>;
@group(0) @binding(3) var<uniform> size: vec4<f32>;
@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let c = dent_coord(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(0.0, 0.0, 1.0), size.xy, dirs[id.x].xyz);
    out[id.x] = dent_displacement(state, size.xy, c).x;
}
";
    let RenderResources(device, queue, ..) =
        bevy::tasks::block_on(bevy::render::renderer::initialize_renderer(Backends::VULKAN, None, &WgpuSettings::default()));
    let queue: &RenderQueue = &queue;
    let map = [64u32, 32];
    // A rough dent (values as half floats hold them: whole metres), each pole's row its mean.
    let dent = |col: u32, row: u32| (((col * 37 + row * 91) % 211) as f32 - 105.0) * 3.0;
    let poles = [-12.0f32, 33.0];
    let mut texels = Vec::new();
    for row in 0..=map[1] {
        for col in 0..map[0] {
            let v = if row == map[1] { if col < 2 { poles[col as usize] } else { 0.0 } } else { dent(col, row) };
            texels.extend_from_slice(&[v, 0.0, 0.0, 0.0]);
        }
    }
    let texture = device.create_texture_with_data(
        queue,
        &TextureDescriptor {
            label: Some("walk_test_state"),
            size: Extent3d { width: map[0], height: map[1] + 1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: TextureFormat::Rgba32Float,
            usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            view_formats: &[],
        },
        TextureDataOrder::LayerMajor,
        bytemuck::cast_slice(&texels),
    );
    let points = [[10.3, 12.7], [0.2, 16.0], [63.8, 3.5], [31.0, 0.4], [5.5, 31.6], [40.0, 0.0], [17.9, 32.0], [62.5, 29.25]];
    let dirs: Vec<DVec3> = points.iter().map(|&c| at_texel(map, c)).collect();
    let dir_data: Vec<f32> = dirs.iter().flat_map(|d| [d.x as f32, d.y as f32, d.z as f32, 0.0]).collect();
    let make = |label: &'static str, contents: &[u8], usage: BufferUsages| device.create_buffer_with_data(&BufferInitDescriptor { label: Some(label), contents, usage });
    let dir_buf = make("walk_test_dirs", bytemuck::cast_slice(&dir_data), BufferUsages::STORAGE);
    let size_buf = make("walk_test_size", bytemuck::cast_slice(&[map[0] as f32, map[1] as f32, 0.0, 0.0]), BufferUsages::UNIFORM);
    let out_bytes = (points.len() * 4) as u64;
    let out = device.create_buffer(&BufferDescriptor { label: Some("walk_test_out"), size: out_bytes, usage: BufferUsages::STORAGE | BufferUsages::COPY_SRC, mapped_at_creation: false });
    let read = device.create_buffer(&BufferDescriptor { label: Some("walk_test_read"), size: out_bytes, usage: BufferUsages::MAP_READ | BufferUsages::COPY_DST, mapped_at_creation: false });
    let source = compose(&|f: &str| Ok(if f == "test.wesl" { KERNEL.to_string() } else { crate::shader_text::shader(&format!("usim/surface/{f}")) }), "test.wesl").unwrap();
    let module = device.wgpu_device().create_shader_module(ShaderModuleDescriptor { label: Some("walk_test"), source: ShaderSource::Wgsl(source.into()) });
    let e = |binding: u32, ty: BindingType| BindGroupLayoutEntry { binding, visibility: ShaderStages::COMPUTE, ty, count: None };
    let layout = device.create_bind_group_layout(
        "walk_test",
        &[
            e(0, BindingType::Texture { sample_type: TextureSampleType::Float { filterable: false }, view_dimension: TextureViewDimension::D2, multisampled: false }),
            e(1, BindingType::Buffer { ty: BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None }),
            e(2, BindingType::Buffer { ty: BufferBindingType::Storage { read_only: false }, has_dynamic_offset: false, min_binding_size: None }),
            e(3, BindingType::Buffer { ty: BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None }),
        ],
    );
    let pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor { label: Some("walk_test"), bind_group_layouts: &[Some(&layout)], immediate_size: 0 });
    let pipeline = device.create_compute_pipeline(&RawComputePipelineDescriptor {
        label: Some("walk_test"),
        layout: Some(&pipeline_layout),
        module: &module,
        entry_point: Some("main"),
        compilation_options: PipelineCompilationOptions::default(),
        cache: None,
    });
    let view = texture.create_view(&TextureViewDescriptor::default());
    let group = device.create_bind_group(
        "walk_test",
        &layout,
        &[
            BindGroupEntry { binding: 0, resource: BindingResource::TextureView(&view) },
            BindGroupEntry { binding: 1, resource: dir_buf.as_entire_binding() },
            BindGroupEntry { binding: 2, resource: out.as_entire_binding() },
            BindGroupEntry { binding: 3, resource: size_buf.as_entire_binding() },
        ],
    );
    let mut encoder = device.create_command_encoder(&CommandEncoderDescriptor { label: Some("walk_test") });
    {
        let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor { label: Some("walk_test"), timestamp_writes: None });
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &*group, &[]);
        pass.dispatch_workgroups(points.len() as u32, 1, 1);
    }
    encoder.copy_buffer_to_buffer(&out, 0, &read, 0, out_bytes);
    queue.submit([encoder.finish()]);
    read.slice(..).map_async(MapMode::Read, |_| {});
    let _ = device.poll(PollType::wait_indefinitely());
    let gpu: Vec<f32> = read.slice(..).get_mapped_range().map(|v| bytemuck::cast_slice::<u8, f32>(&v).to_vec()).unwrap_or_default();
    // The same map as the CPU copy holds it (its window the whole tile).
    let window = Window::round([0, 16], map);
    let bytes = bytes_of(map, window, &|col, row| (dent(col, row), 0.0, 0.0), poles);
    let f = DentField::decode(&bytes, map, window).unwrap();
    assert_eq!(gpu.len(), points.len());
    for ((c, d), g) in points.iter().zip(&dirs).zip(&gpu) {
        let cpu = f.dent_at(*d).unwrap();
        println!("texel {c:?}: GPU {g:.5} m, CPU {cpu:.5} m");
        assert!((cpu - g).abs() < 2e-3 * (1.0 + g.abs()), "texel {c:?}: GPU {g} CPU {cpu}");
    }
}
