//! r7/G: a probe node that brings its own GPU device: wgpu, the version goofi's graphics engine
//! uses, with the system's own backend (Vulkan on Linux, DX12 on Windows, Metal on macOS). It
//! asks for an adapter (the system's default first, then the software fallback: lavapipe on
//! Linux, WARP on Windows), makes a device and runs work on it. The first input value picks a
//! test. A failure answers its error as a panic message, so both forms (today's library and
//! objects linked in memory) compare word for word.
//!   0: one compute shader over 1024 floats (`x * 2 + index`), read back:
//!      [checksum, wrong elements, backend, device type, fallback]
//!   1: one triangle into a 64x64 offscreen texture, two pixels read back:
//!      [centre r, g, b, a, corner r, g, b, a, backend]
//!   2: the speed row: input[1] dispatches of test 0 on one device, each with its upload, its
//!      copy, its map and its wait: [device ms, pipeline ms, us for each dispatch, checksum]
//!   3: test 0, and while its device lives, where the process mapped the GPU stack from (Linux, `/proc/self/maps`):
//!      [checksum, Vulkan loader files of the system, other loader files, driver files of the
//!      system, other driver files]; elsewhere [checksum]
//!   4: the dependency opens the library `OBJGPU_LIB` names (a name or a path) and looks up the
//!      driver API's entry (`vkGetInstanceProcAddr`, `D3D12CreateDevice`,
//!      `MTLCreateSystemDefaultDevice`): [1.0], or the loader's error
//!   5: input[1] command buffers recorded and finished, never submitted, in 10 batches: the
//!      node's own wgpu code with few driver calls: [us for each, the fastest batch; the median batch]
//!   backend: 1 Vulkan, 2 Metal, 3 DX12, 4 GL, 9 other; device type: 0 other, 1 integrated,
//!   2 discrete, 3 virtual, 4 CPU; fallback: 1 when only the software adapter answered.
use probe_sdk::Node;
use std::time::Instant;

#[derive(Default)]
pub struct Gpu;

impl Node for Gpu {
    fn process(&mut self, input: &[f32]) -> Vec<f32> {
        let test = input.first().copied().unwrap_or(0.0) as u32;
        let answer = match test {
            0 => compute(),
            1 => triangle(),
            2 => speed(input.get(1).copied().unwrap_or(100.0) as u32),
            3 => compute_then(mapped).map(|c| [&c[..1], &c[5..]].concat()),
            4 => std::env::var("OBJGPU_LIB").map_err(|e| format!("OBJGPU_LIB: {e}")).and_then(|l| gpudep::probe(&l, ENTRY)).map(|v| vec![v]),
            5 => encode(input.get(1).copied().unwrap_or(100.0) as u32),
            _ => Err(format!("no test {test}")),
        };
        answer.unwrap_or_else(|e| panic!("{e}"))
    }
}

const N: usize = 1024;

#[cfg(target_os = "linux")]
const ENTRY: &str = "vkGetInstanceProcAddr";
#[cfg(windows)]
const ENTRY: &str = "D3D12CreateDevice";
#[cfg(target_os = "macos")]
const ENTRY: &str = "MTLCreateSystemDefaultDevice";

/// The distinct files of the process's mappings whose name holds `libvulkan`: the loader
/// (`libvulkan.so.1`) and the drivers (`libvulkan_<name>.so`), each counted as of the system
/// (`/usr/lib`, `/lib`) or not.
#[cfg(target_os = "linux")]
fn mapped() -> Vec<f32> {
    let maps = std::fs::read_to_string("/proc/self/maps").unwrap_or_default();
    let mut files: Vec<&str> = maps.lines().filter_map(|l| l.split_whitespace().nth(5)).filter(|f| f.contains("libvulkan")).collect();
    files.sort();
    files.dedup();
    let system = |f: &&str| f.starts_with("/usr/lib/") || f.starts_with("/lib/");
    let driver = |f: &&str| f.contains("libvulkan_");
    let count = |d: bool, s: bool| files.iter().filter(|f| driver(f) == d && system(f) == s).count() as f32;
    vec![count(false, true), count(false, false), count(true, true), count(true, false)]
}

#[cfg(not(target_os = "linux"))]
fn mapped() -> Vec<f32> {
    Vec::new()
}

const COMPUTE: &str = "
@group(0) @binding(0) var<storage, read> src: array<f32>;
@group(0) @binding(1) var<storage, read_write> dst: array<f32>;
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if (i < arrayLength(&dst)) {
        dst[i] = src[i] * 2.0 + f32(i);
    }
}
";

const TRIANGLE: &str = "
@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    var p = array<vec2<f32>, 3>(vec2<f32>(-0.5, -0.5), vec2<f32>(0.5, -0.5), vec2<f32>(0.0, 0.5));
    return vec4<f32>(p[i], 0.0, 1.0);
}
@fragment
fn fs() -> @location(0) vec4<f32> {
    return vec4<f32>(1.0, 0.2, 0.6, 1.0);
}
";

struct Gear {
    device: wgpu::Device,
    queue: wgpu::Queue,
    backend: f32,
    kind: f32,
    fallback: f32,
}

fn backend_number(b: wgpu::Backend) -> f32 {
    match b {
        wgpu::Backend::Vulkan => 1.0,
        wgpu::Backend::Metal => 2.0,
        wgpu::Backend::Dx12 => 3.0,
        wgpu::Backend::Gl => 4.0,
        _ => 9.0,
    }
}

fn kind_number(t: wgpu::DeviceType) -> f32 {
    match t {
        wgpu::DeviceType::Other => 0.0,
        wgpu::DeviceType::IntegratedGpu => 1.0,
        wgpu::DeviceType::DiscreteGpu => 2.0,
        wgpu::DeviceType::VirtualGpu => 3.0,
        wgpu::DeviceType::Cpu => 4.0,
    }
}

/// An instance with the primary backends, an adapter (the default, else the software fallback)
/// and a device with the default limits.
fn gear() -> Result<Gear, String> {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    desc.backends = wgpu::Backends::PRIMARY;
    let instance = wgpu::Instance::new(desc);
    let ask = |fallback: bool| {
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions { force_fallback_adapter: fallback, ..Default::default() }))
    };
    let (adapter, fallback) = match ask(false) {
        Ok(a) => (a, 0.0),
        Err(first) => (ask(true).map_err(|e| format!("wgpu: no adapter: {first}; the fallback adapter: {e}"))?, 1.0),
    };
    let info = adapter.get_info();
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor { label: Some("probe"), ..Default::default() })).map_err(|e| format!("wgpu: no device: {e}"))?;
    Ok(Gear { device, queue, backend: backend_number(info.backend), kind: kind_number(info.device_type), fallback })
}

fn wait(device: &wgpu::Device) -> Result<(), String> {
    device.poll(wgpu::PollType::wait_indefinitely()).map(|_| ()).map_err(|e| format!("wgpu poll: {e}"))
}

/// Map `buffer` for reading, wait, and copy its bytes out.
fn read_back(device: &wgpu::Device, buffer: &wgpu::Buffer) -> Result<Vec<u8>, String> {
    let slice = buffer.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    wait(device)?;
    rx.recv().map_err(|e| e.to_string())?.map_err(|e| format!("wgpu map: {e}"))?;
    let bytes = slice.get_mapped_range().map_err(|e| format!("wgpu map range: {e}"))?.to_vec();
    buffer.unmap();
    Ok(bytes)
}

struct Kernel {
    pipeline: wgpu::ComputePipeline,
    bind: wgpu::BindGroup,
    src: wgpu::Buffer,
    dst: wgpu::Buffer,
    staging: wgpu::Buffer,
}

fn kernel(g: &Gear) -> Kernel {
    let d = &g.device;
    let module = d.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("compute"), source: wgpu::ShaderSource::Wgsl(COMPUTE.into()) });
    let pipeline = d.create_compute_pipeline(&wgpu::ComputePipelineDescriptor { label: Some("compute"), layout: None, module: &module, entry_point: Some("main"), compilation_options: Default::default(), cache: None });
    let size = (N * 4) as u64;
    let buffer = |label, usage| d.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size, usage, mapped_at_creation: false });
    let src = buffer("src", wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST);
    let dst = buffer("dst", wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC);
    let staging = buffer("staging", wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST);
    let bind = d.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("compute"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: src.as_entire_binding() }, wgpu::BindGroupEntry { binding: 1, resource: dst.as_entire_binding() }],
    });
    Kernel { pipeline, bind, src, dst, staging }
}

/// One dispatch: upload, run, copy, read back: (checksum, wrong elements).
fn dispatch(g: &Gear, k: &Kernel, data: &[u8]) -> Result<(f32, f32), String> {
    g.queue.write_buffer(&k.src, 0, data);
    let mut enc = g.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("compute") });
    {
        let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("compute"), timestamp_writes: None });
        pass.set_pipeline(&k.pipeline);
        pass.set_bind_group(0, &k.bind, &[]);
        pass.dispatch_workgroups((N as u32).div_ceil(64), 1, 1);
    }
    enc.copy_buffer_to_buffer(&k.dst, 0, &k.staging, 0, (N * 4) as u64);
    g.queue.submit([enc.finish()]);
    let bytes = read_back(&g.device, &k.staging)?;
    let (mut sum, mut wrong) = (0f64, 0u32);
    for (i, c) in bytes.chunks_exact(4).enumerate() {
        let v = f32::from_le_bytes([c[0], c[1], c[2], c[3]]);
        sum += v as f64;
        wrong += (v != (i * 3) as f32) as u32;
    }
    Ok((sum as f32, wrong as f32))
}

fn input_bytes() -> Vec<u8> {
    (0..N).flat_map(|i| (i as f32).to_le_bytes()).collect()
}

fn compute() -> Result<Vec<f32>, String> {
    compute_then(Vec::new)
}

/// Test 0, and what `more` answers while the device still lives.
fn compute_then(more: fn() -> Vec<f32>) -> Result<Vec<f32>, String> {
    let g = gear()?;
    let k = kernel(&g);
    let (sum, wrong) = dispatch(&g, &k, &input_bytes())?;
    Ok([vec![sum, wrong, g.backend, g.kind, g.fallback], more()].concat())
}

fn triangle() -> Result<Vec<f32>, String> {
    let g = gear()?;
    let d = &g.device;
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let module = d.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("triangle"), source: wgpu::ShaderSource::Wgsl(TRIANGLE.into()) });
    let pipeline = d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("triangle"),
        layout: None,
        vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some("fs"), compilation_options: Default::default(), targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })] }),
        multiview_mask: None,
        cache: None,
    });
    let extent = wgpu::Extent3d { width: 64, height: 64, depth_or_array_layers: 1 };
    let texture = d.create_texture(&wgpu::TextureDescriptor {
        label: Some("target"),
        size: extent,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = texture.create_view(&Default::default());
    let staging = d.create_buffer(&wgpu::BufferDescriptor { label: Some("pixels"), size: 256 * 64, usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
    let mut enc = d.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("triangle") });
    {
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("triangle"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &view, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store } })],
            ..Default::default()
        });
        pass.set_pipeline(&pipeline);
        pass.draw(0..3, 0..1);
    }
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo { texture: &texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
        wgpu::TexelCopyBufferInfo { buffer: &staging, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(256), rows_per_image: Some(64) } },
        extent,
    );
    g.queue.submit([enc.finish()]);
    let px = read_back(d, &staging)?;
    let at = |x: usize, y: usize| px[y * 256 + x * 4..y * 256 + x * 4 + 4].iter().map(|b| *b as f32).collect::<Vec<_>>();
    let mut out = at(32, 32);
    out.extend(at(0, 0));
    out.push(g.backend);
    Ok(out)
}

fn speed(rounds: u32) -> Result<Vec<f32>, String> {
    let t0 = Instant::now();
    let g = gear()?;
    let t1 = Instant::now();
    let k = kernel(&g);
    let data = input_bytes();
    // The first dispatch finishes the pipeline on drivers that compile late: it counts as setup.
    let (mut sum, _) = dispatch(&g, &k, &data)?;
    let t2 = Instant::now();
    for _ in 0..rounds {
        sum = dispatch(&g, &k, &data)?.0;
    }
    let t3 = Instant::now();
    let ms = |a: Instant, b: Instant| (b - a).as_secs_f64() as f32 * 1e3;
    Ok(vec![ms(t0, t1), ms(t1, t2), (t3 - t2).as_secs_f64() as f32 * 1e6 / rounds.max(1) as f32, sum])
}

fn encode(rounds: u32) -> Result<Vec<f32>, String> {
    let g = gear()?;
    let k = kernel(&g);
    let batch = (rounds / 10).max(1);
    let mut each: Vec<f32> = (0..10).map(|_| encode_batch(&g, &k, batch)).collect();
    each.sort_by(f32::total_cmp);
    Ok(vec![each[0], each[5]])
}

/// `rounds` command buffers recorded and finished: us for each.
fn encode_batch(g: &Gear, k: &Kernel, rounds: u32) -> f32 {
    let start = Instant::now();
    for _ in 0..rounds {
        let mut enc = g.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: None, timestamp_writes: None });
            pass.set_pipeline(&k.pipeline);
            pass.set_bind_group(0, &k.bind, &[]);
            pass.dispatch_workgroups((N as u32).div_ceil(64), 1, 1);
        }
        enc.copy_buffer_to_buffer(&k.dst, 0, &k.staging, 0, (N * 4) as u64);
        drop(std::hint::black_box(enc.finish()));
    }
    start.elapsed().as_secs_f64() as f32 * 1e6 / rounds.max(1) as f32
}
