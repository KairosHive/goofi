//! The shared data vocabulary: `Data` — an immutable `Arc`-backed value (array, string or table)
//! plus a `Meta` sidecar. Every array is f32; `shape`/`dtype` are derived, never stored.

use std::collections::BTreeMap;
use std::sync::Arc;

use indexmap::IndexMap;

pub mod variables;
pub mod view;
pub mod control;
pub mod node;
pub mod ease;
pub mod normalize;
pub mod path;
pub mod probe;
pub mod reduce;
pub mod scale;
pub mod record;
pub mod replay;
pub mod stream;
pub mod texture;

pub use indexmap;
pub use stream::Stream;

/// An ingest-only source dtype, used to cast a foreign array to f32; never stored on a `Data`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum SrcDtype {
    F16,
    F32,
    F64,
    I8,
    I16,
    I32,
    I64,
    U8,
    U16,
    U32,
    U64,
    Bool,
}

impl SrcDtype {
    pub fn itemsize(self) -> usize {
        match self {
            SrcDtype::Bool | SrcDtype::I8 | SrcDtype::U8 => 1,
            SrcDtype::F16 | SrcDtype::I16 | SrcDtype::U16 => 2,
            SrcDtype::F32 | SrcDtype::I32 | SrcDtype::U32 => 4,
            SrcDtype::F64 | SrcDtype::I64 | SrcDtype::U64 => 8,
        }
    }

    pub fn numpy_name(self) -> &'static str {
        match self {
            SrcDtype::F16 => "float16",
            SrcDtype::F32 => "float32",
            SrcDtype::F64 => "float64",
            SrcDtype::I8 => "int8",
            SrcDtype::I16 => "int16",
            SrcDtype::I32 => "int32",
            SrcDtype::I64 => "int64",
            SrcDtype::U8 => "uint8",
            SrcDtype::U16 => "uint16",
            SrcDtype::U32 => "uint32",
            SrcDtype::U64 => "uint64",
            SrcDtype::Bool => "bool",
        }
    }

    /// Parse a numpy typestring (`<f4`, `|u1`, `=i8`, …). Big-endian (`>`) rejected.
    pub fn from_numpy_typestr(s: &str) -> Option<SrcDtype> {
        let core = match s.as_bytes().first() {
            Some(b'<') | Some(b'=') | Some(b'|') => &s[1..],
            Some(b'>') => return None,
            _ => s,
        };
        Some(match core {
            "f2" => SrcDtype::F16,
            "f4" => SrcDtype::F32,
            "f8" => SrcDtype::F64,
            "i1" => SrcDtype::I8,
            "i2" => SrcDtype::I16,
            "i4" => SrcDtype::I32,
            "i8" => SrcDtype::I64,
            "u1" => SrcDtype::U8,
            "u2" => SrcDtype::U16,
            "u4" => SrcDtype::U32,
            "u8" => SrcDtype::U64,
            "b1" => SrcDtype::Bool,
            _ => return None,
        })
    }

    fn read_f32(self, b: &[u8], i: usize) -> f32 {
        let sz = self.itemsize();
        let s = &b[i * sz..i * sz + sz];
        match self {
            SrcDtype::F32 => f32::from_le_bytes(s.try_into().unwrap()),
            SrcDtype::F64 => f64::from_le_bytes(s.try_into().unwrap()) as f32,
            SrcDtype::F16 => f16_to_f32(u16::from_le_bytes(s.try_into().unwrap())),
            SrcDtype::I8 => s[0] as i8 as f32,
            SrcDtype::I16 => i16::from_le_bytes(s.try_into().unwrap()) as f32,
            SrcDtype::I32 => i32::from_le_bytes(s.try_into().unwrap()) as f32,
            SrcDtype::I64 => i64::from_le_bytes(s.try_into().unwrap()) as f32,
            SrcDtype::U8 | SrcDtype::Bool => s[0] as f32,
            SrcDtype::U16 => u16::from_le_bytes(s.try_into().unwrap()) as f32,
            SrcDtype::U32 => u32::from_le_bytes(s.try_into().unwrap()) as f32,
            SrcDtype::U64 => u64::from_le_bytes(s.try_into().unwrap()) as f32,
        }
    }
}

fn f16_to_f32(bits: u16) -> f32 {
    let sign = (bits >> 15) & 1;
    let exp = ((bits >> 10) & 0x1f) as i32;
    let frac = (bits & 0x3ff) as f32;
    let val = if exp == 0 {
        frac * (2f32).powi(-24) // subnormal / zero
    } else if exp == 0x1f {
        if frac == 0.0 { f32::INFINITY } else { f32::NAN }
    } else {
        (1.0 + frac / 1024.0) * (2f32).powi(exp - 15)
    };
    if sign == 1 { -val } else { val }
}

/// `{prefix}{n}` for the first `n` from `start` that `taken` does not hold.
pub fn fresh_name(prefix: &str, start: usize, taken: impl Fn(&str) -> bool) -> String {
    (start..).map(|n| format!("{prefix}{n}")).find(|c| !taken(c)).expect("an unbounded counter finds a free name")
}

/// Reinterpret a foreign little-endian buffer as f32 LE bytes.
pub fn cast_to_f32(src: SrcDtype, bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = vec![0; bytes.len() / src.itemsize() * 4];
    cast_into(src, bytes, &mut out)?;
    Ok(out)
}

/// [`cast_to_f32`] into `out`, which holds four bytes for each value of `bytes`: the one pass
/// that brings foreign samples into a frame's own memory.
pub fn cast_into(src: SrcDtype, bytes: &[u8], out: &mut [u8]) -> Result<(), String> {
    let sz = src.itemsize();
    if !bytes.len().is_multiple_of(sz) || out.len() != bytes.len() / sz * 4 {
        return Err(format!("invalid Data: buffer length {} is not a multiple of {sz}-byte {src:?}", bytes.len()));
    }
    if src == SrcDtype::F32 {
        out.copy_from_slice(bytes);
        return Ok(());
    }
    for (i, value) in out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        *value = src.read_f32(bytes, i).to_le_bytes();
    }
    Ok(())
}

/// Warn once per source dtype that `slot`'s output was cast to f32.
pub fn warn_cast_once(warned: &mut std::collections::HashSet<SrcDtype>, slot: &str, src: SrcDtype) {
    if src == SrcDtype::F32 || !warned.insert(src) {
        return;
    }
    eprintln!(
        "warning: node output slot `{slot}` produced {} — cast to float32 (further {} casts suppressed)",
        src.numpy_name(),
        src.numpy_name(),
    );
}

/// The memory a frame's bytes lie in: the heap's, a segment `goofi_transport` maps, or a buffer
/// the graphics device wrote.
pub trait Memory: std::any::Any + Send + Sync {
    fn bytes(&self) -> &[u8];
}

impl Memory for Vec<u8> {
    fn bytes(&self) -> &[u8] {
        self
    }
}

/// Where a sender says a frame is, or its bytes lie, for the receiver of a [`Carrier`] to read
/// there.
pub type Place = [u8; 24];

/// How a frame crosses a boundary without its bytes: the sender says where it is, and the
/// receiver reads it there. A boundary inside one process hands the frame over whole; one
/// between processes places an array's samples or a texture's pixels, and `goofi_transport`
/// decides which, by how long they are. The default is neither: every byte is sent.
pub trait Carrier: Send + Sync {
    /// Where the receiver takes `frame` as it is; `None` to send it in its parts.
    fn hand(&self, _frame: &Data) -> Option<Place> {
        None
    }
    /// The frame a sender handed over.
    fn take(&self, _place: &Place) -> Result<Data, String> {
        Err("a frame handed over, read where nothing holds it".into())
    }
    /// Where the bytes of `store` lie for the receiver; `None` to send the bytes themselves.
    fn place(&self, _store: &Store) -> Option<Place> {
        None
    }
    /// The memory a sender placed `len` bytes of a frame in, and where in it they start.
    fn open(&self, _place: &Place, _len: usize) -> Result<(Arc<dyn Memory>, usize), String> {
        Err("a frame that names shared memory, read where there is none".into())
    }
    /// A call and its answer are read: let go of what was held for them.
    fn done(&self) {}
}

/// The boundary with no memory in common, a file or a socket: every byte is sent.
pub struct Copied;

impl Carrier for Copied {}

/// The boundary inside one process: a frame of any kind crosses as itself, which its receiver
/// shares. It holds what a call and its answer handed over until the call is [`done`].
///
/// [`done`]: Carrier::done
#[derive(Default)]
pub struct Local(std::sync::Mutex<Vec<Data>>);

impl Local {
    fn held(&self) -> std::sync::MutexGuard<'_, Vec<Data>> {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl Carrier for Local {
    fn hand(&self, frame: &Data) -> Option<Place> {
        let mut held = self.held();
        held.push(frame.clone());
        let mut place = Place::default();
        place[..8].copy_from_slice(&(held.len() as u64 - 1).to_le_bytes());
        Some(place)
    }
    fn take(&self, place: &Place) -> Result<Data, String> {
        let index = u64::from_le_bytes(place[..8].try_into().expect("eight bytes")) as usize;
        self.held().get(index).cloned().ok_or_else(|| "a frame that its call did not hand over".into())
    }
    fn done(&self) {
        self.held().clear();
    }
}

/// The bytes of an array or of a texture, a RANGE of `Arc`-shared memory: fan-out is a refcount
/// bump, numpy aliases it, and a frame decoded off a wire views the bytes it arrived in.
#[derive(Clone)]
pub struct Store {
    memory: Arc<dyn Memory>,
    at: std::ops::Range<usize>,
    /// The same bytes where another process maps them, or `None` when no such memory was to
    /// be had: made by the first boundary that sends them so, and read by every later one.
    twin: std::sync::OnceLock<Option<Arc<dyn Memory>>>,
}

impl Store {
    /// The bytes at `at` of `memory`, the rest of which is the wire around them; `None` where the
    /// memory ends before them.
    pub fn view(memory: Arc<dyn Memory>, at: std::ops::Range<usize>) -> Option<Store> {
        memory.bytes().get(at.clone())?;
        Some(Store { memory, at, twin: std::sync::OnceLock::new() })
    }
    /// The memory the bytes lie in, and where in it.
    pub fn memory(&self) -> (&Arc<dyn Memory>, std::ops::Range<usize>) {
        (&self.memory, self.at.clone())
    }
    /// The bytes in memory another process maps: `make`s, the first time it is asked.
    pub fn twin(&self, make: impl FnOnce() -> Option<Arc<dyn Memory>>) -> Option<&Arc<dyn Memory>> {
        self.twin.get_or_init(make).as_ref()
    }
}

impl std::ops::Deref for Store {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.memory.bytes()[self.at.clone()]
    }
}

impl From<Vec<u8>> for Store {
    fn from(bytes: Vec<u8>) -> Store {
        let at = 0..bytes.len();
        Store { memory: Arc::new(bytes), at, twin: std::sync::OnceLock::new() }
    }
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} bytes", self.at.len())
    }
}

/// A row-major, contiguous f32 LE array.
#[derive(Clone, Debug)]
pub struct ArrayStore {
    shape: Vec<usize>,
    samples: Store, // `samples.len() == nelem * 4`
}

impl ArrayStore {
    /// The bytes the samples are.
    pub fn store(&self) -> &Store {
        &self.samples
    }
    pub fn shape(&self) -> &[usize] {
        &self.shape
    }
    pub fn as_bytes(&self) -> &[u8] {
        &self.samples
    }
    /// The samples, each a little-endian f32.
    pub fn values(&self) -> impl Iterator<Item = f32> + '_ {
        self.as_bytes().as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b))
    }
    /// The least and the greatest of the finite samples; `None` where no sample is finite. They
    /// are compared as whole numbers in the floats' own order, which a processor does on many
    /// samples at once and does not on floats: a picture is millions of them.
    pub fn range(&self) -> Option<(f32, f32)> {
        // Its own inverse.
        let order = |bits: i32| bits ^ ((bits >> 31) as u32 >> 1) as i32;
        let (lo, hi) = self.values().fold((i32::MAX, i32::MIN), |(lo, hi), v| match v.is_finite() {
            true => (lo.min(order(v.to_bits() as i32)), hi.max(order(v.to_bits() as i32))),
            false => (lo, hi),
        });
        (lo <= hi).then(|| (f32::from_bits(order(lo) as u32), f32::from_bits(order(hi) as u32)))
    }
    pub fn ndim(&self) -> usize {
        self.shape.len()
    }
}

/// A per-axis coordinate label (electrode name, frequency, time, …).
#[derive(Clone, Debug, PartialEq)]
pub enum Coord {
    Num(f64),
    Str(Arc<str>),
}

/// Labels for one array dimension; `coords`, when present, has one entry per index along it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Axis {
    pub coords: Option<Arc<[Coord]>>,
}

impl Axis {
    pub fn coords(c: impl Into<Arc<[Coord]>>) -> Axis {
        Axis { coords: Some(c.into()) }
    }
    pub fn is_empty(&self) -> bool {
        self.coords.is_none()
    }
}

/// Array rank is a u8 on the wire, so no dimension at or above this bound can carry labels.
pub const MAX_RANK: usize = 256;

/// Positional per-dimension labels; trailing unlabeled dimensions may be omitted (`len <= ndim`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Axes(pub Vec<Axis>);

impl Axes {
    pub fn new() -> Axes {
        Axes(Vec::new())
    }
    /// The ONE wire spelling of positional axes: a `dimN` key per labeled dimension. Every
    /// projection (msgpack, Python dict, JSON) maps these pairs into its own value type.
    pub fn dims(&self) -> impl Iterator<Item = (String, &[Coord])> {
        self.0
            .iter()
            .enumerate()
            .filter_map(|(i, a)| Some((format!("dim{i}"), &**a.coords.as_ref()?)))
    }
    pub fn get(&self, dim: usize) -> Option<&Axis> {
        self.0.get(dim)
    }
    /// Set dimension `dim` to `axis`, padding intermediate dimensions with empty axes.
    pub fn with(mut self, dim: usize, axis: Axis) -> Axes {
        if self.0.len() <= dim {
            self.0.resize(dim + 1, Axis::default());
        }
        self.0[dim] = axis;
        self
    }
    /// `with` for a `dim` read off a wire: `None` when no array can have that dimension.
    pub fn with_checked(self, dim: usize, axis: Axis) -> Option<Axes> {
        (dim < MAX_RANK).then(|| self.with(dim, axis))
    }

    /// Subset dimension `dim`'s coords to `indices`; a missing index is skipped.
    pub fn sliced(&self, dim: usize, indices: &[usize]) -> Axes {
        let mut v = self.0.clone();
        if let Some(a) = v.get_mut(dim) {
            if let Some(c) = &a.coords {
                let picked: Vec<Coord> = indices.iter().filter_map(|&i| c.get(i).cloned()).collect();
                a.coords = Some(picked.into());
            }
        }
        Axes(v)
    }
}

/// A meta value. serde is `untagged`, so a value serializes as itself; `Bytes`/`Axes` are skipped
/// because pymod maps `channels` with its own `{dimN:[…]}` form and the untagged list/bytes clash.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
pub enum MetaValue {
    Null,
    Bool(bool),
    Int(i64),
    Uint(u64),
    Float(f64),
    Str(String),
    List(Vec<MetaValue>),
    Map(BTreeMap<String, MetaValue>),
    #[serde(skip)]
    Bytes(Vec<u8>),
    #[serde(skip)]
    Axes(Axes),
}

/// Reserved builtin meta keys — always present in a [`Meta`], `Null`/empty when unset.
pub const META_SFREQ: &str = "sfreq";
pub const META_UFREQ: &str = "ufreq";
/// Patch seconds when the run that made the frame began, and when the frame left the node.
pub const META_PROCSTART: &str = "procstart";
pub const META_PROCEND: &str = "procend";
pub const META_INDEX: &str = "index";
/// The node that made the frame, as its uid's hex, and the output it left by: what a consumer
/// copies into its own `source`, and what a recording or a viewer has of where a frame came from.
pub const META_NODE: &str = "node";
pub const META_SLOT: &str = "slot";
/// The frames this frame was made from: per input slot, the frame the node held there as it ran,
/// each as `node`, `slot`, `index`, `procstart` and `procend` — the immediate inputs, and nothing
/// behind them. Unset for a frame made from no input.
pub const META_SOURCE: &str = "source";

/// One run's stamps, the same on every frame it emits: the patch seconds it began and ended at,
/// the node's count of emits (a gap means a frame was LOST) and its measured rate.
pub struct Run {
    pub procstart: f64,
    pub procend: f64,
    pub index: u64,
    pub ufreq: Option<f64>,
}
pub const META_CHANNELS: &str = "channels";
/// How far a DERIVED timeline stands ahead of patch time, in seconds, as the engine last measured
/// it. Only an engine that counts rather than reads sets it.
pub const META_DRIFT: &str = "drift";
pub const META_REDUCED: &str = "reduced";
const BUILTIN_KEYS: [&str; 10] =
    [META_SFREQ, META_UFREQ, META_PROCSTART, META_PROCEND, META_INDEX, META_NODE, META_SLOT, META_SOURCE, META_CHANNELS, META_REDUCED];

static EMPTY_AXES: Axes = Axes(Vec::new());

/// A `Data`'s metadata sidecar: an insertion-ordered map with the builtin keys always present.
#[derive(Clone, Debug)]
pub struct Meta(IndexMap<String, MetaValue>);

impl Default for Meta {
    fn default() -> Meta {
        Meta::new()
    }
}

impl Meta {
    /// A meta with the builtin keys present but unset (`Null`, empty channels).
    pub fn new() -> Meta {
        let mut m: IndexMap<String, MetaValue> = BUILTIN_KEYS.iter().map(|k| (k.to_string(), MetaValue::Null)).collect();
        m.insert(META_CHANNELS.to_string(), MetaValue::Axes(Axes::new()));
        Meta(m)
    }

    /// The value at `key`, or `None` if absent OR present-but-`Null` (an unset builtin).
    pub fn get(&self, key: &str) -> Option<&MetaValue> {
        self.0.get(key).filter(|v| !matches!(v, MetaValue::Null))
    }
    pub fn set(&mut self, key: impl Into<String>, v: MetaValue) {
        self.0.insert(key.into(), v);
    }
    /// Iterate ALL entries, `Null` builtins included.
    pub fn iter(&self) -> impl Iterator<Item = (&String, &MetaValue)> {
        self.0.iter()
    }

    pub fn sfreq(&self) -> Option<f64> {
        as_f64(self.0.get(META_SFREQ))
    }
    pub fn set_sfreq(&mut self, v: Option<f64>) {
        self.set(META_SFREQ, v.map_or(MetaValue::Null, MetaValue::Float));
    }
    pub fn ufreq(&self) -> Option<f64> {
        as_f64(self.0.get(META_UFREQ))
    }
    /// Patch seconds when the run that made this frame began.
    pub fn procstart(&self) -> Option<f64> {
        as_f64(self.0.get(META_PROCSTART))
    }
    pub fn set_procstart(&mut self, v: Option<f64>) {
        self.set(META_PROCSTART, v.map_or(MetaValue::Null, MetaValue::Float));
    }
    /// Patch seconds when this frame left its node.
    pub fn procend(&self) -> Option<f64> {
        as_f64(self.0.get(META_PROCEND))
    }
    pub fn set_procend(&mut self, v: Option<f64>) {
        self.set(META_PROCEND, v.map_or(MetaValue::Null, MetaValue::Float));
    }
    pub fn index(&self) -> Option<u64> {
        match self.0.get(META_INDEX) {
            Some(MetaValue::Uint(u)) => Some(*u),
            Some(MetaValue::Int(i)) if *i >= 0 => Some(*i as u64),
            _ => None,
        }
    }
    /// The node and the output this frame left by, once an engine stamped it.
    pub fn origin(&self) -> Option<(&str, &str)> {
        match (self.0.get(META_NODE), self.0.get(META_SLOT)) {
            (Some(MetaValue::Str(node)), Some(MetaValue::Str(slot))) => Some((node, slot)),
            _ => None,
        }
    }
    /// The frames this frame was made from, by input slot; see [`META_SOURCE`].
    pub fn source(&self) -> Option<&BTreeMap<String, MetaValue>> {
        match self.0.get(META_SOURCE) {
            Some(MetaValue::Map(m)) => Some(m),
            _ => None,
        }
    }
    pub fn set_index(&mut self, v: Option<u64>) {
        self.set(META_INDEX, v.map_or(MetaValue::Null, MetaValue::Uint));
    }
    pub fn channels(&self) -> &Axes {
        match self.0.get(META_CHANNELS) {
            Some(MetaValue::Axes(a)) => a,
            _ => &EMPTY_AXES,
        }
    }
    pub fn set_channels(&mut self, ch: Axes) {
        self.set(META_CHANNELS, MetaValue::Axes(ch));
    }
    pub fn reduced(&self) -> Option<&MetaValue> {
        self.get(META_REDUCED)
    }
    pub fn set_reduced(&mut self, v: Option<MetaValue>) {
        self.set(META_REDUCED, v.unwrap_or(MetaValue::Null));
    }

    pub fn with_sfreq(mut self, v: Option<f64>) -> Meta {
        self.set_sfreq(v);
        self
    }
    pub fn with_index(mut self, v: Option<u64>) -> Meta {
        self.set_index(v);
        self
    }
    pub fn with_channels(mut self, ch: Axes) -> Meta {
        self.set_channels(ch);
        self
    }

    /// An axis removed takes its labels, and the rate goes with it when the axis was the last.
    pub fn drop_axis(&self, dim: usize, ndim: usize) -> Meta {
        let mut axes = self.channels().0.clone();
        if dim < axes.len() {
            axes.remove(dim);
        }
        let m = self.clone().with_channels(Axes(axes));
        if dim + 1 == ndim {
            m.with_sfreq(None)
        } else {
            m
        }
    }

    /// An axis subset keeps the selected labels, in the selected order.
    pub fn keep(&self, dim: usize, indices: &[usize]) -> Meta {
        self.clone().with_channels(self.channels().sliced(dim, indices))
    }

    /// A joined axis keeps its labels only while EVERY input carries them, in wire order: one
    /// unlabeled input leaves the axis unlabeled, because a join never invents a name.
    pub fn concat(&self, others: &[&Meta], dim: usize) -> Meta {
        let mut coords = Vec::new();
        for m in std::iter::once(self).chain(others.iter().copied()) {
            match m.channels().get(dim).and_then(|a| a.coords.as_ref()) {
                Some(c) => coords.extend(c.iter().cloned()),
                None => return self.clone().with_channels(self.channels().clone().with(dim, Axis::default())),
            }
        }
        self.clone().with_channels(self.channels().clone().with(dim, Axis::coords(coords)))
    }

    /// A new axis, labeled only where the caller can name every entry; it takes the rate away
    /// when it lands last, because the rate belongs to the time axis.
    pub fn insert_axis(&self, dim: usize, axis: Axis, ndim: usize) -> Meta {
        let mut axes = self.channels().0.clone();
        if axes.len() < dim {
            axes.resize(dim, Axis::default());
        }
        axes.insert(dim, axis);
        let m = self.clone().with_channels(Axes(axes));
        if dim == ndim {
            m.with_sfreq(None)
        } else {
            m
        }
    }
}

/// Coerce a meta value to f64 — a wire round-trip may deliver an integer for a rate.
fn as_f64(v: Option<&MetaValue>) -> Option<f64> {
    match v {
        Some(MetaValue::Float(f)) => Some(*f),
        Some(MetaValue::Int(i)) => Some(*i as f64),
        Some(MetaValue::Uint(u)) => Some(*u as f64),
        _ => None,
    }
}

#[derive(Clone, Debug)]
pub enum Value {
    Texture(Arc<texture::Texture>),
    Array(ArrayStore),
    Str(Arc<str>),
    Table(Arc<IndexMap<String, Data>>),
    /// A value as a function of the patch time: a compiled expression of `t`, marshaled, that the
    /// reader runs through the evaluator at the instant it reads. Its constants are its own.
    Functional(Arc<[u8]>),
}

/// Two values are equal when they say the same thing; a texture or a table only when it is one.
impl PartialEq for Value {
    fn eq(&self, other: &Value) -> bool {
        match (self, other) {
            (Value::Array(a), Value::Array(b)) => a.shape() == b.shape() && a.as_bytes() == b.as_bytes(),
            (Value::Str(a), Value::Str(b)) => a == b,
            (Value::Table(a), Value::Table(b)) => Arc::ptr_eq(a, b),
            (Value::Texture(a), Value::Texture(b)) => Arc::ptr_eq(a, b),
            (Value::Functional(a), Value::Functional(b)) => a == b,
            _ => false,
        }
    }
}

/// The GOOF dtype tag bytes by name: a frame's sixth byte indexes this table.
pub const DTYPE_NAMES: [&str; 5] = ["ARRAY", "STRING", "TABLE", "TEXTURE", "FUNCTIONAL"];

impl Value {
    /// The GOOF dtype tag byte, an index into [`DTYPE_NAMES`].
    pub fn dtype_tag(&self) -> u8 {
        match self {
            Value::Array(_) => 0,
            Value::Str(_) => 1,
            Value::Table(_) => 2,
            Value::Texture(_) => 3,
            Value::Functional(_) => 4,
        }
    }

    /// The name of the kind: `ARRAY`, `STRING`, `TABLE`, `TEXTURE` or `FUNCTIONAL`.
    pub fn dtype_name(&self) -> &'static str {
        DTYPE_NAMES[usize::from(self.dtype_tag())]
    }
}

#[derive(Debug)]
pub struct DataInner {
    pub value: Value,
    pub meta: Meta,
}

/// The immutable, cheaply-cloneable unit of dataflow.
#[derive(Clone, Debug)]
pub struct Data(Arc<DataInner>);

/// How this build lays out what crosses to a native node as a Rust value: the size and the
/// alignment of each type a frame is made of, folded into one number. The program and the
/// runtime library are two builds of this crate, and a node is loaded only where both have the
/// same number. Equal numbers do not prove an equal order inside another crate's type.
pub const LAYOUT: u64 = {
    macro_rules! laid {
        ($($of:ty),*) => { [$(size_of::<$of>(), align_of::<$of>()),*] };
    }
    let laid = laid!(DataInner, Value, ArrayStore, Meta, MetaValue, Axis, Coord, texture::Texture, IndexMap<String, Data>, Local);
    let (mut folded, mut at) = (0xcbf2_9ce4_8422_2325_u64, 0);
    while at < laid.len() {
        folded = (folded ^ laid[at] as u64).wrapping_mul(0x0100_0000_01b3);
        at += 1;
    }
    folded
};

/// Equal by VALUE, the stamps aside: what a variable asks when a write arrives.
impl PartialEq for Data {
    fn eq(&self, other: &Data) -> bool {
        self.same(other) || self.0.value == other.0.value
    }
}

/// Non-array frames report an empty shape.
impl crate::view::Reducible for Data {
    fn dtype_tag(&self) -> u8 {
        self.0.value.dtype_tag()
    }
    fn shape(&self) -> &[usize] {
        match &self.0.value {
            Value::Array(s) => s.shape(),
            _ => &[],
        }
    }
}

impl Data {
    pub fn texture(texture: texture::Texture, meta: Meta) -> Result<Data, String> {
        texture.validate()?;
        Ok(Data::of(Value::Texture(Arc::new(texture)), meta))
    }

    pub fn value(&self) -> &Value {
        &self.0.value
    }
    /// The same value under `meta`. A texture or a table is shared, never copied.
    pub fn with_meta(&self, meta: Meta) -> Data {
        Data::of(self.0.value.clone(), meta)
    }
    /// Whether the two are ONE frame — the same allocation, not two that say the same thing.
    pub fn same(&self, other: &Data) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
    pub fn meta(&self) -> &Meta {
        &self.0.meta
    }
    pub fn dtype_tag(&self) -> u8 {
        self.0.value.dtype_tag()
    }


    /// A pre-normalized array `Data` (caller guarantees the invariants).
    pub fn array(store: ArrayStore, meta: Meta) -> Data {
        Data::of(Value::Array(store), meta)
    }

    fn of(value: Value, meta: Meta) -> Data {
        Data(Arc::new(DataInner { value, meta }))
    }

    /// A copy with the engine-owned stamps on — overwritten, never inherited: the run's, where
    /// the frame left by, its `source` (`Null` for a frame made from no input) and no `drift`,
    /// which only a counting engine's record carries.
    pub fn with_stamps(&self, run: &Run, node: &str, slot: &str, source: MetaValue) -> Data {
        let mut meta = self.0.meta.clone();
        meta.set_procstart(Some(run.procstart));
        meta.set_procend(Some(run.procend));
        meta.set_index(Some(run.index));
        meta.set(META_UFREQ, run.ufreq.map_or(MetaValue::Null, MetaValue::Float));
        meta.0.shift_remove(META_DRIFT);
        meta.set(META_NODE, MetaValue::Str(node.to_string()));
        meta.set(META_SLOT, MetaValue::Str(slot.to_string()));
        meta.set(META_SOURCE, source);
        Data::of(self.0.value.clone(), meta)
    }

    pub fn string(s: impl Into<Arc<str>>, meta: Meta) -> Data {
        Data::of(Value::Str(s.into()), meta)
    }

    pub fn table(map: IndexMap<String, Data>, meta: Meta) -> Data {
        Data::of(Value::Table(Arc::new(map)), meta)
    }

    /// A functional: the marshaled code of a compiled expression of `t`.
    pub fn functional(code: impl Into<Arc<[u8]>>, meta: Meta) -> Data {
        Data::of(Value::Functional(code.into()), meta)
    }

    /// The code a functional carries, if this is one.
    pub fn as_functional(&self) -> Option<&[u8]> {
        match &self.0.value {
            Value::Functional(code) => Some(code),
            _ => None,
        }
    }

    /// Build an f32 array `Data`, promoting 0-d to 1-d and validating channel coords.
    pub fn array_f32(shape: Vec<usize>, buf: Vec<u8>, meta: Meta) -> Result<Data, String> {
        Data::array_shared(shape, buf.into(), meta)
    }

    /// An f32 array `Data` over bytes that lie somewhere already, validated as
    /// [`Data::array_f32`] is: what a decoder builds so a frame keeps the bytes it arrived in.
    pub fn array_shared(shape: Vec<usize>, samples: Store, meta: Meta) -> Result<Data, String> {
        // Checked: a garbled shape could otherwise wrap `expect` down onto a short buffer.
        let nelem: usize = shape
            .iter()
            .try_fold(1usize, |a, &d| a.checked_mul(d))
            .ok_or("invalid Data: array element count overflows usize")?;
        let expect = nelem
            .checked_mul(4) // f32 itemsize
            .ok_or("invalid Data: array byte length overflows usize")?;
        if samples.len() != expect {
            return Err(format!("invalid Data: buffer length {} != nelem {nelem} * 4 = {expect}", samples.len()));
        }

        let shape = if shape.is_empty() { vec![1] } else { shape };

        if meta.channels().0.len() > shape.len() {
            return Err(format!("invalid Data: channels has {} axes, exceeds ndim {}", meta.channels().0.len(), shape.len()));
        }
        for (dim, axis) in meta.channels().0.iter().enumerate() {
            if let Some(coords) = &axis.coords {
                if coords.len() != shape[dim] {
                    return Err(format!("invalid Data: channels dim{dim} has {} coords, expected {}", coords.len(), shape[dim]));
                }
            }
        }

        Ok(Data::array(ArrayStore { shape, samples }, meta))
    }

    /// The texture a `TEXTURE` frame holds.
    pub fn as_texture(&self) -> Result<&texture::Texture, String> {
        match &self.0.value {
            Value::Texture(t) => Ok(t),
            _ => Err(format!("expected a texture, got {}", self.value().dtype_name())),
        }
    }

    /// A texture frame as the `[H, W, C]` array of its pixels, stamps kept; any other frame as it is.
    pub fn pixels_as_array(&self) -> Result<Data, String> {
        match &self.0.value {
            Value::Texture(t) => t.pixels()?.to_array(self.0.meta.clone()),
            _ => Ok(self.clone()),
        }
    }

    pub fn as_array(&self) -> Result<&ArrayStore, String> {
        match &self.0.value {
            Value::Texture(_) => Err("expected an array, got a texture".into()),
            Value::Array(a) => Ok(a),
            Value::Str(_) => Err("expected an array, got a string".into()),
            Value::Table(_) => Err("expected an array, got a table".into()),
            Value::Functional(_) => Err("expected an array, got a functional".into()),
        }
    }

    pub fn as_str(&self) -> Result<&str, String> {
        match &self.0.value {
            Value::Texture(_) => Err("expected a string, got a texture".into()),
            Value::Str(s) => Ok(s),
            Value::Array(_) => Err("expected a string, got an array".into()),
            Value::Table(_) => Err("expected a string, got a table".into()),
            Value::Functional(_) => Err("expected a string, got a functional".into()),
        }
    }

    pub fn as_table(&self) -> Result<&IndexMap<String, Data>, String> {
        match &self.0.value {
            Value::Texture(_) => Err("expected a table, got a texture".into()),
            Value::Table(t) => Ok(t),
            Value::Array(_) => Err("expected a table, got an array".into()),
            Value::Str(_) => Err("expected a table, got a string".into()),
            Value::Functional(_) => Err("expected a table, got a functional".into()),
        }
    }

    /// State the rank this node needs and get the array back when it holds.
    pub fn assert_ndims(&self) -> Ndims<'_> {
        Ndims(self)
    }
}

/// A pending claim about a frame's rank; it carries the frame so the error can name the shape.
pub struct Ndims<'a>(&'a Data);

impl<'a> Ndims<'a> {
    fn check(
        self,
        holds: impl Fn(usize) -> bool,
        want: &str,
    ) -> Result<&'a ArrayStore, String> {
        let a = self.0.as_array()?;
        if holds(a.ndim()) {
            Ok(a)
        } else {
            Err(format!("needs {want}, got {:?}", a.shape()))
        }
    }

    pub fn at_least(self, n: usize) -> Result<&'a ArrayStore, String> {
        self.check(|d| d >= n, &format!("at least {n} dimension(s)"))
    }
}

/// Resolve a signed axis against a rank the way numpy does; out of range is an error, never a clamp.
/// Throughout goofi time is the last dimension and channels the second-to-last.
pub fn resolve_axis(axis: i64, ndim: usize) -> Result<usize, String> {
    let n = ndim as i64;
    let resolved = if axis < 0 { n + axis } else { axis };
    if resolved < 0 || resolved >= n {
        return Err(format!("axis {axis} is out of range for {ndim} dimension(s)"));
    }
    Ok(resolved as usize)
}

/// Which of `ndim` axes `spec` names, as comma-separated numbers; empty names `all` of them.
pub fn resolve_axes(spec: &str, ndim: usize, all: &[bool]) -> Result<Vec<bool>, String> {
    let parts: Vec<&str> = spec.split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
    if parts.is_empty() {
        return Ok(all.to_vec());
    }
    let mut over = vec![false; ndim];
    for part in parts {
        let axis: i64 = part.parse().map_err(|_| format!("`axes` takes axis numbers, not `{part}`"))?;
        over[resolve_axis(axis, ndim)?] = true;
    }
    Ok(over)
}

/// Each element's group — its position on the axes NOT in `over`, flattened — and the group count.
pub fn axis_groups(shape: &[usize], over: &[bool]) -> (Vec<usize>, usize) {
    let len: usize = shape.iter().product();
    let strides: Vec<usize> = (0..shape.len()).map(|d| shape[d + 1..].iter().product()).collect();
    let count = (0..shape.len()).filter(|&d| !over[d]).map(|d| shape[d]).product::<usize>().max(1);
    let of = |i: usize| {
        (0..shape.len()).filter(|&d| !over[d]).fold(0, |key, d| key * shape[d] + (i / strides[d]) % shape[d])
    };
    ((0..len).map(of).collect(), count)
}

/// The `Data` kind a slot carries.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum SlotType {
    Array,
    String,
    Table,
    /// Audio-rate planar samples that never cross the wire: an audio output feeds an audio input
    /// in its engine, or an ARRAY input through the engine's tap, and nothing feeds it but audio.
    Audio,
    /// A picture. Between two shader stages it is a GPU texture the plan carries; on a wire it is
    /// a texture frame, which any engine makes and any engine reads.
    Texture,
}

impl SlotType {
    pub const ALL: [SlotType; 5] =
        [SlotType::Array, SlotType::String, SlotType::Table, SlotType::Audio, SlotType::Texture];

    /// Frontend-facing name (`input_slots`/`output_slots` value).
    pub fn name(self) -> &'static str {
        match self {
            SlotType::Array => "ARRAY",
            SlotType::String => "STRING",
            SlotType::Table => "TABLE",
            SlotType::Audio => "AUDIO",
            SlotType::Texture => "TEXTURE",
        }
    }
    /// Whether an output of this kind may feed an input of `into`: the same kind only. A plane
    /// is crossed by a node that declares the foreign kind on an input, never by a bare cable.
    pub fn feeds(self, into: SlotType) -> bool {
        self == into
    }

    /// The engine that alone makes this kind, which never crosses the wire. `None` for a kind
    /// any engine makes.
    pub fn engine_local(self) -> Option<&'static str> {
        match self {
            SlotType::Audio => Some("audio"),
            SlotType::Array | SlotType::String | SlotType::Table | SlotType::Texture => None,
        }
    }

    /// Whether a frame of this kind is a value a param reads. Samples and a picture are not: an
    /// expression reads such an output on its own plane alone.
    pub fn is_value(self) -> bool {
        !matches!(self, SlotType::Audio | SlotType::Texture)
    }

    pub fn from_name(name: &str) -> Option<SlotType> {
        Self::ALL.into_iter().find(|t| t.name() == name)
    }
}

crate::vocabulary! {
/// What four numbers are to their reader: plain, an RGBA colour the inspector picks, or an ADSR
/// envelope (attack, decay and release in seconds, sustain in 0..1) it draws with four knobs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize, ts_rs::TS)]
#[serde(rename_all = "lowercase")]
Face { #[default] Plain => "plain", Color => "color", Envelope => "envelope" }
}

/// The envelope a widget or an attribute is born with: a short pluck, held at full level.
pub const ENVELOPE_BORN: [f64; 4] = [0.01, 0.1, 1.0, 0.3];

impl Face {
    /// The dimensions a face fixes: four for a colour or an envelope; none for plain numbers.
    pub fn dims(self) -> Option<usize> {
        match self {
            Face::Plain => None,
            Face::Color | Face::Envelope => Some(4),
        }
    }
}

/// A typed parameter descriptor; the `common` scheduling group is a RunPolicy, not a `Param`.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Param {
    /// A number, or a vector of them: one value per dimension, inside bounds they all share.
    /// `int` rounds every value; `face` says what four of them are, a colour or an envelope.
    Num {
        value: Vec<f64>,
        vmin: f64,
        vmax: f64,
        int: bool,
        options: Vec<i64>,
        #[serde(default)]
        face: Face,
    },
    Bool {
        value: bool,
    },
    Str {
        value: String,
        options: Option<Vec<String>>,
        /// Whether the UI's ⟳ button makes the node re-enumerate `options` via `on_param_refreshed`.
        refresh: bool,
    },
    /// A request rather than a value: fired by `node param request`, or by a rising edge on the
    /// source driving it. It holds nothing, so every reader below answers `None` for it.
    Pulse,
}

impl Param {
    pub fn float(value: f64, vmin: f64, vmax: f64) -> Param {
        Param::Num { value: vec![value], vmin, vmax, int: false, options: Vec::new(), face: Face::Plain }
    }
    pub fn int(value: i64, vmin: i64, vmax: i64) -> Param {
        Param::Num { value: vec![value as f64], vmin: vmin as f64, vmax: vmax as f64, int: true, options: Vec::new(), face: Face::Plain }
    }
    pub fn boolean(value: bool) -> Param {
        Param::Bool { value }
    }

    /// The first dimension of a number; a bool as 0 or 1.
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Param::Num { value, .. } => value.first().copied(),
            Param::Bool { value } => Some(if *value { 1.0 } else { 0.0 }),
            _ => None,
        }
    }
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Param::Num { value, .. } => value.first().map(|v| v.round() as i64),
            Param::Bool { value } => Some(*value as i64),
            _ => None,
        }
    }
    /// Every dimension of a number.
    pub fn as_vec(&self) -> Option<&[f64]> {
        match self {
            Param::Num { value, .. } => Some(value),
            _ => None,
        }
    }
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Param::Bool { value } => Some(*value),
            _ => None,
        }
    }
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Param::Str { value, .. } => Some(value),
            _ => None,
        }
    }
    /// How many dimensions a number has; one for everything else.
    pub fn dims(&self) -> usize {
        match self {
            Param::Num { value, .. } => value.len().max(1),
            _ => 1,
        }
    }
    /// Dimension `k` as a scalar of this param's kind and bounds — what an element binding is
    /// evaluated against. A scalar is its own one dimension; a colour's element is no colour.
    pub fn dim(&self, k: usize) -> Param {
        match self {
            Param::Num { value, vmin, vmax, int, options, .. } => Param::Num {
                value: vec![value.get(k).copied().unwrap_or(0.0)],
                vmin: *vmin,
                vmax: *vmax,
                int: *int,
                options: options.clone(),
                face: Face::Plain,
            },
            other => other.clone(),
        }
    }
}

/// What a sidecar has already said, key by key, so the next line can be a DELTA against it.
pub type Said = BTreeMap<String, Vec<u8>>;

/// Write the entries of `meta` that MOVED since `said` as a JSON object, and remember them: the
/// reader carries a key forward until a `null` UNSETS it. `procstart` stays out; `t` owns it.
pub fn write_meta_delta(
    out: &mut impl std::io::Write,
    meta: &Meta,
    said: &mut Said,
    scratch: &mut Vec<u8>,
) -> std::io::Result<bool> {
    let mut opened = false;
    for (key, value) in meta.iter() {
        if key == META_PROCSTART || matches!(value, MetaValue::Null) || !in_json(value) {
            continue;
        }
        scratch.clear();
        serde_json::to_writer(&mut *scratch, &MetaValueJson(value))
            .map_err(std::io::Error::other)?;
        if said.get(key).is_some_and(|last| last == scratch) {
            continue;
        }
        out.write_all(if opened { b"," } else { b"{" })?;
        serde_json::to_writer(&mut *out, key).map_err(std::io::Error::other)?;
        out.write_all(b":")?;
        out.write_all(scratch)?;
        opened = true;
        match said.get_mut(key) {
            Some(held) => {
                held.clear();
                held.extend_from_slice(scratch);
            }
            None => {
                said.insert(key.clone(), scratch.clone());
            }
        }
    }
    // A key said before that is now gone, `Null` or unrepresentable: one `null` unsets it.
    let gone: Vec<String> =
        said.keys().filter(|k| meta.get(k).is_none_or(|v| !in_json(v))).cloned().collect();
    for key in gone {
        out.write_all(if opened { b"," } else { b"{" })?;
        serde_json::to_writer(&mut *out, &key).map_err(std::io::Error::other)?;
        out.write_all(b":null")?;
        opened = true;
        said.remove(&key);
    }
    if opened {
        out.write_all(b"}")?;
    }
    Ok(opened)
}

/// A frame's `Meta` as JSON — what a `/data` reply carries. ONE projection, two ways out: a
/// `Value` for a reply, and [`write_meta_delta`] straight to a writer for a sidecar, which is what
/// keeps a per-frame line off the allocator.
pub struct MetaJson<'a>(pub &'a Meta);

impl serde::Serialize for MetaJson<'_> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let kept: Vec<(&String, &MetaValue)> = self.0.iter().filter(|(_, v)| in_json(v)).collect();
        let mut map = s.serialize_map(Some(kept.len()))?;
        for (k, v) in kept {
            map.serialize_entry(k, &MetaValueJson(v))?;
        }
        map.end()
    }
}

struct MetaValueJson<'a>(&'a MetaValue);

/// `Bytes` has no JSON form and an EMPTY `Axes` says nothing, so neither reaches a reader.
fn in_json(v: &MetaValue) -> bool {
    match v {
        MetaValue::Bytes(_) => false,
        MetaValue::Axes(a) => a.dims().next().is_some(),
        _ => true,
    }
}

impl serde::Serialize for MetaValueJson<'_> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::{SerializeMap, SerializeSeq};
        match self.0 {
            MetaValue::Null | MetaValue::Bytes(_) => s.serialize_unit(),
            MetaValue::Bool(b) => s.serialize_bool(*b),
            MetaValue::Int(i) => s.serialize_i64(*i),
            MetaValue::Uint(u) => s.serialize_u64(*u),
            MetaValue::Float(f) => s.serialize_f64(*f),
            MetaValue::Str(v) => s.serialize_str(v),
            MetaValue::List(l) => {
                let kept: Vec<&MetaValue> = l.iter().filter(|v| in_json(v)).collect();
                let mut seq = s.serialize_seq(Some(kept.len()))?;
                for v in kept {
                    seq.serialize_element(&MetaValueJson(v))?;
                }
                seq.end()
            }
            MetaValue::Map(m) => {
                let kept: Vec<(&String, &MetaValue)> = m.iter().filter(|(_, v)| in_json(v)).collect();
                let mut map = s.serialize_map(Some(kept.len()))?;
                for (k, v) in kept {
                    map.serialize_entry(k, &MetaValueJson(v))?;
                }
                map.end()
            }
            MetaValue::Axes(a) => {
                let dims: Vec<(String, &[Coord])> = a.dims().collect();
                let mut map = s.serialize_map(Some(dims.len()))?;
                for (dim, coords) in dims {
                    map.serialize_entry(&dim, &CoordsJson(coords))?;
                }
                map.end()
            }
        }
    }
}

struct CoordsJson<'a>(&'a [Coord]);

impl serde::Serialize for CoordsJson<'_> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeSeq;
        let mut seq = s.serialize_seq(Some(self.0.len()))?;
        for c in self.0 {
            match c {
                Coord::Num(n) => seq.serialize_element(n)?,
                Coord::Str(v) => seq.serialize_element(&**v)?,
            }
        }
        seq.end()
    }
}

/// The `Value` form, for a caller that holds the whole reply in memory.
pub fn meta_json(m: &Meta) -> serde_json::Value {
    serde_json::to_value(MetaJson(m)).unwrap_or(serde_json::Value::Null)
}
