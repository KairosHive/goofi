//! GPU texture allocation, upload, state, and readback resources shared by every graphics stage.
use crate::gpu::{Gpu, Want, padded_row, texel_bytes};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{mpsc, Arc};
use goofi_core::texture::{Pixels, Shared, SharedTexel};
use goofi_core::{Data, Store, Value};
use goofi_supervisor::sync::Stack;
/// One texture the engine owns, with the size it was made for.
pub(crate) struct Target {
    pub(crate) texture: wgpu::Texture,
    pub(crate) view: wgpu::TextureView,
    pub(crate) size: (u32, u32),
}

impl Target {
    /// A texture the engine renders into and reads back from, with its view.
    pub(crate) fn new(device: &wgpu::Device, label: &str, size: (u32, u32), format: wgpu::TextureFormat, usage: wgpu::TextureUsages) -> Target {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        });
        Target { view: texture.create_view(&Default::default()), texture, size }
    }
}

/// A copy is on the device.
pub(crate) const PENDING: u8 = 0;
/// The map callback found the bytes there.
pub(crate) const READY: u8 = 1;
/// The map callback was refused: the buffer goes, and the stage wears the refusal.
pub(crate) const FAILED: u8 = 2;

/// How many copies a reader has on the device at once: two, so one is started while the last is
/// still there, and a device that falls behind owes no more than that.
const DEPTH: usize = 2;

/// The size the source was when a reader's frames were made, and theirs: a viewer that reduced a
/// frame must still know where a texel came from.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Shrunk {
    pub(crate) from: (u32, u32),
    pub(crate) to: (u32, u32),
}

/// A copy a tick encoded: the buffer it lands in, and the word [`land`] leaves once it has.
pub(crate) type Copied = (wgpu::Buffer, Arc<AtomicU8>);

/// Ask for the bytes of `copies`, which the device has now. The answer's end is what is told: it
/// closes when the device has answered for every one.
pub(crate) fn land(copies: Vec<Copied>) -> mpsc::Receiver<()> {
    let (waiting, answered) = mpsc::channel();
    for (buffer, ready) in copies {
        let waiting = waiting.clone();
        buffer.map_async(wgpu::MapMode::Read, .., move |r| {
            ready.store(if r.is_ok() { READY } else { FAILED }, Ordering::Release);
            drop(waiting);
        });
    }
    answered
}

/// A frame the device wrote, in the mapped buffer it wrote it to: the memory of the texture frame
/// that every reader of it shares, which copies nothing. The last of them unmaps the buffer and
/// gives it back to the ring; a ring remade meanwhile left a pile nobody drains, which goes with it.
struct Readback {
    /// None only while this is dropped.
    view: Option<wgpu::BufferView>,
    buffer: wgpu::Buffer,
    home: Arc<Stack<wgpu::Buffer>>,
}

impl goofi_core::Memory for Readback {
    fn bytes(&self) -> &[u8] {
        self.view.as_deref().unwrap_or_default()
    }
}

impl Drop for Readback {
    fn drop(&mut self) {
        self.view = None;
        self.buffer.unmap();
        self.home.push(self.buffer.clone());
    }
}

/// The frames one reader takes off a stage. A copy started in one tick is taken a tick or two
/// later, so the render thread never waits on the device. A reader may hold a frame for as long
/// as it likes: the next copy then lands in a buffer made for it.
pub(crate) struct Ring {
    want: Want,
    /// The source and target this ring was built for; a move in either remakes it.
    pub(crate) shrunk: Shrunk,
    /// The bytes of one frame.
    room: u64,
    /// What the pass converts into and the copy reads, and that size on the device.
    texture: Target,
    out_size: wgpu::Buffer,
    /// Buffers nothing of a reader's is in.
    free: Vec<wgpu::Buffer>,
    /// The copies on the device, oldest first, so frames leave in the order asked for: each with
    /// the patch seconds of the tick that DREW it, because it is taken a tick or two later.
    flight: VecDeque<(Copied, f64)>,
    home: Arc<Stack<wgpu::Buffer>>,
}

impl Ring {
    /// The bytes one frame of `size` takes for `want`, or why the device has no buffer for them.
    fn room(gpu: &Gpu, want: Want, size: (u32, u32)) -> Result<u64, String> {
        let bytes = u64::from(padded_row(size.0, texel_bytes(want.format()))) * u64::from(size.1);
        if bytes > gpu.device.limits().max_buffer_size {
            return Err(format!("readback: {} by {} exceeds the GPU buffer limit", size.0, size.1));
        }
        Ok(bytes)
    }

    /// `held` where it reads `shrunk` already, else made anew for it.
    fn ensure(held: &mut Option<Ring>, gpu: &Gpu, want: Want, shrunk: Shrunk) -> Result<(), String> {
        let room = Ring::room(gpu, want, shrunk.to)?;
        if held.as_ref().is_some_and(|ring| ring.shrunk == shrunk) {
            return Ok(());
        }
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC;
        *held = Some(Ring {
            want,
            shrunk,
            room,
            texture: Target::new(&gpu.device, "readback", shrunk.to, want.format(), usage),
            out_size: gpu.size_uniform("out_size", shrunk.to),
            free: Vec::new(),
            flight: VecDeque::new(),
            home: Arc::default(),
        });
        Ok(())
    }

    /// Encode the reading of `source`, drawn at `at`. The copy is [`land`]ed once it is submitted;
    /// none where the device still has as many as it may.
    pub(crate) fn read(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, source: &wgpu::TextureView, at: f64) -> Option<Copied> {
        if self.flight.len() == DEPTH {
            return None;
        }
        let size = self.texture.size;
        self.free.extend(self.home.drain());
        self.free.truncate(DEPTH);
        let buffer = self.free.pop().unwrap_or_else(|| gpu.buffer("readback", self.room, wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST));
        gpu.blit(encoder, &gpu.blits[self.want as usize], source, &self.texture.view, &self.out_size);
        copy_out(encoder, &self.texture.texture, &buffer, size);
        let copied: Copied = (buffer, Arc::new(AtomicU8::new(PENDING)));
        self.flight.push_back((copied.clone(), at));
        Some(copied)
    }

    /// The oldest copy the device has answered for, as the picture it is and when it was drawn.
    pub(crate) fn take(&mut self) -> Option<Result<(Pixels, f64), String>> {
        let answer = self.flight.front()?.0.1.load(Ordering::Acquire);
        if answer == PENDING {
            return None;
        }
        let ((buffer, _), at) = self.flight.pop_front()?;
        let Some(view) = (answer == READY).then_some(&buffer).and_then(|buffer| buffer.get_mapped_range(..).ok()) else {
            return Some(Err("readback: the device refused to map the frame".into()));
        };
        let ((width, height), len) = (self.texture.size, view.len());
        let bytes = Store::view(Arc::new(Readback { view: Some(view), buffer, home: self.home.clone() }), 0..len).expect("the whole view");
        let stride = padded_row(width, texel_bytes(self.want.format())) as usize;
        Some(Ok((Pixels { width, height, stride, format: self.want.pixels(), bytes }, at)))
    }
}

/// One node's GPU state, kept across plans so a topology edit costs no allocation.
pub(crate) struct State {
    pub(crate) out: Option<Target>,
    /// One per [`Want`], sized with `out`; only a stage that reader watches has one.
    pub(crate) reads: [Option<Ring>; 4],
    /// One declared state buffer each: the texture the last tick left, and the one this tick
    /// writes. They swap after every render, which is the whole of how a node holds state.
    pub(crate) buffers: Vec<[Target; 2]>,
    /// How many times this node has rendered since those buffers were made — zero is a fresh
    /// state, which is how a body knows to seed itself.
    pub(crate) count: u32,
    /// Readbacks taken for the recording, numbered from one.
    pub(crate) recorded: u64,
    pub(crate) uploads: Vec<Option<Target>>,
    /// For a node the tick calls: the 8-bit picture it made, which a pass draws into its output,
    /// and that pass's size uniform.
    pub(crate) staged: Option<(Target, wgpu::Buffer)>,
    /// Per input of a node the tick calls: what reads its producer's output.
    downloads: Vec<Option<Ring>>,
    /// For a node the tick calls whose child joined: the buffers the two share.
    pub(crate) link: Option<crate::share::Link>,
    /// Beside each upload, the head layout of its channels; `None` binds the blank texel.
    pub(crate) layouts: Vec<Option<Target>>,
    /// The range, channel count and scale of each upload, in the uniform's own order.
    pub(crate) ranges: Vec<[f32; 4]>,
    pub(crate) time: wgpu::Buffer,
    pub(crate) frame: wgpu::Buffer,
    pub(crate) resolution: wgpu::Buffer,
    pub(crate) params: Option<wgpu::Buffer>,
}

impl State {
    pub(crate) fn new(gpu: &Gpu, params: usize) -> Self {
        let uniform = |label: &str, size: u64| gpu.buffer(label, size, wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST);
        State {
            out: None,
            reads: [None, None, None, None],
            buffers: Vec::new(),
            count: 0,
            recorded: 0,
            uploads: Vec::new(),
            staged: None,
            downloads: Vec::new(),
            link: None,
            layouts: Vec::new(),
            time: uniform("time", 4),
            frame: uniform("frame", 4),
            resolution: uniform("resolution", 8),
            ranges: Vec::new(),
            // Storage, not uniform: a list is an array of scalars, which a uniform cannot hold
            // without a 16-byte stride.
            params: (params > 0).then(|| gpu.buffer("params", params as u64, wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST)),
        }
    }

    /// One tick done: what this tick wrote is what the next one reads.
    pub(crate) fn advance(&mut self) {
        for buffer in &mut self.buffers {
            buffer.swap(0, 1);
        }
        self.count = self.count.wrapping_add(1);
    }

    /// What reads the output of input `slot`'s producer for a node. A refusal ends the reading of
    /// this tick: a copy already encoded would never land, so every ring goes.
    pub(crate) fn download(&mut self, gpu: &Gpu, slot: usize, size: (u32, u32)) -> Result<&mut Ring, String> {
        if self.downloads.len() <= slot {
            self.downloads.resize_with(slot + 1, || None);
        }
        Ring::ensure(&mut self.downloads[slot], gpu, Want::Tap, Shrunk { from: size, to: size }).inspect_err(|_| self.downloads.clear())?;
        Ok(self.downloads[slot].as_mut().expect("made above"))
    }

    /// What [`Self::download`]'s ring read of input `slot`, once the device answered.
    pub(crate) fn downloaded(&mut self, slot: usize) -> Option<Result<(Pixels, f64), String>> {
        self.downloads.get_mut(slot)?.as_mut()?.take()
    }

    /// A node's output: its new picture where the run made one, which sets the size, else the
    /// picture it holds; and a readback for each reader that is there now.
    pub(crate) fn show(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, picture: Option<&Picture>, wants: [Option<(u32, u32)>; 4]) -> Result<(), String> {
        let Some(size) = picture.map(Picture::size).or(self.out.as_ref().map(|out| out.size)) else { return Ok(()) };
        self.ensure_out(gpu, size, wants, 0)?;
        let out = self.out.as_ref().expect("ensure_out made it");
        let Picture::Shared(buffer, shared) = (match picture {
            Some(Picture::Sent(up)) => {
                up.draw(gpu, encoder, &out.view);
                return Ok(());
            }
            Some(shared) => shared,
            None => return Ok(()),
        }) else { return Ok(()) };
        let rows = wgpu::TexelCopyBufferInfo {
            buffer,
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(shared.pitch), rows_per_image: None },
        };
        let extent = wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 };
        match shared.texel {
            SharedTexel::Half => encoder.copy_buffer_to_texture(rows, out.texture.as_image_copy(), extent),
            SharedTexel::Byte => {
                let view = out.view.clone();
                let (staged, uniform) = self.staged(gpu, size);
                encoder.copy_buffer_to_texture(rows, staged.texture.as_image_copy(), extent);
                gpu.blit(encoder, &gpu.widen, &staged.view, &view, uniform);
            }
        }
        Ok(())
    }

    /// The 8-bit texture a node's shared picture of `size` lands in, and the size uniform of the
    /// pass that draws it into the output.
    fn staged(&mut self, gpu: &Gpu, size: (u32, u32)) -> &(Target, wgpu::Buffer) {
        if self.staged.as_ref().is_some_and(|(held, _)| held.size != size) {
            self.staged = None;
        }
        self.staged.get_or_insert_with(|| {
            let usage = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST;
            (Target::new(&gpu.device, "node picture", size, wgpu::TextureFormat::Rgba8Unorm, usage), gpu.size_uniform("out_size", size))
        })
    }

    /// The output texture at `size`, the state buffers beside it, and one readback per reader
    /// that is there. All are remade when the size moves, which is what loses a feedback chain
    /// and a stateful node their history.
    pub(crate) fn ensure_out(
        &mut self,
        gpu: &Gpu,
        size: (u32, u32),
        wants: [Option<(u32, u32)>; 4],
        buffers: usize,
    ) -> Result<(), String> {
        // Validate every readback before allocating textures or changing the current rings.
        for w in Want::ALL {
            if let Some(size) = wants[w as usize] {
                Ring::room(gpu, w, size)?;
            }
        }
        if self.out.as_ref().is_none_or(|t| t.size != size) || self.buffers.len() != buffers {
            let usage = wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST;
            self.out = Some(Target::new(&gpu.device, "out", size, crate::gpu::FORMAT, usage));
            let fresh = || Target::new(&gpu.device, "state", size, crate::gpu::FORMAT, usage);
            self.buffers = (0..buffers).map(|_| [fresh(), fresh()]).collect();
            self.count = 0;
            self.reads = [None, None, None, None];
        }
        for w in Want::ALL {
            let held = &mut self.reads[w as usize];
            match wants[w as usize] {
                Some(to) => Ring::ensure(held, gpu, w, Shrunk { from: size, to })?,
                None => *held = None,
            }
        }
        Ok(())
    }

    /// One arrival into the texture its input samples.
    pub(crate) fn upload(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, k: usize, up: &Upload) {
        if self.uploads.len() <= k {
            self.uploads.resize_with(k + 1, || None);
            self.layouts.resize_with(k + 1, || None);
            self.ranges.resize(k + 1, [0.0, 1.0, 1.0, 1.0]);
        }
        self.ranges[k] = up.range;
        let sized = |held: &mut Option<Target>, label, size, usage| {
            if held.as_ref().is_none_or(|t: &Target| t.size != size) {
                *held = Some(Target::new(&gpu.device, label, size, crate::gpu::FORMAT, wgpu::TextureUsages::TEXTURE_BINDING | usage));
            }
        };
        sized(&mut self.uploads[k], "upload", up.size, wgpu::TextureUsages::RENDER_ATTACHMENT);
        up.draw(gpu, encoder, &self.uploads[k].as_ref().expect("just made").view);
        let Some((n, texels)) = &up.layout else {
            self.layouts[k] = None;
            return;
        };
        sized(&mut self.layouts[k], "layout", (*n, 1), wgpu::TextureUsages::COPY_DST);
        gpu.queue.write_texture(
            self.layouts[k].as_ref().expect("just made").texture.as_image_copy(),
            texels,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(n * texel_bytes(crate::gpu::FORMAT)), rows_per_image: None },
            wgpu::Extent3d { width: *n, height: 1, depth_or_array_layers: 1 },
        );
    }

    pub(crate) fn group0(&self, gpu: &Gpu) -> wgpu::BindGroup {
        let mut entries = vec![
            wgpu::BindGroupEntry { binding: 0, resource: self.time.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: self.resolution.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&gpu.sampler) },
            wgpu::BindGroupEntry { binding: 4, resource: self.frame.as_entire_binding() },
        ];
        if let Some(p) = &self.params {
            entries.push(wgpu::BindGroupEntry { binding: 3, resource: p.as_entire_binding() });
        }
        gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: gpu.group0(self.params.is_some()),
            entries: &entries,
        })
    }
}

/// The picture a node made: on its way to the device, or in a buffer the node's child wrote.
pub(crate) enum Picture {
    Sent(Upload),
    Shared(wgpu::Buffer, Shared),
}

impl Picture {
    pub(crate) fn size(&self) -> (u32, u32) {
        match self {
            Picture::Sent(up) => up.size,
            Picture::Shared(_, shared) => (shared.width, shared.height),
        }
    }
}

/// Encode the copy of `texture` of `size` into `buffer`, at the row pitch a copy takes.
pub(crate) fn copy_out(encoder: &mut wgpu::CommandEncoder, texture: &wgpu::Texture, buffer: &wgpu::Buffer, size: (u32, u32)) {
    let pitch = padded_row(size.0, texel_bytes(texture.format()));
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer,
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(pitch), rows_per_image: None },
        },
        wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
    );
}

/// One frame on its way to the device: its bytes as they are, behind the words that say how they
/// lie, in memory the device reads. What sends it copies it there once; the pass that draws it
/// makes the engine's texels of any layout (`spread` in `gpu.rs`). The device gives it back mapped,
/// to be filled again.
pub struct Upload {
    pub size: (u32, u32),
    /// The least and the largest of the frame's own values, how many channels it had, and the
    /// power of two the values and the range are over, in the uniform's own order: what a body
    /// needs to draw a frame to scale and cannot work out for itself. Gray fills three channels.
    pub range: [f32; 4],
    /// Where each channel of the first axis sits on the 10-20 head, by its name: a `[N, 1]`
    /// texture of `(x, y, known, 0)`, or `None` for a frame whose channels have no names.
    pub layout: Option<(u32, Vec<u8>)>,
    staging: wgpu::Buffer,
    stored: wgpu::Buffer,
    group: wgpu::BindGroup,
}

/// The words before the bytes: the channels, a row's length in values, whether a value is a byte,
/// and the scale.
const HEAD: usize = 16;

impl Upload {
    fn new(gpu: &Gpu, room: u64) -> Upload {
        let staging = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("upload"),
            size: room,
            usage: wgpu::BufferUsages::MAP_WRITE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: true,
        });
        let stored = gpu.buffer("upload", room, wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST);
        let group = gpu.spread_group(&stored);
        Upload { size: (0, 0), range: [0.0, 1.0, 1.0, 1.0], layout: None, staging, stored, group }
    }

    /// `frame` as a picture on its way: a texture, or an array whose `[N]` is one row, whose
    /// `[H, W]` is gray, and whose `[H, W, C]` fills the channels it has, with alpha 1 where it
    /// has none. A color is over the scale that brings the frame's largest under 2^15, so a frame
    /// past the half floats fits; an alpha stays as it is. It goes into the one of `spares` that
    /// has its size. Refused: a frame that is no picture, or one past what the device can hold.
    pub fn of(gpu: &Gpu, frame: &Data, spares: &mut Vec<Upload>) -> Result<Upload, String> {
        let ((width, height), channels, row, unit, bytes) = match frame.value() {
            Value::Texture(t) => {
                let p = t.pixels()?;
                let unit = p.format.bytes_per_channel();
                ((p.width as usize, p.height as usize), p.format.channels(), p.stride / unit, unit, &p.bytes)
            }
            Value::Array(a) => {
                let (size, channels) = match *a.shape() {
                    [n] => ((n, 1), 1),
                    [h, w] => ((w, h), 1),
                    [h, w, c] if (1..=4).contains(&c) => ((w, h), c),
                    _ => return Err(format!("a picture is [N], [H, W] or [H, W, 1 to 4], not {:?}", a.shape())),
                };
                (size, channels, size.0 * channels, 4, a.store())
            }
            _ => return Err("a picture is a texture or an array".into()),
        };
        let (most, limits) = (crate::plan::MAX_SIZE as usize, gpu.device.limits());
        let room = (HEAD + bytes.len()).next_multiple_of(4096) as u64;
        if width == 0 || height == 0 || width > most || height > most || room > limits.max_buffer_size.min(limits.max_storage_buffer_binding_size) {
            return Err(format!("the graphics device takes no picture of {width} by {height} in {room} bytes"));
        }
        let (range, layout) = match frame.value() {
            Value::Array(a) => (range(a, channels), crate::montage::layout_of(frame)),
            _ => ([0.0, 1.0, channels as f32, 1.0], None),
        };
        let spare = spares.iter().position(|up| up.staging.size() == room).map(|at| spares.swap_remove(at));
        let mut up = spare.unwrap_or_else(|| Upload::new(gpu, room));
        let mut into = up.staging.get_mapped_range_mut(..).map_err(|e| format!("upload: {e}"))?;
        let words = [channels as u32, row as u32, u32::from(unit == 1), range[3].to_bits()];
        for (at, word) in words.iter().enumerate() {
            into.slice(at * 4..at * 4 + 4).copy_from_slice(&word.to_le_bytes());
        }
        into.slice(HEAD..HEAD + bytes.len()).copy_from_slice(bytes);
        drop(into);
        (up.size, up.range, up.layout) = ((width as u32, height as u32), range, layout);
        Ok(up)
    }

    /// Encode the picture into `view`, of its size.
    fn draw(&self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView) {
        self.staging.unmap();
        encoder.copy_buffer_to_buffer(&self.staging, 0, &self.stored, 0, self.staging.size());
        gpu.draw(encoder, &gpu.spread, &self.group, view);
    }

    /// Back to `home` once the device has read what was submitted, to be filled again.
    pub(crate) fn recall(self, home: Arc<Stack<Upload>>) {
        let staging = self.staging.clone();
        staging.map_async(wgpu::MapMode::Write, .., move |r| {
            if r.is_ok() {
                home.push(self);
            }
        });
    }
}

/// The range words of an array of `channels`: see [`Upload::range`].
fn range(a: &goofi_core::ArrayStore, channels: usize) -> [f32; 4] {
    let (lo, hi) = a.range().unwrap_or((0.0, 1.0));
    let scale = 2f32.powi((lo.abs().max(hi.abs()).log2().floor() - 14.0).max(0.0) as i32);
    [lo / scale, hi / scale, channels as f32, scale]
}
