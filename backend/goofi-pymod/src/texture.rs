//! A texture frame in Python: made from pixels by a node that returns one, in one copy into the
//! frame, and read as pixels by a node that takes one, where they lie. `goofi.gpu` (`gpu.py`) is
//! the CUDA side: a picture made from CUDA memory, and read as CUDA memory.
use goofi_core::texture::{PixelFormat, Pixels, Shared, SharedTexel, Texture as Frame};
use goofi_core::SrcDtype;
use pyo3::prelude::*;
use pyo3::types::PyDict;

use crate::data::{contents, interface, written};

fn gpu<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    py.import("goofi")?.getattr("gpu")
}

impl Texture {
    fn held(&self) -> PyResult<&Frame> {
        self.frame.as_texture().map_err(pyo3::exceptions::PyTypeError::new_err)
    }

    fn of(frame: Frame) -> PyResult<Self> {
        Ok(Self { frame: goofi_core::Data::texture(frame, Default::default()).map_err(pyo3::exceptions::PyValueError::new_err)? })
    }

    /// What `goofi.gpu` answers where it put a picture into memory the graphics engine shares.
    fn shared_of(delivered: &Bound<'_, PyAny>) -> Option<Frame> {
        let (id, width, height, pitch, bytes) = delivered.extract::<(u64, u32, u32, u32, u32)>().ok()?;
        Some(Frame::Shared(Shared { id, width, height, pitch, texel: SharedTexel::of(bytes)? }))
    }
}

#[pyclass]
pub struct Texture {
    pub frame: goofi_core::Data,
}

#[pymethods]
impl Texture {
    /// Top-row-first RGB/RGBA uint8 or float32 pixels with straight alpha: a numpy array, or an
    /// array in CUDA memory (a torch tensor, anything with `__cuda_array_interface__`). In a node
    /// the graphics tick calls, a CUDA picture stays in device memory.
    #[new]
    fn new(py: Python<'_>, pixels: &Bound<'_, PyAny>) -> PyResult<Self> {
        let refused = pyo3::exceptions::PyValueError::new_err;
        let gpu = gpu(py)?;
        let delivered;
        let pixels = if gpu.call_method1("on_cuda", (pixels,))?.extract()? {
            delivered = gpu.call_method1("deliver", (pixels,))?;
            if let Some(shared) = Self::shared_of(&delivered) {
                return Self::of(shared);
            }
            &delivered
        } else {
            pixels
        };
        let array = py.import("numpy")?.call_method1("ascontiguousarray", (pixels,))?;
        // SAFETY: `array` is held for this call, which writes it nowhere.
        let (dtype, shape, raw) = unsafe { contents(&array) }?;
        let [height, width, channels] = shape[..] else {
            return Err(refused("texture pixels need shape [height, width, 3 or 4]"));
        };
        let format = match (dtype, channels) {
            (SrcDtype::U8, 3) => PixelFormat::Rgb8,
            (SrcDtype::U8, 4) => PixelFormat::Rgba8,
            (SrcDtype::F32, 3) => PixelFormat::Rgb32Float,
            (SrcDtype::F32, 4) => PixelFormat::Rgba32Float,
            _ => return Err(refused("texture pixels must be RGB/RGBA uint8 or little-endian float32")),
        };
        let size = |n: usize| u32::try_from(n).map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()));
        // In a node the graphics tick calls, 8-bit RGBA goes into memory the engine shares.
        if format == PixelFormat::Rgba8 {
            if let Some(shared) = Self::shared_of(&gpu.call_method1("host", (&array,))?) {
                return Self::of(shared);
            }
        }
        let bytes = written(raw.len(), |out| {
            out.copy_from_slice(raw);
            Ok(())
        })?;
        Self::of(Frame::Pixels(Pixels { width: size(width)?, height: size(height)?, stride: width * channels * dtype.itemsize(), format, bytes }))
    }

    /// The pixels as a numpy array, `[height, width, 3 or 4]`, `uint8` or `float32` as held. They
    /// are read where they lie and not written: a node copies them to write them. A picture in
    /// device memory is copied out as RGBA, `float32` or `uint8`.
    fn numpy<'py>(slf: &Bound<'py, Self>) -> PyResult<Bound<'py, PyAny>> {
        let py = slf.py();
        match slf.borrow().held()? {
            Frame::Pixels(_) => py.import("numpy")?.call_method1("asarray", (slf,)),
            Frame::Shared(s) => gpu(py)?.call_method1("download", (s.id,)),
        }
    }

    /// Where numpy reads the pixels, in place; a picture in device memory has none to read.
    #[getter(__array_interface__)]
    fn array_interface<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let p = self.held()?.pixels().map_err(pyo3::exceptions::PyAttributeError::new_err)?;
        let (channels, unit) = (p.format.channels(), p.format.bytes_per_channel());
        let shape = [p.height as usize, p.width as usize, channels];
        interface(py, &p.bytes, if unit == 1 { "|u1" } else { "<f4" }, &shape, Some(&[p.stride, channels * unit, unit]))
    }

    /// The picture in CUDA memory, as an object with `__cuda_array_interface__`. A picture in
    /// device memory is that memory, RGBA `float16` rows at a pitch, with no copy; pixels are
    /// copied up as they are held.
    fn cuda<'py>(slf: &Bound<'py, Self>) -> PyResult<Bound<'py, PyAny>> {
        match slf.borrow().held()? {
            Frame::Shared(s) => gpu(slf.py())?.call_method1("view", (s.id,)),
            Frame::Pixels(_) => gpu(slf.py())?.call_method1("cuda", (Self::numpy(slf)?,)),
        }
    }

    /// The picture as a torch tensor `[height, width, channels]`: on its device memory with no
    /// copy (RGBA `float16`, on CUDA), else its pixels copied once, to the CPU or to `device`.
    #[pyo3(signature = (device=None))]
    fn torch<'py>(slf: &Bound<'py, Self>, device: Option<&Bound<'py, PyAny>>) -> PyResult<Bound<'py, PyAny>> {
        let source = match slf.borrow().held()? {
            Frame::Shared(s) => gpu(slf.py())?.call_method1("view", (s.id,))?,
            Frame::Pixels(_) => Self::numpy(slf)?,
        };
        gpu(slf.py())?.call_method1("tensor", (source, device))
    }

    /// Whether the picture is in device memory this node shares with the graphics engine.
    #[getter]
    fn shared(&self) -> PyResult<bool> {
        Ok(matches!(self.held()?, Frame::Shared(_)))
    }

    /// `(height, width, channels)`.
    #[getter]
    fn shape(&self) -> PyResult<(usize, usize, usize)> {
        Ok(match self.held()? {
            Frame::Pixels(p) => (p.height as usize, p.width as usize, p.format.channels()),
            Frame::Shared(s) => (s.height as usize, s.width as usize, 4),
        })
    }

    /// numpy's protocol for a picture in device memory, so `np.asarray(texture)` is
    /// `texture.numpy()` of every picture.
    #[pyo3(signature = (dtype=None, copy=None))]
    fn __array__<'py>(slf: &Bound<'py, Self>, dtype: Option<&Bound<'py, PyAny>>, copy: Option<bool>) -> PyResult<Bound<'py, PyAny>> {
        let _ = copy;
        let array = Self::numpy(slf)?;
        match dtype {
            Some(dtype) => array.call_method1("astype", (dtype,)),
            None => Ok(array),
        }
    }
}
