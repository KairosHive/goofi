//! The texture frame: a picture as any engine makes it and any engine reads it.
use crate::Store;

pub const MAX_SIZE: u32 = 8192;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelFormat {
    Rgb8,
    Rgba8,
    Rgb32Float,
    Rgba32Float,
}
impl PixelFormat {
    pub const ALL: [PixelFormat; 4] = [Self::Rgb8, Self::Rgba8, Self::Rgb32Float, Self::Rgba32Float];

    pub fn channels(self) -> usize {
        match self {
            Self::Rgb8 | Self::Rgb32Float => 3,
            _ => 4,
        }
    }
    pub fn bytes_per_channel(self) -> usize {
        match self {
            Self::Rgb8 | Self::Rgba8 => 1,
            _ => 4,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    /// The bytes from one row to the next, which what wrote the picture may pad.
    pub stride: usize,
    pub format: PixelFormat,
    /// Top row first, straight alpha, RGB values in the patch's working space.
    pub bytes: Store,
}

impl Pixels {
    pub fn validate(&self) -> Result<(), String> {
        dimensions(self.width, self.height)?;
        if self.stride < self.row() || !self.stride.is_multiple_of(self.format.bytes_per_channel()) {
            return Err(format!("a texture's stride of {} bytes does not hold its rows of {}", self.stride, self.row()));
        }
        let length = self.stride.checked_mul(self.height as usize).ok_or("texture byte length overflow")?;
        if self.bytes.len() != length {
            return Err(format!("texture has {} bytes; expected {length}", self.bytes.len()));
        }
        Ok(())
    }

    /// The bytes of one row's pixels.
    fn row(&self) -> usize {
        self.width as usize * self.format.channels() * self.format.bytes_per_channel()
    }

    /// The pixels row by row, without the padding.
    pub fn rows(&self) -> impl Iterator<Item = &[u8]> {
        self.bytes.chunks_exact(self.stride).map(|line| &line[..self.row()])
    }

    /// At most `max` rows and columns of the pixels, evenly spaced; the same picture where it has
    /// no more, or where `max` is 0.
    pub fn within(&self, max: usize) -> Pixels {
        let kept = |n: u32| crate::reduce::subsample_idx(n as usize, if max == 0 { n as usize } else { max });
        let (rows, columns) = (kept(self.height), kept(self.width));
        if (rows.len(), columns.len()) == (self.height as usize, self.width as usize) {
            return self.clone();
        }
        let texel = self.format.channels() * self.format.bytes_per_channel();
        let mut bytes = Vec::with_capacity(rows.len() * columns.len() * texel);
        for row in &rows {
            for column in &columns {
                let at = row * self.stride + column * texel;
                bytes.extend_from_slice(&self.bytes[at..at + texel]);
            }
        }
        Pixels { width: columns.len() as u32, height: rows.len() as u32, stride: columns.len() * texel, format: self.format, bytes: bytes.into() }
    }

    /// The pixels as tight-packed 8-bit RGBA, row 0 the top: what a video encoder takes, and the
    /// pixels where they lie when they are that.
    pub fn to_rgba8(&self) -> std::borrow::Cow<'_, [u8]> {
        if self.format == PixelFormat::Rgba8 {
            return if self.stride == self.row() { self.bytes[..].into() } else { self.rows().collect::<Vec<_>>().concat().into() };
        }
        let (channels, unit) = (self.format.channels(), self.format.bytes_per_channel());
        let mut rgba = Vec::with_capacity(self.width as usize * self.height as usize * 4);
        for pixel in self.rows().flat_map(|row| row.chunks_exact(channels * unit)) {
            for channel in 0..4 {
                rgba.push(match (channel < channels, unit) {
                    (false, _) => 255,
                    (true, 1) => pixel[channel],
                    (true, _) => {
                        let value = f32::from_le_bytes(pixel[channel * 4..channel * 4 + 4].try_into().expect("four bytes"));
                        (value.clamp(0.0, 1.0) * 255.0).round() as u8
                    }
                });
            }
        }
        rgba.into()
    }

    /// What answers the `i`th of the numbers [`Self::to_array`] gives, read where it lies.
    pub fn numbers(&self) -> impl Fn(usize) -> f32 + '_ {
        let (bytes, stride, unit): (&[u8], _, _) = (&self.bytes, self.stride, self.format.bytes_per_channel());
        let values = self.row() / unit;
        move |i| {
            let at = i / values * stride + i % values * unit;
            match unit {
                1 => f32::from(bytes[at]) / 255.0,
                _ => f32::from_le_bytes(bytes[at..at + 4].try_into().expect("four bytes")),
            }
        }
    }

    /// The pixels as the `[H, W, C]` array of values in 0..1 a reader of numbers takes, under
    /// `meta`. Tight float pixels are that array already, and it shares them.
    pub fn to_array(&self, meta: crate::Meta) -> Result<crate::Data, String> {
        let shape = vec![self.height as usize, self.width as usize, self.format.channels()];
        let samples = match self.format.bytes_per_channel() {
            4 if self.stride == self.row() => self.bytes.clone(),
            unit => {
                let mut samples = Vec::with_capacity(self.row() * self.height as usize * 4 / unit);
                for row in self.rows() {
                    match unit {
                        1 => samples.extend(row.iter().flat_map(|v| (f32::from(*v) / 255.0).to_le_bytes())),
                        _ => samples.extend_from_slice(row),
                    }
                }
                samples.into()
            }
        };
        crate::Data::array_shared(shape, samples, meta)
    }
}

/// Where a texture frame's picture is held.
#[derive(Clone, Debug)]
pub enum Texture {
    Pixels(Pixels),
    Shared(Shared),
}

/// A picture in device memory that the graphics engine and the child of a node its tick calls
/// both map: RGBA rows of `texel`, `pitch` bytes apart. It names a buffer of that pair, and no
/// wire carries it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shared {
    pub id: u64,
    pub width: u32,
    pub height: u32,
    pub pitch: u32,
    pub texel: SharedTexel,
}

/// What one texel of a shared picture is: four `f16`, or four bytes read as 0..1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SharedTexel {
    Half,
    Byte,
}

impl SharedTexel {
    pub const ALL: [SharedTexel; 2] = [Self::Half, Self::Byte];

    pub fn bytes(self) -> u32 {
        match self {
            Self::Half => 8,
            Self::Byte => 4,
        }
    }
    /// The texel that takes `bytes` each, as the child of a node names it.
    pub fn of(bytes: u32) -> Option<SharedTexel> {
        Self::ALL.into_iter().find(|texel| texel.bytes() == bytes)
    }
}

impl Texture {
    pub fn size(&self) -> (u32, u32) {
        match self {
            Self::Pixels(p) => (p.width, p.height),
            Self::Shared(s) => (s.width, s.height),
        }
    }
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::Pixels(p) => p.validate(),
            Self::Shared(s) => {
                dimensions(s.width, s.height)?;
                if u64::from(s.pitch) < u64::from(s.width) * u64::from(s.texel.bytes()) {
                    return Err(format!("a shared texture's pitch {} is under its row of {} texels", s.pitch, s.width));
                }
                Ok(())
            }
        }
    }
    /// The CPU pixels, which a picture in shared device memory has none of outside its pair.
    pub fn pixels(&self) -> Result<&Pixels, String> {
        match self {
            Self::Pixels(p) => Ok(p),
            Self::Shared(_) => Err("a texture in shared device memory has no pixels outside the graphics engine and its node".into()),
        }
    }
}

fn dimensions(width: u32, height: u32) -> Result<(), String> {
    if width == 0 || height == 0 || width > MAX_SIZE || height > MAX_SIZE {
        return Err(format!("texture dimensions {width}x{height} must be within 1..{MAX_SIZE}"));
    }
    Ok(())
}
