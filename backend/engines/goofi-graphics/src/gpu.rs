//! One device for the whole engine: the adapter that answered, the sampler and the bind group
//! layouts every pipeline shares, and the 1x1 transparent texture an unwired input samples.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use goofi_core::texture::PixelFormat;
use goofi_supervisor::sync::Mutex;

use crate::resources::Target;

/// Every texture in the engine.
pub const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// What a reader takes off a stage, and the format the GPU converts into for it — so no texel is
/// ever converted on the CPU. A screen takes 8-bit in the byte order it reads, the recorder the
/// 8-bit RGBA texels, and a tap whichever width its viewers DRAW: f32 where
/// anything reads the numbers, 8-bit where every one of them draws pixels. The two taps are
/// separate readers because they are separate formats, and at most one of them is ever wanted.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Want {
    Screen,
    Tap,
    TapU8,
    Record,
}

impl Want {
    pub const ALL: [Want; 4] = [Want::Screen, Want::Tap, Want::TapU8, Want::Record];

    pub const fn format(self) -> wgpu::TextureFormat {
        match self {
            #[cfg(not(target_os = "macos"))]
            Want::Screen => wgpu::TextureFormat::Bgra8Unorm,
            #[cfg(target_os = "macos")]
            Want::Screen => wgpu::TextureFormat::Rgba8Unorm,
            Want::Tap => wgpu::TextureFormat::Rgba32Float,
            Want::TapU8 => wgpu::TextureFormat::Rgba8Unorm,
            Want::Record => wgpu::TextureFormat::Rgba8Unorm,
        }
    }

    /// The same as a frame holds it. A screen's bytes are in the order it reads, which its window
    /// alone knows of.
    pub fn pixels(self) -> PixelFormat {
        match self {
            Want::Tap => PixelFormat::Rgba32Float,
            Want::Screen | Want::TapU8 | Want::Record => PixelFormat::Rgba8,
        }
    }
}

/// The pass that converts a stage's output into what one reader takes, and shrinks it to that
/// reader's size on the way. It LOADS rather than samples, so a 1:1 pass is exact and a
/// reduction is the BOX AVERAGE of the source texels under each output texel — the answer the
/// CPU area kernel it replaces would give. `TAP_MAX` bounds the taps per axis: past that the
/// samples spread evenly across the box instead of covering it.
const BLIT: &str = "\
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var<uniform> out_size: vec2f;

fn boxed(at: vec2f) -> vec4f {
    let src_size = vec2f(textureDimensions(src));
    let scale = src_size / out_size;
    let lo = (at - vec2f(0.5)) * scale;
    let span = max(scale, vec2f(1.0));
    let taps = min(vec2u(ceil(span)), vec2u(TAP_MAX_LIT, TAP_MAX_LIT));
    let step = span / vec2f(taps);
    var sum = vec4f(0.0);
    let last = vec2i(src_size) - vec2i(1);
    for (var y = 0u; y < taps.y; y++) {
        for (var x = 0u; x < taps.x; x++) {
            let p = lo + (vec2f(f32(x), f32(y)) + vec2f(0.5)) * step;
            sum = sum + textureLoad(src, clamp(vec2i(p), vec2i(0), last), 0);
        }
    }
    return sum / f32(taps.x * taps.y);
}

@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let x = f32(i32(i & 1u) * 4 - 1);
    let y = f32(i32(i & 2u) * 2 - 1);
    return vec4f(x, y, 0.0, 1.0);
}
@fragment fn tap(@builtin(position) at: vec4f) -> @location(0) vec4f {
    return boxed(at.xy);
}
// An 8-bit tap: the [0,1] window, which is the range a viewer clamps a colour to anyway, mapped
// by the target's own unorm conversion. `meta.reduced.depth` carries that window to the viewer.
@fragment fn tap8(@builtin(position) at: vec4f) -> @location(0) vec4f {
    return clamp(boxed(at.xy), vec4f(0.0), vec4f(1.0));
}
@fragment fn screen(@builtin(position) at: vec4f) -> @location(0) vec4f {
    // A screen is OPAQUE, and a shader's alpha is composited over black here: two platforms of
    // three would drop the fourth byte and the third would let the desktop show through it.
    let c = boxed(at.xy);
    return vec4f(c.rgb * clamp(c.a, 0.0, 1.0), 1.0);
}

// A frame as it was sent: its channels, a row's length in values, whether a value is a byte, the
// scale its colors are over, then the values. One that is not finite, told by its bits because a
// device may take it for any number, is 0.
@group(0) @binding(2) var<storage, read> sent: array<u32>;

fn value(at: u32) -> f32 {
    if sent[2] == 1u {
        return unpack4x8unorm(sent[4u + at / 4u])[at % 4u];
    }
    let bits = sent[4u + at];
    return bitcast<f32>(select(bits, 0u, (bits & 0x7f800000u) == 0x7f800000u));
}
@fragment fn spread(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let channels = sent[0];
    let first = u32(at.y) * sent[1] + u32(at.x) * channels;
    var c = vec4f(vec3f(value(first)), 1.0);
    if channels > 2u {
        c.g = value(first + 1u);
        c.b = value(first + 2u);
    }
    if channels == 2u || channels == 4u {
        c.a = value(first + channels - 1u);
    }
    return vec4f(c.rgb / bitcast<f32>(sent[3]), c.a);
}
";

/// The most taps one output texel averages per axis.
const TAP_MAX: u32 = 16;

pub struct Gpu {
    pub adapter_name: String,
    pub backend: String,
    /// The device as CUDA names it, where a buffer's memory can go to a node's child.
    pub shares: Option<[u8; 16]>,
    pub sampler: wgpu::Sampler,
    /// What an unwired texture input reads: present, transparent, never an error.
    pub blank: wgpu::TextureView,
    /// One conversion pipeline per [`Want`], indexed by it.
    pub blits: [wgpu::RenderPipeline; 4],
    /// The pass that draws an 8-bit picture into a stage's output, in the engine's own format.
    pub widen: wgpu::RenderPipeline,
    /// The pass that draws a frame another engine sent, in the engine's own format.
    pub spread: wgpu::RenderPipeline,
    spread_group: wgpu::BindGroupLayout,
    /// The `screen` pass per surface format a window turned out to want, made at its first frame.
    screens: Mutex<HashMap<wgpu::TextureFormat, Arc<wgpu::RenderPipeline>>>,
    blit_module: wgpu::ShaderModule,
    blit_layout: wgpu::PipelineLayout,
    blit_group: wgpu::BindGroupLayout,
    group0: [wgpu::BindGroupLayout; 2],
    textures: Mutex<HashMap<usize, Arc<wgpu::BindGroupLayout>>>,
    layouts: Mutex<HashMap<(bool, usize, usize), Arc<wgpu::PipelineLayout>>>,
    pub queue: wgpu::Queue,
    /// Kept for the surfaces a window is presented through: a surface is made on the instance
    /// and configured against the adapter.
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    /// The device's entry in the resource index; before the device, so it leaves first.
    _lease: goofi_supervisor::scope::Lease,
    /// LAST, here and in every struct that holds one: fields drop in declaration order, and a
    /// resource outliving its device is a driver crash rather than an error.
    pub device: wgpu::Device,
}

/// The ONE device this process renders on, opened at the first ask. Nothing destroys it.
pub fn shared() -> Result<Arc<Gpu>, String> {
    static ONE: OnceLock<Result<Arc<Gpu>, String>> = OnceLock::new();
    ONE.get_or_init(|| Gpu::open().map(Arc::new)).clone()
}

impl Gpu {
    fn open() -> Result<Gpu, String> {
        // No display handle: a window gives its own when its surface is made, and asking for one
        // here would refuse the device on a headless machine — a server, a CI runner — that has
        // a GPU regardless.
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = wgpu::Backends::PRIMARY;
        // `with_env` LAST, so `WGPU_BACKEND` overrides rather than is overridden — Windows is the
        // platform with two backends, and a broken ICD on one is a driver away from either.
        let instance = wgpu::Instance::new(desc.with_env());
        let ask = |fallback| {
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                force_fallback_adapter: fallback,
                compatible_surface: None,
                ..Default::default()
            }))
        };
        // The software adapter is a slow answer, never no answer — and on Windows it is WARP.
        let adapter = ask(false)
            .or_else(|refused| ask(true).map_err(|_| refused))
            .map_err(|e| format!("no GPU adapter answered: {e}"))?;
        let info = adapter.get_info();
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("goofi-graphics"),
            // What a pass is timed with, where the adapter has it: a node's share of the frame.
            required_features: adapter.features() & wgpu::Features::TIMESTAMP_QUERY,
            // A frame is one buffer, so its size is what the adapter can hold.
            required_limits: wgpu::Limits {
                max_buffer_size: adapter.limits().max_buffer_size,
                max_storage_buffer_binding_size: adapter.limits().max_storage_buffer_binding_size,
                ..wgpu::Limits::default()
            },
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
            memory_hints: wgpu::MemoryHints::default(),
            trace: wgpu::Trace::Off,
        }))
        .map_err(|e| format!("`{}` refused a device: {e}", info.name))?;
        device.on_uncaptured_error(Arc::new(|e| goofi_supervisor::log::record(goofi_supervisor::log::Source::component("graphics"), goofi_supervisor::log::Level::Error, None, format!("graphics: {e}"))));

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("goofi-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        // Never written: the device zeroes a texture before its first read.
        let blank = Target::new(&device, "blank", (1, 1), FORMAT, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST).view;

        let uniform = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let sampler_entry = wgpu::BindGroupLayoutEntry {
            binding: 2,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        };
        let layout = |entries: &[wgpu::BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries })
        };
        // The params are a read-only STORAGE buffer: a list is an array of scalars, which a
        // uniform cannot hold without a 16-byte stride.
        let storage = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let group0 = [
            layout(&[uniform(0), uniform(1), sampler_entry, uniform(4)]),
            layout(&[uniform(0), uniform(1), sampler_entry, storage(3), uniform(4)]),
        ];
        let blit_group = layout(&[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    // `textureLoad` never filters, so this accepts every float format the engine has.
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            uniform(1),
        ]);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("blit"),
            source: wgpu::ShaderSource::Wgsl(BLIT.replace("TAP_MAX_LIT", &format!("{TAP_MAX}u")).into()),
        });
        let one_group = |group| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("blit"), bind_group_layouts: &[Some(group)], immediate_size: 0 })
        };
        let blit_layout = one_group(&blit_group);
        let spread_group = layout(&[storage(2)]);
        let blit = |entry: &str, format| pipeline(&device, Some("blit"), &module, &blit_layout, entry, &[format]);
        let blits = [
            blit("screen", Want::Screen.format()),
            blit("tap", Want::Tap.format()),
            blit("tap8", Want::TapU8.format()),
            blit("tap8", Want::Record.format()),
        ];
        let widen = blit("tap", FORMAT);
        let spread = pipeline(&device, Some("spread"), &module, &one_group(&spread_group), "spread", &[FORMAT]);
        let shares = crate::share::device_uuid(&device);
        Ok(Gpu {
            _lease: goofi_supervisor::scope::lease(
                goofi_supervisor::scope::Kind::Device,
                format!("gpu {} ({})", info.name, info.backend),
            ),
            device,
            queue,
            instance,
            adapter,
            adapter_name: info.name.clone(),
            backend: info.backend.to_string(),
            shares,
            sampler,
            blank,
            blits,
            widen,
            spread,
            spread_group,
            screens: Mutex::new(HashMap::new()),
            blit_module: module,
            blit_layout,
            blit_group,
            group0,
            textures: Mutex::new(HashMap::new()),
            layouts: Mutex::new(HashMap::new()),
        })
    }

    /// A surface onto a window, from the handles its screen answered. Made where the handles
    /// are valid — the window thread — and used from the render thread.
    pub fn surface(&self, handles: goofi_window::Handles) -> Result<wgpu::Surface<'static>, String> {
        let target = wgpu::SurfaceTargetUnsafe::RawHandle {
            raw_display_handle: Some(handles.display),
            raw_window_handle: handles.window,
        };
        // SAFETY: the handles are the window's own, and the surface drops before the window does
        // or the window's loss is answered as `Lost` at the next acquire.
        unsafe { self.instance.create_surface_unsafe(target) }.map_err(|e| e.to_string())
    }

    /// The `screen` pass into a surface of `format`: linear colour composited over black.
    pub fn screen_blit(&self, format: wgpu::TextureFormat) -> Arc<wgpu::RenderPipeline> {
        self.screens
            .lock()
            .entry(format)
            .or_insert_with(|| Arc::new(pipeline(&self.device, Some("screen"), &self.blit_module, &self.blit_layout, "screen", &[format])))
            .clone()
    }

    /// One conversion pass, encoded: `src` into `into` through `with`, at the size `out_size`
    /// holds — which the caller owns, because the pass reads it on the device.
    pub fn blit(&self, encoder: &mut wgpu::CommandEncoder, with: &wgpu::RenderPipeline, src: &wgpu::TextureView,
                into: &wgpu::TextureView, out_size: &wgpu::Buffer) {
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.blit_group,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(src) },
                wgpu::BindGroupEntry { binding: 1, resource: out_size.as_entire_binding() },
            ],
        });
        self.draw(encoder, with, &group, into);
    }

    /// One full-screen pass of one group, encoded.
    pub fn draw(&self, encoder: &mut wgpu::CommandEncoder, with: &wgpu::RenderPipeline, group: &wgpu::BindGroup, into: &wgpu::TextureView) {
        let mut pass = clear_pass(encoder, std::slice::from_ref(into), None);
        pass.set_pipeline(with);
        pass.set_bind_group(0, group, &[]);
        pass.draw(0..3, 0..1);
    }

    /// What the `spread` pass reads a sent frame through.
    pub fn spread_group(&self, sent: &wgpu::Buffer) -> wgpu::BindGroup {
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.spread_group,
            entries: &[wgpu::BindGroupEntry { binding: 2, resource: sent.as_entire_binding() }],
        })
    }

    pub fn buffer(&self, label: &str, size: u64, usage: wgpu::BufferUsages) -> wgpu::Buffer {
        self.device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size, usage, mapped_at_creation: false })
    }

    /// The `vec2f` uniform a pass reads its destination size from, holding `size`.
    pub fn size_uniform(&self, label: &str, size: (u32, u32)) -> wgpu::Buffer {
        let buffer = self.buffer(label, 8, wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST);
        self.queue.write_buffer(&buffer, 0, &size_bytes(size));
        buffer
    }

    /// Group 0 is the frame's own: time, the frame count, resolution, the sampler, and the params
    /// when there are any.
    pub fn group0(&self, params: bool) -> &wgpu::BindGroupLayout {
        &self.group0[usize::from(params)]
    }

    /// A group of sampled textures, one layout per count: group 1 is a stage's inputs and group 2
    /// its state buffers. Zero is an empty group, so every stage binds all three.
    pub fn textures(&self, count: usize) -> Arc<wgpu::BindGroupLayout> {
        self.textures
            .lock()
            .entry(count)
            .or_insert_with(|| {
                let entries: Vec<wgpu::BindGroupLayoutEntry> = (0..count as u32)
                    .map(|binding| wgpu::BindGroupLayoutEntry {
                        binding,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    })
                    .collect();
                Arc::new(self.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: None,
                    entries: &entries,
                }))
            })
            .clone()
    }

    /// One group of sampled textures, bound through `layout`: a stage's inputs, or the state its
    /// last tick left. The layout is the stage's own, so this touches no cache.
    pub fn bind_textures(&self, layout: &wgpu::BindGroupLayout, views: &[wgpu::TextureView]) -> wgpu::BindGroup {
        let entries: Vec<wgpu::BindGroupEntry> = views
            .iter()
            .enumerate()
            .map(|(i, v)| wgpu::BindGroupEntry { binding: i as u32, resource: wgpu::BindingResource::TextureView(v) })
            .collect();
        self.device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout, entries: &entries })
    }

    pub fn layout(&self, params: bool, inputs: usize, state: usize) -> Arc<wgpu::PipelineLayout> {
        if let Some(held) = self.layouts.lock().get(&(params, inputs, state)) {
            return held.clone();
        }
        let (group1, group2) = (self.textures(inputs), self.textures(state));
        let made = Arc::new(self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(self.group0(params)), Some(&group1), Some(&group2)],
            immediate_size: 0,
        }));
        self.layouts.lock().insert((params, inputs, state), made.clone());
        made
    }
}

/// A full-screen pass's pipeline: `vs`, then `fs` into one unblended target per format.
pub fn pipeline(
    device: &wgpu::Device,
    label: Option<&str>,
    module: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    fs: &str,
    formats: &[wgpu::TextureFormat],
) -> wgpu::RenderPipeline {
    let targets: Vec<Option<wgpu::ColorTargetState>> = formats
        .iter()
        .map(|&format| Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL }))
        .collect();
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label,
        layout: Some(layout),
        vertex: wgpu::VertexState { module, entry_point: Some("vs"), buffers: &[], compilation_options: Default::default() },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState { module, entry_point: Some(fs), targets: &targets, compilation_options: Default::default() }),
        multiview_mask: None,
        cache: None,
    })
}

/// A pass that clears each view to transparent and stores what it draws. `timed` is the query
/// set its begin and end timestamps go to, and the index of the first.
pub fn clear_pass<'e>(encoder: &'e mut wgpu::CommandEncoder, views: &[wgpu::TextureView], timed: Option<(&wgpu::QuerySet, u32)>) -> wgpu::RenderPass<'e> {
    let ops = wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store };
    let attachments: Vec<Option<wgpu::RenderPassColorAttachment>> = views
        .iter()
        .map(|view| Some(wgpu::RenderPassColorAttachment { view, resolve_target: None, depth_slice: None, ops }))
        .collect();
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: None,
        color_attachments: &attachments,
        depth_stencil_attachment: None,
        timestamp_writes: timed.map(|(query_set, at)| wgpu::RenderPassTimestampWrites {
            query_set,
            beginning_of_pass_write_index: Some(at),
            end_of_pass_write_index: Some(at + 1),
        }),
        occlusion_query_set: None,
        multiview_mask: None,
    })
}

/// A size as the `vec2f` a pass reads it as.
pub fn size_bytes((w, h): (u32, u32)) -> Vec<u8> {
    [(w as f32).to_le_bytes(), (h as f32).to_le_bytes()].concat()
}

/// What one texel of `format` takes. Every format the engine uses is an uncompressed colour one.
pub fn texel_bytes(format: wgpu::TextureFormat) -> u32 {
    format.block_copy_size(None).expect("an uncompressed colour format")
}

/// A `copy_texture_to_buffer` row pitch: the GPU pads every row to 256 bytes.
pub fn padded_row(width: u32, texel: u32) -> u32 {
    (width * texel).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT
}
