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
    // Rows 28 to 91 reach 50.6° south, where a column is 0.634 of a row: 64 rows of ground are 101 columns.
    assert_eq!(w, Window { origin: [216, 28], size: [101, 64] });
    assert_eq!(w.spans(map), vec![(216, 0, 40), (0, 40, 61)]);
    assert!(w.holds([10, 60], map));
    assert!(w.holds([241, 44], map) && w.holds([35, 60], map), "25 columns (16 rows of ground) in from either edge, across the wrap");
    assert!(!w.holds([239, 60], map) && !w.holds([36, 60], map));
    // On the equator of a wide tile a window is square.
    assert_eq!(Window::round([1000, 512], [2048, 1024]).size, [65, 64]);
    // At a pole the window stops at the tile's edge, holds everything up to it, and goes the whole way round.
    let s = Window::round([100, 2], map);
    assert_eq!(s, Window { origin: [228, 0], size: [256, 64] });
    assert!(s.holds([100, 0], map) && s.holds([100, 47], map) && !s.holds([100, 48], map));
    let n = Window::round([100, 127], map);
    assert_eq!(n.origin[1] + n.size[1], 128);
    assert_eq!(n.size[0], 256);
    assert!(n.holds([100, 127], map) && n.holds([3, 127], map));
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
fn only_molten_pixels_in_the_camera_window_request_impact_vents() {
    let map = [256, 128];
    let window = Window::round([125, 64], map);
    let layout = Layout::of(window);
    let mut bytes = bytes_of(map, window, &|_, _| (0.0, 1.0, 300.0), [0.0; 2]);
    let pixel = layout.look_at as usize + layout.look_pitch as usize + 5 * LOOK_TEXEL as usize;
    bytes[pixel..pixel + 4].copy_from_slice(&[255, 255, 255, 0]);
    let active = |b: &[u8]| DentField::decode(b, map, window).unwrap().molten_nearby();
    assert!(!active(&bytes));
    bytes[pixel + 3] = 180;
    assert!(active(&bytes));
    bytes[pixel + 3] = 0;
    assert!(!active(&bytes));
}

#[test]
fn at_a_pole_every_direction_reads_its_mean() {
    // Earth's largest tile. The dent grows 10 m a row, and the far half of the turn is 500 m higher: next to a pole the
    // filter's row past it is row 1 (or h - 1) half a turn round, which only a window the whole way round holds.
    let map = [2048, 1024];
    let far = |col: u32| if col >= 1024 { 500.0 } else { 0.0 };
    let south = Window::round([10, 0], map);
    let bytes = bytes_of(map, south, &|col, row| (10.0 * row as f32 + far(col), 0.0, 0.0), [-40.0, 25.0]);
    let s = DentField::decode(&bytes, map, south).unwrap();
    let north = Window::round([10, 1023], map);
    let bytes = bytes_of(map, north, &|col, row| (10.0 * (row as f32 - 1000.0) + far(col), 0.0, 0.0), [-40.0, 25.0]);
    let n = DentField::decode(&bytes, map, north).unwrap();
    for col in [0.0, 13.3, 1000.0, 2047.9] {
        assert!((s.dent_at(at_texel(map, [col, 0.0])).unwrap() + 40.0).abs() < 1e-3, "south {col}");
        assert!((n.dent_at(at_texel(map, [col, 1024.0])).unwrap() - 25.0).abs() < 1e-3, "north {col}");
    }
    // Half a texel from the pole at column 10: Catmull-Rom's weights at 0.5 over the rows -1 (row 1 at column 1034:
    // 510 m), 0 (the mean, -40), 1 (10), 2 (20); in the north 1022 (220), 1023 (230), the mean (25), 1023 at 1034 (730).
    let w = [-0.0625f32, 0.5625, 0.5625, -0.0625];
    let want_s = w[0] * 510.0 + w[1] * -40.0 + w[2] * 10.0 + w[3] * 20.0;
    let want_n = w[0] * 220.0 + w[1] * 230.0 + w[2] * 25.0 + w[3] * 730.0;
    let got_s = s.dent_at(at_texel(map, [10.0, 0.5])).expect("south: next to the pole the copy knows the dent");
    let got_n = n.dent_at(at_texel(map, [10.0, 1023.5])).expect("north: next to the pole the copy knows the dent");
    assert!((got_s - want_s).abs() < 1e-2 && (got_n - want_n).abs() < 1e-2, "{got_s} {want_s}; {got_n} {want_n}");
    // Anywhere round the pole, as far out as the window's rows go.
    assert!(s.dent_at(at_texel(map, [1500.3, 0.7])).is_some() && s.dent_at(at_texel(map, [700.0, 40.0])).is_some());
}

#[test]
fn a_copy_is_asked_for_only_when_something_changed() {
    let map = [256, 128];
    let mut s = WalkState::default();
    let (w, n) = s.order(false, [10, 60], map, 0).expect("the first copy");
    assert_eq!((w.origin, n), ([216, 28], 1));
    assert!(s.order(true, [10, 60], map, 1).is_none(), "one in flight");
    assert!(s.take(1, None) == false && s.copy.is_none(), "a failed map frees the way");
    let (_, n) = s.order(false, [10, 60], map, 2).expect("the fill seen while the first was in flight");
    assert!(!s.take(n + 5, None), "another copy's answer is dropped");
    let bytes = bytes_of(map, w, &|_, _| (1.0, 0.0, 0.0), [0.0, 0.0]);
    assert!(s.take(n, DentField::decode(&bytes, map, w)));
    assert!(s.copy.is_some());
    assert!(s.order(false, [12, 61], map, 3).is_none(), "nothing changed, the camera barely moved");
    assert!(s.order(false, [40, 61], map, 4).is_some(), "the camera near the window's edge");
    // A copy that never comes back is forgotten after a while.
    assert!(s.order(true, [40, 61], map, 4 + LOST_AFTER - 1).is_none());
    assert!(s.order(false, [40, 61], map, 4 + LOST_AFTER).is_some());
    assert_eq!((s.asked, s.received), (4, 1));
}

/// Near a pole the window is the whole way round (2048 texels on Earth's largest tile): while the tile changes it is
/// copied at most every `WIDE_EVERY` frames; the camera leaving it is still followed at once.
#[test]
fn a_wide_window_is_copied_at_most_every_few_frames() {
    let map = [2048, 1024];
    let mut s = WalkState::default();
    let (w, n) = s.order(true, [100, 3], map, 0).expect("the first copy");
    assert_eq!(w.size[0], 2048);
    let bytes = bytes_of(map, w, &|_, _| (0.0, 0.0, 0.0), [0.0, 0.0]);
    assert!(s.take(n, DentField::decode(&bytes, map, w)));
    assert!(s.order(true, [100, 3], map, 3).is_none(), "a fill 3 frames on: too soon");
    let (_, n) = s.order(false, [100, 3], map, WIDE_EVERY).expect("the fill seen, WIDE_EVERY frames on");
    assert!(s.take(n, None) == false);
    assert!(s.order(false, [100, 300], map, WIDE_EVERY + 1).is_some(), "the camera far off the window: at once");
}

/// The draw pass keeps the dent in the start's metres, so a merge that rescales the elevation range keeps the crater to
/// the drawn scale (the ground is drawn `scale()` times): `dent_of` takes the start's range, not the range now.
#[test]
fn the_dent_is_kept_in_the_starts_metres() {
    let s = crate::shader_text::shader("usim/surface/draw_maps.wesl");
    assert!(s.contains("return -(d.z * k.surface.w - s0.y);"));
    assert!(s.contains("s0 = vec4<f32>(d.x, d.z * k.surface.w, 0.0, t);"));
}

/// `dent.wesl`'s `dent_coord` and `dent_displacement` run on this machine's GPU over a `state` map of `map` texels (the
/// rows `texel(col, row)`, then the pole row: `poles`), turned by `turn` (SE's body frame to the tile's), at `dirs`.
fn gpu_dents(map: [u32; 2], texel: &dyn Fn(u32, u32) -> f32, poles: [f32; 2], turn: DMat3, dirs: &[DVec3]) -> Vec<f32> {
    use bevy::render::renderer::RenderQueue;
    use bevy::render::settings::{Backends, RenderResources, WgpuSettings};

    use super::super::kernels::compose;

    const KERNEL: &str = "import super::dent::{dent_coord, dent_displacement};
@group(0) @binding(0) var state: texture_2d<f32>;
@group(0) @binding(1) var<storage, read> dirs: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> out: array<f32>;
@group(0) @binding(3) var<uniform> k: array<vec4<f32>, 4>;
@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let c = dent_coord(k[1].xyz, k[2].xyz, k[3].xyz, k[0].xy, dirs[id.x].xyz);
    out[id.x] = dent_displacement(state, k[0].xy, c).x;
}
";
    let RenderResources(device, queue, ..) =
        bevy::tasks::block_on(bevy::render::renderer::initialize_renderer(Backends::VULKAN, None, &WgpuSettings::default()));
    let queue: &RenderQueue = &queue;
    let mut texels = Vec::new();
    for row in 0..=map[1] {
        for col in 0..map[0] {
            let v = if row == map[1] { if col < 2 { poles[col as usize] } else { 0.0 } } else { texel(col, row) };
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
    let dir_data: Vec<f32> = dirs.iter().flat_map(|d| [d.x as f32, d.y as f32, d.z as f32, 0.0]).collect();
    let row = |i: usize| turn.row(i).as_vec3().extend(0.0).to_array();
    let constants: Vec<f32> = [[map[0] as f32, map[1] as f32, 0.0, 0.0], row(0), row(1), row(2)].concat();
    let make = |label: &'static str, contents: &[u8], usage: BufferUsages| device.create_buffer_with_data(&BufferInitDescriptor { label: Some(label), contents, usage });
    let dir_buf = make("walk_test_dirs", bytemuck::cast_slice(&dir_data), BufferUsages::STORAGE);
    let constants_buf = make("walk_test_constants", bytemuck::cast_slice(&constants), BufferUsages::UNIFORM);
    let out_bytes = (dirs.len() * 4) as u64;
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
            BindGroupEntry { binding: 3, resource: constants_buf.as_entire_binding() },
        ],
    );
    let mut encoder = device.create_command_encoder(&CommandEncoderDescriptor { label: Some("walk_test") });
    {
        let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor { label: Some("walk_test"), timestamp_writes: None });
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &*group, &[]);
        pass.dispatch_workgroups(dirs.len() as u32, 1, 1);
    }
    encoder.copy_buffer_to_buffer(&out, 0, &read, 0, out_bytes);
    queue.submit([encoder.finish()]);
    read.slice(..).map_async(MapMode::Read, |_| {});
    let _ = device.poll(PollType::wait_indefinitely());
    read.slice(..).get_mapped_range().map(|v| bytemuck::cast_slice::<u8, f32>(&v).to_vec()).unwrap_or_default()
}

/// The CPU copy against the GPU at the texel coordinates `points`: the directions the turn takes there, each copy's
/// window round its point (as the camera there would have it). Returns the largest difference (m) two rows or more
/// from a pole, and within two rows of one.
fn twin_check(map: [u32; 2], texel: &dyn Fn(u32, u32) -> f32, poles: [f32; 2], turn: DMat3, points: &[[f64; 2]]) -> (f32, f32) {
    let dirs: Vec<DVec3> = points.iter().map(|&c| turn.transpose() * at_texel(map, c)).collect();
    let gpu = gpu_dents(map, texel, poles, turn, &dirs);
    assert_eq!(gpu.len(), points.len());
    let mut worst = (0.0f32, 0.0f32);
    for ((c, d), g) in points.iter().zip(&dirs).zip(&gpu) {
        let window = Window::round([c[0] as i32, c[1] as i32], map);
        let bytes = bytes_of(map, window, &|col, row| (texel(col, row), 0.0, 0.0), poles);
        let mut f = DentField::decode(&bytes, map, window).unwrap();
        f.turn = turn;
        let cpu = f.dent_at(*d).unwrap();
        println!("{map:?} texel {c:?}: GPU {g:.5} m, CPU {cpu:.5} m");
        let near_pole = c[1] < 2.0 || c[1] > f64::from(map[1]) - 2.0;
        let w = if near_pole { &mut worst.1 } else { &mut worst.0 };
        *w = w.max((cpu - g).abs());
    }
    worst
}

/// The CPU copy samples as the ground's shader does: `dent.wesl`'s own functions run on this machine's GPU, against
/// `DentField::dent_at` at the same directions (inside, across the wrap, beside and at the poles), on a small rough map
/// with the identity turn and on Earth's largest tile (2048 wide) under a turn that is not the identity, with a crater's
/// dent: within [`TWIN_M`] two rows or more from a pole, [`TWIN_POLE_M`] nearer. Needs a Vulkan GPU: ignored.
#[test]
#[ignore]
fn the_cpu_copy_samples_as_the_ground_shader_does() {
    // A rough dent (values as half floats hold them: whole metres; neighbours up to 600 m apart), each pole's mean.
    let rough = |col: u32, row: u32| (((col * 37 + row * 91) % 211) as f32 - 105.0) * 3.0;
    let small = [[10.3, 12.7], [0.2, 16.0], [63.8, 3.5], [31.0, 0.4], [5.5, 31.6], [40.0, 0.0], [17.9, 32.0], [62.5, 29.25]];
    let (away, polar) = twin_check([64, 32], &rough, [-12.0, 33.0], DMat3::IDENTITY, &small);
    assert!(away < TWIN_M && polar < TWIN_POLE_M, "64 x 32, rough: {away} m apart, {polar} m by a pole");
    // A 1,260 m deep crater 25 texels across (a 100 km rock's, as dug), its floor lumpy by up to 60 m, in half floats.
    let crater = |col: u32, row: u32| {
        let (dx, dy) = (col as f32 - 1300.0, row as f32 - 400.0);
        let r = (dx * dx + dy * dy).sqrt() / 25.0;
        let bowl = if r < 1.0 { -1260.0 * (1.0 - r * r) } else { 300.0 * (-(r - 1.0) * 3.0).exp() };
        let lump = ((col * 37 + row * 91) % 13) as f32 * 5.0;
        crate::capture::f16_to_f32(half_bits((bowl + lump).round()))
    };
    let turn = DMat3::from_axis_angle(DVec3::new(0.3, 0.8, 0.5).normalize(), 0.7);
    let wide = [[1300.2, 400.7], [1311.6, 390.3], [1324.9, 400.0], [1290.45, 423.8], [2047.6, 512.5], [0.3, 1.2], [700.0, 1023.6], [1500.0, 0.0]];
    let (away, polar) = twin_check([2048, 1024], &crater, [-7.0, 12.0], turn, &wide);
    assert!(away < TWIN_M && polar < TWIN_POLE_M, "2048 x 1024, a crater: {away} m apart, {polar} m by a pole");
}

/// How far apart the CPU copy and the ground's shader may be (m), two texel rows or more from a pole: the GPU finds the
/// texel coordinate with its own f32 `atan2` and `asin` (measured: 2.2 mm at most, on 600 m between neighbours).
const TWIN_M: f32 = 3e-3;
/// Within two rows of a pole (m): there a direction's longitude rests on its tiny x and z, which the GPU turns into the
/// tile's frame in f32 (measured on Earth's largest tile under a turn: 14 cm on a lumpy floor; the game's turn is the
/// identity, 2.2 mm).
const TWIN_POLE_M: f32 = 0.2;
