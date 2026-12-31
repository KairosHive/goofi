//! `goofi.Data` — the Python view of `goofi_core::Data`.

use std::sync::{Arc, OnceLock};

use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyList};

use goofi_core::view::Reducible;
use goofi_core::{cast_into, resolve_axis, Axes, Axis, Coord, Data as CoreData, Meta, MetaValue, SrcDtype, Store, Value};

/// A child's frames in shared memory, set when it starts to serve: where a long array or texture a
/// node makes is written. A process that serves no exchange has none, and writes them on the heap.
pub(crate) static POOL: OnceLock<Arc<goofi_transport::Pool>> = OnceLock::new();

/// `len` bytes of a frame that `write` fills, once: in a segment of the child's pool when they are
/// long enough to cross in one, else on the heap.
pub(crate) fn written(len: usize, write: impl FnOnce(&mut [u8]) -> Result<(), String>) -> PyResult<Store> {
    let refused = pyo3::exceptions::PyValueError::new_err;
    match POOL.get().filter(|_| len >= goofi_transport::SHARE_MIN).and_then(|pool| pool.lease(len).ok()) {
        Some(mut lease) => {
            write(&mut lease.bytes_mut()[..len]).map_err(refused)?;
            Store::view(lease.share(), 0..len).ok_or_else(|| refused("a segment shorter than its frame".into()))
        }
        None => {
            let mut bytes = vec![0; len];
            write(&mut bytes).map_err(refused)?;
            Ok(bytes.into())
        }
    }
}

/// `__array_interface__` over a frame's own bytes, read-only: a frame is shared with its other
/// readers, and an input may lie in memory this process cannot write.
pub(crate) fn interface<'py>(py: Python<'py>, bytes: &[u8], typestr: &str, shape: &[usize], strides: Option<&[usize]>) -> PyResult<Bound<'py, PyDict>> {
    let interface = PyDict::new(py);
    interface.set_item("shape", pyo3::types::PyTuple::new(py, shape)?)?;
    interface.set_item("typestr", typestr)?;
    interface.set_item("data", (bytes.as_ptr() as usize, true))?;
    interface.set_item("strides", strides.map(|strides| pyo3::types::PyTuple::new(py, strides)).transpose()?)?;
    interface.set_item("version", 3)?;
    Ok(interface)
}

/// The bytes of `array`, which numpy says is contiguous, with its dtype and shape.
///
/// # Safety
/// `array` outlives the slice, and nothing writes it meanwhile.
pub(crate) unsafe fn contents<'a>(array: &Bound<'_, PyAny>) -> PyResult<(SrcDtype, Vec<usize>, &'a [u8])> {
    let refused = pyo3::exceptions::PyValueError::new_err;
    let interface = array.getattr("__array_interface__")?;
    let dtype: String = interface.get_item("typestr")?.extract()?;
    let shape: Vec<usize> = interface.get_item("shape")?.extract()?;
    let (ptr, _): (usize, bool) = interface.get_item("data")?.extract()?;
    let src = SrcDtype::from_numpy_typestr(&dtype).ok_or_else(|| refused(format!("unsupported dtype {dtype}")))?;
    let len = shape.iter().try_fold(src.itemsize(), |n, &d| n.checked_mul(d)).ok_or_else(|| refused("array byte length overflows usize".into()))?;
    // An empty array may name no address.
    Ok((src, shape, if len == 0 { &[] } else { std::slice::from_raw_parts(ptr as *const u8, len) }))
}

#[pyclass]
pub struct Data {
    pub(crate) inner: CoreData,
}

#[pymethods]
impl Data {
    /// `Data(value, meta=None)` — an array-like becomes an array, a `str` a string, and a `dict`
    /// a table whose values are each read the same way.
    #[new]
    #[pyo3(signature = (value, meta=None))]
    fn new(py: Python<'_>, value: &Bound<'_, PyAny>, meta: Option<&Bound<'_, PyDict>>) -> PyResult<Data> {
        Ok(Data { inner: any_to_core(py, value, meta.map(dict_to_meta).transpose()?)? })
    }

    /// Which kind this frame is, spelled as `goofi.DataType.<X>.value` is.
    #[getter]
    fn kind(&self) -> &'static str {
        self.inner.value().dtype_name()
    }

    /// The string a string frame holds.
    #[getter]
    fn text(&self) -> PyResult<&str> {
        self.inner.as_str().map_err(|_| pyo3::exceptions::PyTypeError::new_err("Data is not a string"))
    }

    /// The entries a table frame holds, each one a `Data` of its own.
    #[getter]
    fn table<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let t = self.inner.as_table().map_err(|_| pyo3::exceptions::PyTypeError::new_err("Data is not a table"))?;
        let out = PyDict::new(py);
        for (k, v) in t.iter() {
            out.set_item(k, Py::new(py, Data { inner: v.clone() })?)?;
        }
        Ok(out)
    }

    /// The array as a numpy `<f4` array of the stored shape, over the frame's own samples, which
    /// numpy reads and does not write: a node copies an input to write it. A texture frame as
    /// its `Texture`.
    #[getter]
    fn data<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        match self.inner.value() {
            Value::Array(_) => array(py, &self.inner),
            Value::Texture(_) => Ok(Bound::new(py, crate::texture::Texture { frame: self.inner.clone() })?.into_any()),
            _ => Err(pyo3::exceptions::PyTypeError::new_err("Data is not an array")),
        }
    }

    /// Where numpy reads the samples, in place.
    #[getter(__array_interface__)]
    fn array_interface<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let store = self.inner.as_array().map_err(pyo3::exceptions::PyAttributeError::new_err)?;
        interface(py, store.as_bytes(), "<f4", store.shape(), None)
    }

    /// The meta as a Python dict (builtins present; channels nested).
    #[getter]
    fn meta<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        meta_to_dict(py, self.inner.meta())
    }

    /// The meta for a frame with `axis` removed: its labels go, the higher axes move down, and
    /// the rate goes with the last axis.
    fn drop_axis<'py>(&self, py: Python<'py>, axis: i64) -> PyResult<Bound<'py, PyDict>> {
        let ndim = self.inner.shape().len();
        let dim = resolve_axis(axis, ndim).map_err(pyo3::exceptions::PyValueError::new_err)?;
        meta_to_dict(py, &self.inner.meta().drop_axis(dim, ndim))
    }

    /// The frame as GOOF bytes: what another program reads it from.
    fn encode<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyBytes>> {
        let bytes = goofi_codec::encode(&self.inner).map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))?;
        Ok(PyBytes::new(py, &bytes))
    }

    /// `Data.decode(frame)` — the frame GOOF bytes hold.
    #[staticmethod]
    fn decode(frame: Vec<u8>) -> PyResult<Data> {
        goofi_codec::decode_owned(frame).map(|inner| Data { inner }).map_err(pyo3::exceptions::PyValueError::new_err)
    }
}

/// The frame a Python value is without numpy: a `Texture`, a `Data`, a `str`, or a `dict` of
/// values. `None` leaves the value, and the `meta` not taken, to the array path.
pub(crate) fn frame_of(py: Python<'_>, v: &Bound<'_, PyAny>, meta: &mut Option<Meta>) -> PyResult<Option<CoreData>> {
    if let Ok(t) = v.cast::<crate::texture::Texture>() {
        let frame = &t.borrow().frame;
        return Ok(Some(meta.take().map_or_else(|| frame.clone(), |m| frame.with_meta(m))));
    }
    if let Ok(d) = v.cast::<Data>() {
        return Ok(Some(d.borrow().inner.clone()));
    }
    if let Ok(s) = v.extract::<String>() {
        return Ok(Some(CoreData::string(s, meta.take().unwrap_or_default())));
    }
    if let Ok(dict) = v.cast::<PyDict>() {
        let mut map = goofi_core::indexmap::IndexMap::new();
        for (k, item) in dict.iter() {
            map.insert(k.extract::<String>()?, any_to_core(py, &item, None)?);
        }
        return Ok(Some(CoreData::table(map, meta.take().unwrap_or_default())));
    }
    Ok(None)
}

/// One Python value as a frame: what [`frame_of`] reads, or anything numpy reads as an array.
pub(crate) fn any_to_core(py: Python<'_>, v: &Bound<'_, PyAny>, mut meta: Option<Meta>) -> PyResult<CoreData> {
    if let Some(frame) = frame_of(py, v, &mut meta)? {
        return Ok(frame);
    }
    array_to_core(py, v, |_| meta.unwrap_or_default()).map(|(_, frame)| frame)
}

/// `np.ascontiguousarray(array)` as an f32 frame with the meta `meta` gives its shape, and the
/// dtype it had: the one numpy→f32 funnel. The samples are read where numpy holds them and
/// written once: into a segment of the child's pool when they are long enough to cross in one.
pub(crate) fn array_to_core(py: Python<'_>, array: &Bound<'_, PyAny>, meta: impl FnOnce(&[usize]) -> Meta) -> PyResult<(SrcDtype, CoreData)> {
    let array = py.import("numpy")?.getattr("ascontiguousarray")?.call1((array,))?;
    // SAFETY: `array` is held for this call, which runs no Python but its own.
    let (src, shape, raw) = unsafe { contents(&array) }?;
    let samples = written(raw.len() / src.itemsize() * 4, |out| cast_into(src, raw, out))?;
    let meta = meta(&shape);
    CoreData::array_shared(shape, samples, meta).map(|frame| (src, frame)).map_err(pyo3::exceptions::PyValueError::new_err)
}

/// Build a `Meta` from a Python dict; `channels` (a `{dimN: [...]}` dict) maps to `Axes`.
pub(crate) fn dict_to_meta(d: &Bound<'_, PyDict>) -> PyResult<Meta> {
    let mut m = Meta::new();
    for (k, v) in d.iter() {
        let key: String = k.extract()?;
        if key == goofi_core::META_CHANNELS {
            m.set_channels(dict_to_axes(&v)?);
        } else {
            m.set(key, pythonize::depythonize(&v)?);
        }
    }
    Ok(m)
}

fn dict_to_axes(v: &Bound<'_, PyAny>) -> PyResult<Axes> {
    let mut axes = Axes::new();
    let d = v.cast::<PyDict>()?;
    for (k, list) in d.iter() {
        let key: String = k.extract()?;
        let Some(dim) = key.strip_prefix("dim").and_then(|s| s.parse::<usize>().ok()) else {
            continue;
        };
        axes = axes
            .with_checked(dim, Axis::coords(list_to_coords(&list)?))
            .ok_or_else(|| {
                pyo3::exceptions::PyValueError::new_err(format!("channels {key} exceeds the array rank bound"))
            })?;
    }
    Ok(axes)
}

/// A Python sequence of names or numbers as axis coords.
fn list_to_coords(v: &Bound<'_, PyAny>) -> PyResult<Vec<Coord>> {
    let items = v.cast::<PyList>()?;
    let mut coords = Vec::with_capacity(items.len());
    for it in items.iter() {
        if let Ok(s) = it.extract::<String>() {
            coords.push(Coord::Str(s.into()));
        } else {
            coords.push(Coord::Num(it.extract::<f64>()?));
        }
    }
    Ok(coords)
}

fn meta_to_dict<'py>(py: Python<'py>, m: &Meta) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    for (k, v) in m.iter() {
        if k == goofi_core::META_CHANNELS {
            d.set_item(k, axes_to_dict(py, m.channels())?)?;
        } else if !matches!(v, MetaValue::Null) {
            d.set_item(k, pythonize::pythonize(py, v)?)?;
        }
    }
    Ok(d)
}

fn axes_to_dict<'py>(py: Python<'py>, axes: &Axes) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    for (dim, coords) in axes.dims() {
        let list = PyList::empty(py);
        for c in coords {
            match c {
                Coord::Num(n) => list.append(*n)?,
                Coord::Str(s) => list.append(s.as_ref())?,
            }
        }
        d.set_item(dim, list)?;
    }
    Ok(d)
}

/// An array frame as a numpy `<f4` array over its own samples, which the array keeps.
pub fn array<'py>(py: Python<'py>, frame: &CoreData) -> PyResult<Bound<'py, PyAny>> {
    py.import("numpy")?.getattr("asarray")?.call1((Py::new(py, Data { inner: frame.clone() })?,))
}
