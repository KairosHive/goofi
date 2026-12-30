//! `goofi.Data` — the Python view of `goofi_core::Data`.

use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyList};

use goofi_core::view::Reducible;
use goofi_core::{cast_to_f32, resolve_axis, Axes, Axis, Coord, Data as CoreData, Meta, MetaValue, SrcDtype, Value};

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

    /// The array as a fresh numpy `<f4` array of the stored shape; a texture frame as its `Texture`.
    #[getter]
    fn data<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        match self.inner.value() {
            Value::Array(store) => numpy_f32(py, store.shape(), store.as_bytes()),
            Value::Texture(_) => Ok(Bound::new(py, crate::texture::Texture { frame: self.inner.clone() })?.into_any()),
            _ => Err(pyo3::exceptions::PyTypeError::new_err("Data is not an array")),
        }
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
    let (_src, shape, bytes) = array_to_f32(py, v)?;
    CoreData::array_f32(shape, bytes, meta.unwrap_or_default()).map_err(pyo3::exceptions::PyValueError::new_err)
}

/// `np.ascontiguousarray(array)` → `(source dtype, shape, f32 bytes)`, the one numpy→f32 funnel.
pub(crate) fn array_to_f32(
    py: Python<'_>,
    array: &Bound<'_, PyAny>,
) -> PyResult<(SrcDtype, Vec<usize>, Vec<u8>)> {
    let np = py.import("numpy")?;
    let arr = np.getattr("ascontiguousarray")?.call1((array,))?;
    let dtype_str: String = arr.getattr("dtype")?.getattr("str")?.extract()?;
    let shape: Vec<usize> = arr.getattr("shape")?.extract()?;
    let raw: Vec<u8> = arr.call_method0("tobytes")?.extract()?;
    let src = SrcDtype::from_numpy_typestr(&dtype_str)
        .ok_or_else(|| pyo3::exceptions::PyValueError::new_err(format!("unsupported dtype {dtype_str}")))?;
    let bytes = cast_to_f32(src, &raw).map_err(pyo3::exceptions::PyValueError::new_err)?;
    Ok((src, shape, bytes))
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

/// `bytes` as a fresh numpy `<f4` array of `shape`.
pub fn numpy_f32<'py>(py: Python<'py>, shape: &[usize], bytes: &[u8]) -> PyResult<Bound<'py, PyAny>> {
    let flat = py.import("numpy")?.getattr("frombuffer")?.call1((PyBytes::new(py, bytes), "<f4"))?;
    flat.call_method1("reshape", (shape.to_vec(),))
}
