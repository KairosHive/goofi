//! The GOOF binary frame codec: the browser data plane. The child boundary is [`rpc`].
//!
//! Frame: `magic "GOOF" | u8 dtype tag | u32 meta_len | u32 body_len | meta | pad | body`,
//! little-endian. The meta is the typed `Meta` as a msgpack map, its `channels` axes projected
//! beside its keys; what the body says of itself — an array's shape and dtype — is said there
//! alone. The body starts on a four-byte boundary, and an array's head ends on one, so its
//! samples are read where they lie, in every language that reads the frame.


use std::borrow::Cow;

pub mod rpc;
use std::hash::Hasher;
use std::ops::Range;
use std::sync::Arc;

use goofi_core::texture::{PixelFormat, Pixels, Shared, SharedTexel, Texture};
use goofi_core::{Carrier, Coord, Copied, Data, Memory, MetaValue, Place, Store, Value, META_CHANNELS, META_INDEX, META_PROCEND, META_PROCSTART, META_SOURCE, META_UFREQ};
use rmpv::Value as Mp;
use xxhash_rust::xxh3::Xxh3;

pub const MAGIC: &[u8; 4] = b"GOOF";
pub const HEADER_SIZE: usize = 13;

/// The boundary the body and an array's samples start on.
pub const ALIGN: usize = 4;

/// `n` rounded up to the boundary.
pub const fn aligned(n: usize) -> usize {
    n.div_ceil(ALIGN) * ALIGN
}

const PAD: [u8; ALIGN] = [0; ALIGN];

/// Why a value cannot cross as a frame: a count or a length the format has no field wide enough
/// for, or a part serde refused. Every encoder checks its lengths before it puts a byte.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EncodeError {
    TooLong { what: &'static str, len: usize, max: usize },
    Serialize(String),
    /// A frame whose body does not hold what its shape says.
    Invalid(String),
}

impl std::fmt::Display for EncodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EncodeError::TooLong { what, len, max } => write!(f, "{what} of {len} exceeds the wire's {max}"),
            EncodeError::Invalid(why) => write!(f, "{why}"),
            EncodeError::Serialize(why) => write!(f, "does not serialize: {why}"),
        }
    }
}

impl std::error::Error for EncodeError {}

fn u8_of(what: &'static str, n: usize) -> Result<[u8; 1], EncodeError> {
    u8::try_from(n).map(|v| [v]).map_err(|_| EncodeError::TooLong { what, len: n, max: u8::MAX as usize })
}

pub(crate) fn u16_of(what: &'static str, n: usize) -> Result<[u8; 2], EncodeError> {
    u16::try_from(n).map(u16::to_le_bytes).map_err(|_| EncodeError::TooLong { what, len: n, max: u16::MAX as usize })
}

pub(crate) fn u32_of(what: &'static str, n: usize) -> Result<[u8; 4], EncodeError> {
    u32::try_from(n).map(u32::to_le_bytes).map_err(|_| EncodeError::TooLong { what, len: n, max: u32::MAX as usize })
}

pub(crate) fn packed<T: serde::Serialize + ?Sized>(what: &str, value: &T) -> Result<Vec<u8>, EncodeError> {
    rmp_serde::to_vec(value).map_err(|e| EncodeError::Serialize(format!("{what}: {e}")))
}

/// Where an encoder writes. A frame's samples are offered apart from the bytes around them, so
/// a sink that can hand memory on by reference does, and every other sink copies them.
pub trait Out<'a> {
    fn put(&mut self, bytes: &[u8]);
    fn put_samples(&mut self, samples: &'a [u8]) {
        self.put(samples);
    }
}

impl<'a> Out<'a> for Vec<u8> {
    fn put(&mut self, bytes: &[u8]) {
        self.extend_from_slice(bytes);
    }
}

/// A run of bytes that may hand samples on BY REFERENCE: a request crosses the node boundary as
/// these, concatenated, so a big input is never copied into it. Small samples ride the copy.
#[derive(Default)]
pub struct Segments<'a> {
    done: Vec<Cow<'a, [u8]>>,
    head: Vec<u8>,
}

/// Samples below this ride inside the copied run: a segment costs a descriptor and a bounds check.
const SEGMENT_MIN: usize = 4096;

impl<'a> Segments<'a> {
    pub fn finish(mut self) -> Vec<Cow<'a, [u8]>> {
        if !self.head.is_empty() {
            self.done.push(Cow::Owned(std::mem::take(&mut self.head)));
        }
        self.done
    }
}

impl<'a> Out<'a> for Segments<'a> {
    fn put(&mut self, bytes: &[u8]) {
        self.head.extend_from_slice(bytes);
    }
    fn put_samples(&mut self, samples: &'a [u8]) {
        if samples.len() < SEGMENT_MIN {
            return self.put(samples);
        }
        if !self.head.is_empty() {
            self.done.push(Cow::Owned(std::mem::take(&mut self.head)));
        }
        self.done.push(Cow::Borrowed(samples));
    }
}

/// Encode a `Data` into a fresh GOOF frame.
pub fn encode(d: &Data) -> Result<Vec<u8>, EncodeError> {
    let frame = Frame::of(d, &Copied)?;
    let mut out = Vec::with_capacity(frame.len);
    frame.write(&mut out)?;
    Ok(out)
}

/// Set in the tag of an array's or a texture's frame whose body ends in a [`Place`] where its
/// samples or pixels would stand: what a [`Carrier`] with memory in common sends, and no file or
/// socket ever holds.
const PLACED: u8 = 0x40;
/// The tag of a frame that is a [`Place`] alone: where a [`Carrier`] of one process holds the
/// frame itself.
const HANDED_TAG: u8 = 5;

/// A frame ready to write, its every length checked: a frame is never built, then copied, and
/// a length the wire has no field for is refused before the first byte.
pub(crate) struct Frame<'a> {
    tag: u8,
    meta: Vec<u8>,
    body: Body<'a>,
    /// What [`Frame::write`] puts.
    pub(crate) len: usize,
}

impl<'a> Frame<'a> {
    /// `d`'s frame. `carrier` is asked whether the frame crosses whole, a table's fields each
    /// for itself, and else of an array or a texture whether its bytes cross as their place.
    pub(crate) fn of(d: &'a Data, carrier: &dyn Carrier) -> Result<Frame<'a>, EncodeError> {
        if let Some(place) = carrier.hand(d) {
            return Ok(Frame { tag: HANDED_TAG, len: body_at(0) + place.len(), meta: Vec::new(), body: Body::Placed { head: Vec::new(), place } });
        }
        let meta = pack_meta(d)?;
        let body = Body::of(d, carrier)?;
        u32_of("meta", meta.len())?;
        u32_of("body", body.len())?;
        let tag = d.dtype_tag() | if matches!(body, Body::Placed { .. }) { PLACED } else { 0 };
        Ok(Frame { tag, len: body_at(meta.len()) + body.len(), meta, body })
    }

    pub(crate) fn write(self, out: &mut impl Out<'a>) -> Result<(), EncodeError> {
        put_header(out, self.tag, &self.meta, self.body.len())?;
        self.body.write(out)
    }
}

/// The header every frame carries, its packed meta and the pad that brings the body onto the
/// boundary; the lengths are checked before a byte is put.
fn put_header<'a>(out: &mut impl Out<'a>, dtype_tag: u8, meta: &[u8], body_len: usize) -> Result<(), EncodeError> {
    let meta_len = u32_of("meta", meta.len())?;
    let body_len = u32_of("body", body_len)?;
    out.put(MAGIC);
    out.put(&[dtype_tag]);
    out.put(&meta_len);
    out.put(&body_len);
    out.put(meta);
    out.put(&PAD[..aligned(HEADER_SIZE + meta.len()) - (HEADER_SIZE + meta.len())]);
    Ok(())
}

/// Where the body of a frame with a meta of `meta_len` starts.
fn body_at(meta_len: usize) -> usize {
    aligned(HEADER_SIZE + meta_len)
}

/// A frame's body, its every length known.
enum Body<'a> {
    /// What stands before the bytes, [`array_head_bytes`] or [`texture_head_bytes`] or nothing,
    /// then the bytes themselves.
    Whole { head: Vec<u8>, bytes: &'a [u8] },
    /// The same head, then where those bytes lie; or no head, and where the whole frame is held.
    Placed { head: Vec<u8>, place: Place },
    /// Per entry: the key and its length, the value's frame and its length.
    Table { count: [u8; 4], entries: Vec<([u8; 2], &'a str, [u8; 4], Frame<'a>)> },
}

impl<'a> Body<'a> {
    fn of(d: &'a Data, carrier: &dyn Carrier) -> Result<Body<'a>, EncodeError> {
        let stored = |head, store: &'a Store| match carrier.place(store) {
            Some(place) => Body::Placed { head, place },
            None => Body::Whole { head, bytes: store },
        };
        Ok(match d.value() {
            Value::Texture(t) => match &**t {
                Texture::Pixels(p) => stored(texture_head_bytes(t)?, &p.bytes),
                Texture::Shared(_) => Body::Whole { head: texture_head_bytes(t)?, bytes: &[] },
            },
            Value::Array(array) => stored(array_head_bytes(b"<f4", array.shape())?, array.store()),
            Value::Str(s) => Body::Whole { head: Vec::new(), bytes: s.as_bytes() },
            Value::Functional(code) => Body::Whole { head: Vec::new(), bytes: code },
            Value::Table(map) => {
                let mut entries = Vec::with_capacity(map.len());
                for (key, value) in map.iter() {
                    let frame = Frame::of(value, carrier)?;
                    entries.push((u16_of("table key", key.len())?, key.as_str(), u32_of("table value", frame.len)?, frame));
                }
                Body::Table { count: u32_of("table count", map.len())?, entries }
            }
        })
    }

    fn len(&self) -> usize {
        match self {
            Body::Whole { head, bytes } => head.len() + bytes.len(),
            Body::Placed { head, place } => head.len() + place.len(),
            Body::Table { entries, .. } => 4 + entries.iter().map(|(_, key, _, frame)| 2 + key.len() + 4 + frame.len).sum::<usize>(),
        }
    }

    fn write(self, out: &mut impl Out<'a>) -> Result<(), EncodeError> {
        match self {
            Body::Whole { head, bytes } => {
                out.put(&head);
                out.put_samples(bytes);
            }
            Body::Placed { head, place } => {
                out.put(&head);
                out.put(&place);
            }
            Body::Table { count, entries } => {
                out.put(&count);
                for (klen, key, vlen, frame) in entries {
                    out.put(&klen);
                    out.put(key.as_bytes());
                    out.put(&vlen);
                    frame.write(out)?;
                }
            }
        }
        Ok(())
    }
}

/// An 8-bit array frame for the browser hop, where `Data` itself stays f32: the same header and
/// the same meta, with a `|u1` body.
pub fn encode_u8(shape: &[usize], texels: &[u8], meta: &goofi_core::Meta) -> Result<Vec<u8>, EncodeError> {
    encode_u8_with(shape, meta, |out| out.extend_from_slice(texels))
}

/// [`encode_u8`] with the texels written by `fill` straight into the frame, one byte each, after
/// the header: what a reader copying rows off a mapped GPU buffer uses, so the frame is the one
/// copy it makes. A `fill` that writes any other number of bytes than the shape holds is refused.
pub fn encode_u8_with(shape: &[usize], meta: &goofi_core::Meta, fill: impl FnOnce(&mut Vec<u8>)) -> Result<Vec<u8>, EncodeError> {
    let texels = shape.iter().try_fold(1usize, |n, &d| n.checked_mul(d)).ok_or(EncodeError::Invalid("array element count overflows usize".into()))?;
    let head = array_head_bytes(b"|u1", shape)?;
    let meta = pack_array_meta(meta)?;
    let body_len = head.len() + texels;
    let mut out = Vec::with_capacity(body_at(meta.len()) + body_len);
    put_header(&mut out, 0, &meta, body_len)?;
    out.extend_from_slice(&head);
    let at = out.len();
    fill(&mut out);
    if out.len() - at != texels {
        return Err(EncodeError::Invalid(format!("the frame holds {} texels and {} were written", texels, out.len() - at)));
    }
    Ok(out)
}

/// A half-float array frame for a line viewer's hop, where `Data` itself stays f32: the same
/// header and the same meta, with a `<f2` body. `None` for a finite sample beyond a half's range.
pub fn encode_f16(d: &Data) -> Result<Option<Vec<u8>>, EncodeError> {
    let Value::Array(store) = d.value() else { return Ok(None) };
    let mut halves = Vec::with_capacity(store.as_bytes().len() / 2);
    for v in store.values() {
        if v.is_finite() && v.abs() > half::f16::MAX.to_f32() {
            return Ok(None);
        }
        halves.extend_from_slice(&half::f16::from_f32(v).to_le_bytes());
    }
    let mut body = array_head_bytes(b"<f2", store.shape())?;
    body.extend_from_slice(&halves);
    frame(0, pack_array_meta(d.meta())?, body).map(Some)
}

/// The tag of a frame that carries the engine's per-emit stamps alone, with no body: sent when
/// the frame they belong to already reached the viewers, and merged into it there.
pub const STAMPS_TAG: u8 = 0xff;
/// What the engine writes afresh on every emit, and what [`content_hash`] leaves out.
const STAMP_KEYS: [&str; 5] = [META_PROCSTART, META_PROCEND, META_INDEX, META_UFREQ, META_SOURCE];

/// A 64-bit hash of what a frame SAYS: its kind, its body, and its meta without the engine's
/// per-emit stamps. A table's child stamps are part of its body and stay in the hash. xxh3: a
/// frame's samples are megabytes, and this runs once per serve.
pub fn content_hash(d: &Data) -> Result<u64, EncodeError> {
    let mut h = Xxh3::new();
    hash_into(d, &mut h, true)?;
    Ok(h.finish())
}

/// A 64-bit hash of the stamps alone, the other half of [`content_hash`].
pub fn stamp_hash(meta: &goofi_core::Meta) -> Result<u64, EncodeError> {
    let mut h = Xxh3::new();
    h.write(&pack(stamps(meta))?);
    Ok(h.finish())
}

/// [`content_hash`] and [`stamp_hash`] of an encoded frame, read off its bytes, with its meta.
pub fn wire_hashes(frame: &[u8]) -> std::result::Result<(u64, u64, goofi_core::Meta), String> {
    let (tag, meta, body) = split_frame(frame)?;
    let meta = parse_meta(meta)?;
    let mut h = Xxh3::new();
    h.write_u8(tag);
    h.write(&pack(said(&meta, false)).map_err(|e| e.to_string())?);
    h.write(body);
    Ok((h.finish(), stamp_hash(&meta).map_err(|e| e.to_string())?, meta))
}

/// The stamps of `meta` as a frame of their own, under [`STAMPS_TAG`].
pub fn encode_stamps(meta: &goofi_core::Meta) -> Result<Vec<u8>, EncodeError> {
    frame(STAMPS_TAG, pack(stamps(meta))?, Vec::new())
}

fn stamps(meta: &goofi_core::Meta) -> Vec<(Mp, Mp)> {
    carried(meta).into_iter().filter(|(k, _)| k.as_str().is_some_and(|k| STAMP_KEYS.contains(&k))).collect()
}

/// What `meta` says, the stamps only `with_stamps`, and the channels last.
fn said(meta: &goofi_core::Meta, with_stamps: bool) -> Vec<(Mp, Mp)> {
    let mut said: Vec<(Mp, Mp)> = carried(meta).into_iter().filter(|(k, _)| with_stamps || !k.as_str().is_some_and(|k| STAMP_KEYS.contains(&k))).collect();
    // By key, so a frame that sets the same keys in another order says the same thing.
    said.sort_by(|(a, _), (b, _)| a.as_str().cmp(&b.as_str()));
    said.push((Mp::from(META_CHANNELS), channels_to_mp(meta.channels())));
    said
}

fn hash_into(d: &Data, h: &mut Xxh3, root: bool) -> Result<(), EncodeError> {
    h.write_u8(d.dtype_tag());
    h.write(&pack(said(d.meta(), !root))?);
    match d.value() {
        Value::Texture(t) => {
            h.write(&texture_head_bytes(t)?);
            t.pixels().iter().flat_map(|p| p.rows()).for_each(|row| h.write(row));
        }
        Value::Array(store) => {
            h.write_usize(store.shape().len());
            for &dim in store.shape() {
                h.write_usize(dim);
            }
            h.write(store.as_bytes());
        }
        Value::Str(s) => h.write(s.as_bytes()),
        Value::Functional(code) => h.write(code),
        Value::Table(map) => {
            h.write_usize(map.len());
            for (key, value) in map.iter() {
                h.write(key.as_bytes());
                hash_into(value, h, false)?;
            }
        }
    }
    Ok(())
}

/// A whole frame around a packed meta and a body.
fn frame(dtype_tag: u8, meta: Vec<u8>, body: Vec<u8>) -> Result<Vec<u8>, EncodeError> {
    let mut out = Vec::with_capacity(body_at(meta.len()) + body.len());
    put_header(&mut out, dtype_tag, &meta, body.len())?;
    out.extend_from_slice(&body);
    Ok(out)
}

/// `[u8 ndim][u8 dtype_str_len][dtype_str][pad][ndim × u32 shape]`: what stands before an array's
/// samples. The pad brings the shape onto the boundary, so the samples after it start on one too.
fn array_head_bytes(dtype_str: &[u8], shape: &[usize]) -> Result<Vec<u8>, EncodeError> {
    let text = 2 + dtype_str.len();
    let mut out = Vec::with_capacity(aligned(text) + 4 * shape.len());
    out.extend_from_slice(&u8_of("array rank", shape.len())?);
    out.extend_from_slice(&u8_of("dtype string", dtype_str.len())?);
    out.extend_from_slice(dtype_str);
    out.extend_from_slice(&PAD[..aligned(text) - text]);
    for &dim in shape {
        out.extend_from_slice(&u32_of("array dim", dim)?);
    }
    Ok(out)
}

/// `[u32 kind][u32 width][u32 height][u32 pitch]`: what stands before a texture's pixels. The kind
/// is a pixel format's place among them; those after are the texels of a picture in device memory
/// that both ends map, whose head ends in the number of its buffer and has no pixels after it.
fn texture_head_bytes(texture: &Texture) -> Result<Vec<u8>, EncodeError> {
    let place = |at: Option<usize>| at.expect("every kind is listed");
    let (kind, pitch, id) = match texture {
        Texture::Pixels(p) => (place(PixelFormat::ALL.iter().position(|f| *f == p.format)), p.stride, None),
        Texture::Shared(s) => (PixelFormat::ALL.len() + place(SharedTexel::ALL.iter().position(|t| *t == s.texel)), s.pitch as usize, Some(s.id)),
    };
    let (width, height) = texture.size();
    let words = [kind, width as usize, height as usize, pitch].map(|n| u32_of("texture head", n));
    let mut out = Vec::with_capacity(24);
    for word in words {
        out.extend_from_slice(&word?);
    }
    out.extend(id.map(u64::to_le_bytes).into_iter().flatten());
    Ok(out)
}

/// Serialize a `Data`'s `Meta` to the msgpack map used in a GOOF frame: the keys it carries, and
/// its axes as `channels` beside them, where it has an array for them to label.
fn pack_meta(d: &Data) -> Result<Vec<u8>, EncodeError> {
    match d.value() {
        Value::Array(_) => pack_array_meta(d.meta()),
        _ => pack(carried(d.meta())),
    }
}

/// An array frame's meta: what the `Meta` carries, and the axes the wire projects as `channels`.
/// Shared with [`encode_u8`], whose frame has no `Data` to read them off.
fn pack_array_meta(meta: &goofi_core::Meta) -> Result<Vec<u8>, EncodeError> {
    let mut entries = carried(meta);
    entries.push((Mp::from("channels"), channels_to_mp(meta.channels())));
    pack(entries)
}

/// Every key the `Meta` itself carries, unset builtins left out. `channels` is projected beside
/// them; dropping it here is what keeps the map from carrying one key twice.
fn carried(meta: &goofi_core::Meta) -> Vec<(Mp, Mp)> {
    meta.iter()
        .filter(|(k, v)| *k != goofi_core::META_CHANNELS && !matches!(v, MetaValue::Null))
        .map(|(k, v)| (Mp::from(k.as_str()), mv_to_mp(v)))
        .collect()
}

fn pack(entries: Vec<(Mp, Mp)>) -> Result<Vec<u8>, EncodeError> {
    let mut buf = Vec::new();
    rmpv::encode::write_value(&mut buf, &Mp::Map(entries)).map_err(|e| EncodeError::Serialize(format!("meta: {e}")))?;
    Ok(buf)
}

fn channels_to_mp(ch: &goofi_core::Axes) -> Mp {
    // Python-compat: positional axes cross as a dim-keyed dict, and axis names have no wire slot.
    let entries = ch
        .dims()
        .map(|(dim, coords)| (Mp::from(dim), Mp::Array(coords.iter().map(coord_to_mp).collect())))
        .collect();
    Mp::Map(entries)
}

fn coord_to_mp(c: &Coord) -> Mp {
    match c {
        Coord::Num(n) => Mp::from(*n),
        Coord::Str(s) => Mp::from(s.as_ref()),
    }
}

fn mv_to_mp(v: &MetaValue) -> Mp {
    match v {
        MetaValue::Null => Mp::Nil,
        MetaValue::Bool(b) => Mp::from(*b),
        MetaValue::Int(i) => Mp::from(*i),
        MetaValue::Uint(u) => Mp::from(*u),
        MetaValue::Float(f) => Mp::from(*f),
        MetaValue::Str(s) => Mp::from(s.as_str()),
        MetaValue::Bytes(b) => Mp::Binary(b.clone()),
        MetaValue::List(l) => Mp::Array(l.iter().map(mv_to_mp).collect()),
        MetaValue::Map(m) => {
            Mp::Map(m.iter().map(|(k, v)| (Mp::from(k.as_str()), mv_to_mp(v))).collect())
        }
        // `channels` is projected via channels_to_mp, never through here.
        MetaValue::Axes(_) => Mp::Nil,
    }
}

/// Split a frame into `(dtype_tag, meta_bytes, body_bytes)`, validating the header.
pub fn split_frame(frame: &[u8]) -> std::result::Result<(u8, &[u8], &[u8]), String> {
    let (tag, meta, body) = split_at(frame)?;
    Ok((tag, &frame[meta], &frame[body]))
}

/// The header's answer as RANGES of `frame`, so a decoder can view the bytes rather than copy them.
fn split_at(frame: &[u8]) -> std::result::Result<(u8, Range<usize>, Range<usize>), String> {
    if frame.len() < HEADER_SIZE {
        return Err(format!("frame too small: {} bytes", frame.len()));
    }
    if &frame[0..4] != MAGIC {
        return Err(format!("bad magic {:?}", &frame[0..4]));
    }
    let tag = frame[4];
    let meta_len = u32::from_le_bytes([frame[5], frame[6], frame[7], frame[8]]) as usize;
    let body_len = u32::from_le_bytes([frame[9], frame[10], frame[11], frame[12]]) as usize;
    let meta_end = HEADER_SIZE.checked_add(meta_len).ok_or("metadata length overflow")?;
    let body_start = body_at(meta_len);
    let body_end = body_start.checked_add(body_len).ok_or("body length overflow")?;
    if frame.len() < body_end {
        return Err(format!(
            "frame truncated: need {body_end}, have {}",
            frame.len()
        ));
    }
    Ok((tag, HEADER_SIZE..meta_end, body_start..body_end))
}

/// A frame's META alone — what a recorder reads to name a file and to count a gap, without
/// paying for the body it is about to write through untouched.
pub fn frame_meta(frame: &[u8]) -> std::result::Result<goofi_core::Meta, String> {
    let (_, meta, _) = split_frame(frame)?;
    parse_meta(meta)
}

/// An array body's dtype string, shape and samples, BORROWED and whatever the dtype — what a
/// reader needs to plan for a frame without decoding one.
pub fn array_head(body: &[u8]) -> Option<(&[u8], Vec<usize>, &[u8])> {
    let mut cur = Cursor::new(body);
    let (dtype, shape) = read_array_head(&mut cur).ok()?;
    Some((dtype, shape, cur.rest()))
}

/// The head [`array_head_bytes`] writes, read off the front of an array body.
fn read_array_head<'a>(cur: &mut Cursor<'a>) -> std::result::Result<(&'a [u8], Vec<usize>), String> {
    let ndim = cur.u8("array ndim")?;
    let dslen = cur.u8("array dtype len")?;
    let dtype = cur.take(dslen, "array dtype string")?;
    cur.take(aligned(2 + dslen) - (2 + dslen), "array head pad")?;
    let shape = (0..ndim).map(|_| cur.u32("array shape")).collect::<std::result::Result<_, _>>()?;
    Ok((dtype, shape))
}

/// Decode a GOOF frame into a `Data`. The inverse of [`encode`].
pub fn decode(frame: &[u8]) -> std::result::Result<Data, String> {
    decode_owned(frame.to_vec())
}

/// Decode a frame that is the whole of `buf`, which the `Data` then keeps: an f32 array's samples
/// are a view of the bytes they arrived in, never copied out of them.
pub fn decode_owned(buf: Vec<u8>) -> std::result::Result<Data, String> {
    let range = 0..buf.len();
    decode_at(&(Arc::new(buf) as Arc<dyn Memory>), range, 0, &Copied)
}

const MAX_DEPTH: usize = 64;

pub(crate) fn decode_at(buf: &Arc<dyn Memory>, at: Range<usize>, depth: usize, carrier: &dyn Carrier) -> std::result::Result<Data, String> {
    if depth >= MAX_DEPTH { return Err("frame nesting exceeds 64 levels".into()); }
    let bytes = buf.bytes();
    let frame = bytes.get(at.clone()).ok_or("a frame beyond its buffer")?;
    let (tag, meta, body) = split_at(frame)?;
    let body = at.start + body.start..at.start + body.end;
    if tag == HANDED_TAG {
        return carrier.take(bytes[body].try_into().map_err(|_| "a frame handed over with no place")?);
    }
    if tag == STAMPS_TAG {
        return Err("a stamps frame carries no data".into());
    }
    let meta = parse_meta(&frame[meta])?;
    let placed = (tag & PLACED != 0).then_some(carrier);
    match tag & !PLACED {
        0 => decode_array(buf, body, meta, placed),
        1 => {
            let s = std::str::from_utf8(&bytes[body]).map_err(|e| e.to_string())?;
            Ok(Data::string(s, meta))
        }
        2 => decode_table(buf, body, meta, depth, carrier),
        3 => decode_texture(buf, body, meta, placed),
        4 => Ok(Data::functional(bytes[body].to_vec(), meta)),
        other => Err(format!("unknown dtype tag {other}")),
    }
}

/// A forward-only, bounds-checked reader: a hostile frame yields `Err`, never a panic.
pub(crate) struct Cursor<'a> {
    bytes: &'a [u8],
    pub(crate) off: usize,
}

impl<'a> Cursor<'a> {
    pub(crate) fn new(bytes: &'a [u8]) -> Cursor<'a> {
        Cursor { bytes, off: 0 }
    }

    /// The next `n` bytes, advancing past them; `what` names them in the error.
    pub(crate) fn take(&mut self, n: usize, what: &str) -> std::result::Result<&'a [u8], String> {
        let end = self.off.checked_add(n).ok_or_else(|| format!("{what} length overflow"))?;
        let s = self.bytes.get(self.off..end).ok_or_else(|| format!("{what} truncated"))?;
        self.off = end;
        Ok(s)
    }

    pub(crate) fn u8(&mut self, what: &str) -> std::result::Result<usize, String> {
        Ok(self.take(1, what)?[0] as usize)
    }

    pub(crate) fn u16(&mut self, what: &str) -> std::result::Result<usize, String> {
        let b = self.take(2, what)?;
        Ok(u16::from_le_bytes([b[0], b[1]]) as usize)
    }

    pub(crate) fn u32(&mut self, what: &str) -> std::result::Result<usize, String> {
        let b = self.take(4, what)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
    }

    /// Everything left.
    pub(crate) fn rest(self) -> &'a [u8] {
        &self.bytes[self.off..]
    }

    pub(crate) fn done(&self) -> bool {
        self.off == self.bytes.len()
    }
}

/// The bytes a body's head tells of: those that stand after it, or, of a placed frame, the `len`
/// that its carrier opens at the place standing there.
fn lying(buf: &Arc<dyn Memory>, at: Range<usize>, len: usize, placed: Option<&dyn Carrier>) -> std::result::Result<Store, String> {
    let (memory, at) = match placed {
        None => (buf.clone(), at),
        Some(carrier) => {
            let place = buf.bytes()[at].try_into().map_err(|_| "a placed frame with no place")?;
            let (memory, start) = carrier.open(&place, len)?;
            (memory, start..start + len)
        }
    };
    Store::view(memory, at).ok_or_else(|| "a frame beyond its memory".into())
}

/// Decode an array body: the ingest boundary, where a foreign source dtype is cast to f32, and a
/// frame already f32 is viewed where it lies.
fn decode_array(buf: &Arc<dyn Memory>, body: Range<usize>, meta: goofi_core::Meta, placed: Option<&dyn Carrier>) -> std::result::Result<Data, String> {
    let mut cur = Cursor::new(&buf.bytes()[body.clone()]);
    let (dtype, shape) = read_array_head(&mut cur)?;
    let dstr = std::str::from_utf8(dtype).map_err(|e| e.to_string())?;
    let src = goofi_core::SrcDtype::from_numpy_typestr(dstr).ok_or_else(|| format!("unsupported dtype `{dstr}`"))?;
    let len = shape.iter().try_fold(src.itemsize(), |n, &d| n.checked_mul(d)).ok_or("invalid Data: array byte length overflows usize")?;
    let samples = lying(buf, body.start + cur.off..body.end, len, placed)?;
    match src {
        goofi_core::SrcDtype::F32 => Data::array_shared(shape, samples, meta),
        _ => Data::array_f32(shape, goofi_core::cast_to_f32(src, &samples)?, meta),
    }
}

/// Decode a texture body: its pixels are viewed where they lie.
fn decode_texture(buf: &Arc<dyn Memory>, body: Range<usize>, meta: goofi_core::Meta, placed: Option<&dyn Carrier>) -> std::result::Result<Data, String> {
    let mut cur = Cursor::new(&buf.bytes()[body.clone()]);
    let kind = cur.u32("texture kind")?;
    let mut size = || cur.u32("texture size").map(|n| n as u32);
    let (width, height, pitch) = (size()?, size()?, size()?);
    let texture = match (PixelFormat::ALL.get(kind), SharedTexel::ALL.get(kind.wrapping_sub(PixelFormat::ALL.len()))) {
        (Some(&format), _) => {
            let stride = pitch as usize;
            let bytes = lying(buf, body.start + cur.off..body.end, stride * height as usize, placed)?;
            Texture::Pixels(Pixels { width, height, stride, format, bytes })
        }
        (None, Some(&texel)) => {
            let id = cur.rest().try_into().map_err(|_| "a shared texture with no buffer")?;
            Texture::Shared(Shared { id: u64::from_le_bytes(id), width, height, pitch, texel })
        }
        (None, None) => return Err(format!("unknown texture kind {kind}")),
    };
    Data::texture(texture, meta)
}

fn decode_table(buf: &Arc<dyn Memory>, body: Range<usize>, meta: goofi_core::Meta, depth: usize, carrier: &dyn Carrier) -> std::result::Result<Data, String> {
    let mut cur = Cursor::new(&buf.bytes()[body.clone()]);
    let n = cur.u32("table count")?;
    let mut map: indexmap::IndexMap<String, Data> = indexmap::IndexMap::new();
    for _ in 0..n {
        let klen = cur.u16("table key length")?;
        let key = std::str::from_utf8(cur.take(klen, "table key")?)
            .map_err(|e| e.to_string())?
            .to_string();
        let vlen = cur.u32("table value length")?;
        let start = body.start + cur.off;
        cur.take(vlen, "table value frame")?;
        let child = decode_at(buf, start..start + vlen, depth + 1, carrier)?;
        map.insert(key, child);
    }
    Ok(Data::table(map, meta))
}

/// Parse the msgpack meta map written by [`pack_meta`] back into a typed `Meta`.
fn parse_meta(bytes: &[u8]) -> std::result::Result<goofi_core::Meta, String> {
    let mut meta = goofi_core::Meta::new();
    if bytes.is_empty() {
        return Ok(meta);
    }
    let mut cur = bytes;
    let v = rmpv::decode::read_value_with_max_depth(&mut cur, MAX_DEPTH).map_err(|e| e.to_string())?;
    let Mp::Map(entries) = v else {
        return Ok(meta);
    };
    for (k, val) in entries {
        let Some(key) = k.as_str() else { continue };
        match key {
            "channels" => meta.set_channels(parse_channels(&val)?),
            other => meta.set(other, mp_to_mv(&val)),
        }
    }
    Ok(meta)
}

fn parse_channels(v: &Mp) -> std::result::Result<goofi_core::Axes, String> {
    // Entries may arrive out of order, so `with_checked` pads up to the max labeled dim.
    let mut axes = goofi_core::Axes::new();
    if let Mp::Map(entries) = v {
        for (k, list) in entries {
            let Some(dim) = k
                .as_str()
                .and_then(|s| s.strip_prefix("dim"))
                .and_then(|d| d.parse::<usize>().ok())
            else {
                continue;
            };
            if let Mp::Array(items) = list {
                let coords: Vec<Coord> = items.iter().map(mp_to_coord).collect();
                axes = axes
                    .with_checked(dim, goofi_core::Axis::coords(coords))
                    .ok_or_else(|| format!("channels dim{dim} exceeds the array rank bound"))?;
            }
        }
    }
    Ok(axes)
}

fn mp_to_coord(v: &Mp) -> Coord {
    match v {
        Mp::String(s) => Coord::Str(s.as_str().unwrap_or("").into()),
        other => Coord::Num(other.as_f64().unwrap_or(0.0)),
    }
}

fn mp_to_mv(v: &Mp) -> MetaValue {
    match v {
        Mp::Nil => MetaValue::Null,
        Mp::Boolean(b) => MetaValue::Bool(*b),
        Mp::Integer(i) => {
            if let Some(s) = i.as_i64() {
                MetaValue::Int(s)
            } else if let Some(u) = i.as_u64() {
                MetaValue::Uint(u)
            } else {
                MetaValue::Null
            }
        }
        Mp::F32(f) => MetaValue::Float(*f as f64),
        Mp::F64(f) => MetaValue::Float(*f),
        Mp::String(s) => MetaValue::Str(s.as_str().unwrap_or("").to_string()),
        Mp::Binary(b) => MetaValue::Bytes(b.clone()),
        Mp::Array(a) => MetaValue::List(a.iter().map(mp_to_mv).collect()),
        Mp::Map(m) => MetaValue::Map(
            m.iter()
                .filter_map(|(k, v)| k.as_str().map(|ks| (ks.to_string(), mp_to_mv(v))))
                .collect(),
        ),
        Mp::Ext(_, _) => MetaValue::Null,
    }
}

/// The frontend's frame constants, generated from the tags above and checked into the tree.
pub fn typescript() -> String {
    let names = goofi_core::DTYPE_NAMES;
    let tags = names.iter().enumerate().map(|(i, n)| format!("\t{i}: '{n}'")).collect::<Vec<_>>().join(",\n");
    let union = names.iter().map(|n| format!("'{n}'")).collect::<Vec<_>>().join(" | ");
    format!(
        "// GENERATED from backend/goofi-codec/src/lib.rs — do not edit by hand. The GOOF header's\n\
         // size, its boundary and its tags are declared once, in the codec. Regenerate by running\n\
         // `cargo test -p goofi-tests contracts::`, which rewrites this file when it drifts.\n\
         export const HEADER_SIZE = {HEADER_SIZE};\n\
         /** The boundary the body and an array's samples start on. */\n\
         export const ALIGN = {ALIGN};\n\
         /** The tag of a frame that carries a held frame's per-emit stamps and no body. */\n\
         export const STAMPS_TAG = {STAMPS_TAG};\n\
         export type DataType = {union};\n\
         export const DTYPE_TAG: Record<number, DataType> = {{\n{tags}\n}};\n"
    )
}
