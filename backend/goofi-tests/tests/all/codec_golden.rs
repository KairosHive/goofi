//! The GOOF frame, byte for byte: the layout the codec writes is spelled out here, every frame
//! survives its round trip, and the browser's parity fixture is written from the same cases so the
//! hand-mirrored TypeScript decoder is held to the one encoder.

use goofi_codec::{encode_f16, encode_u8, ALIGN, HEADER_SIZE};
use goofi_core::{Axes, Axis, Coord, Data, Meta, MetaValue, Value};
use goofi_core::indexmap::IndexMap;

fn encode(d: &Data) -> Vec<u8> {
    goofi_codec::encode(d).expect("a frame that crosses")
}

fn arr(shape: &[usize], buf: Vec<u8>, meta: Meta) -> Data {
    Data::array_f32(shape.to_vec(), buf, meta).unwrap()
}

/// Values a half float holds exactly: one, its largest, its smallest normal and its smallest subnormal.
const HALVES: [f32; 4] = [1.0, 65504.0, 6.103_515_6e-5, 5.960_464_5e-8];

fn le_bytes(vals: &[f32]) -> Vec<u8> {
    vals.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// A case, by which encoder writes it: the wire's f32 `Data`, the viewer hop's texels, which no
/// `Data` can hold, or the same hop's half floats of an f32 `Data`.
enum Case {
    Frame(Data),
    Texels(Vec<usize>, Vec<u8>, Meta),
    Halves(Data),
}

impl Case {
    fn encode(&self) -> Vec<u8> {
        match self {
            Case::Frame(d) => encode(d),
            Case::Texels(shape, texels, meta) => encode_u8(shape, texels, meta).expect("a frame that crosses"),
            Case::Halves(d) => encode_f16(d).expect("a frame that crosses").expect("every sample fits a half"),
        }
    }

    /// What the browser must decode the frame to: the kind, the meta as JSON, and the body as
    /// the wire dtype, shape and values an array has, the text a string has, the entries a table has.
    fn decoded(&self) -> serde_json::Value {
        match self {
            Case::Frame(d) => decoded_of(d),
            Case::Texels(shape, texels, meta) => serde_json::json!({
                "dtype": "ARRAY", "meta": meta_json(meta, true), "arrayDtype": "|u1", "shape": shape,
                "values": texels,
            }),
            // Widened on arrival: the browser never learns a second float width.
            Case::Halves(d) => decoded_of(d),
        }
    }
}

fn decoded_of(d: &Data) -> serde_json::Value {
    match d.value() {
        Value::Array(store) => serde_json::json!({
            "dtype": "ARRAY", "meta": meta_json(d.meta(), true), "arrayDtype": "<f4", "shape": store.shape(),
            "values": store.values().map(json_number).collect::<Vec<_>>(),
        }),
        Value::Str(s) => serde_json::json!({ "dtype": "STRING", "meta": meta_json(d.meta(), false), "value": &**s }),
        Value::Table(map) => serde_json::json!({
            "dtype": "TABLE", "meta": meta_json(d.meta(), false),
            "entries": map.iter().map(|(k, v)| (k.clone(), decoded_of(v))).collect::<serde_json::Map<_, _>>(),
        }),
        other => panic!("no browser decoding for {other:?}"),
    }
}

/// JSON has no NaN or infinity: spelled as the strings `Number` reads.
fn json_number(v: f32) -> serde_json::Value {
    match serde_json::Number::from_f64(f64::from(v)) {
        Some(n) if v.is_finite() => serde_json::Value::Number(n),
        _ => serde_json::Value::String(v.to_string()),
    }
}

/// The meta as the browser's msgpack decoder hands it over: the keys set, and for an array the
/// `channels` dict beside them, as `pack_array_meta` projects it.
fn meta_json(meta: &Meta, array: bool) -> serde_json::Value {
    let mut out = serde_json::Map::new();
    for (k, v) in meta.iter() {
        if k == goofi_core::META_CHANNELS || matches!(v, MetaValue::Null) {
            continue;
        }
        out.insert(k.clone(), mv_json(v));
    }
    if array {
        let channels: serde_json::Map<String, serde_json::Value> = meta
            .channels()
            .dims()
            .map(|(dim, coords)| {
                let coords = coords.iter().map(|c| match c {
                    Coord::Num(n) => serde_json::json!(n),
                    Coord::Str(s) => serde_json::json!(s.as_ref()),
                }).collect::<Vec<_>>();
                (dim.to_string(), serde_json::Value::Array(coords))
            })
            .collect();
        out.insert("channels".into(), serde_json::Value::Object(channels));
    }
    serde_json::Value::Object(out)
}

fn mv_json(v: &MetaValue) -> serde_json::Value {
    match v {
        MetaValue::Null | MetaValue::Axes(_) => serde_json::Value::Null,
        MetaValue::Bool(b) => serde_json::json!(b),
        MetaValue::Int(i) => serde_json::json!(i),
        MetaValue::Uint(u) => serde_json::json!(u),
        MetaValue::Float(f) => serde_json::json!(f),
        MetaValue::Str(s) => serde_json::json!(s),
        MetaValue::Bytes(b) => serde_json::json!(b),
        MetaValue::List(l) => serde_json::Value::Array(l.iter().map(mv_json).collect()),
        MetaValue::Map(m) => serde_json::Value::Object(m.iter().map(|(k, v)| (k.clone(), mv_json(v))).collect()),
    }
}

fn build_cases() -> Vec<(&'static str, Case)> {
    let meta_sfreq_ch = Meta::new()
        .with_sfreq(Some(250.0))
        .with_channels(Axes::new().with(0, Axis::coords(vec![Coord::Str("Fz".into()), Coord::Str("Cz".into())])));
    let meta_index = Meta::new().with_index(Some(42));

    let mut table = IndexMap::new();
    table.insert("a".to_string(), arr(&[2], le_bytes(&[1.0, 2.0]), Meta::new()));
    table.insert("b".to_string(), Data::string("x", Meta::new()));

    vec![
        ("f32_1d", arr(&[3], le_bytes(&[1.0, 2.0, 3.0]), Meta::new())),
        // 0-d scalar promotes to shape (1,)
        ("scalar_0d", arr(&[], le_bytes(&[3.0]), Meta::new())),
        ("empty_array", arr(&[0], vec![], Meta::new())),
        (
            "with_sfreq_channels",
            arr(&[2, 3], le_bytes(&[0.0, 1.0, 2.0, 3.0, 4.0, 5.0]), meta_sfreq_ch),
        ),
        ("with_index", arr(&[4], le_bytes(&[1.0, 2.0, 3.0, 4.0]), meta_index)),
        ("string", Data::string("hello world éà", Meta::new())),
        ("string_empty", Data::string("", Meta::new())),
        ("table", Data::table(table, Meta::new())),
        ("table_empty", Data::table(IndexMap::new(), Meta::new())),
        ("table_special_keys", Data::table(
            ["__proto__", "constructor", "toString"].into_iter()
                .map(|key| (key.to_string(), Data::string(key, Meta::new()))).collect(),
            Meta::new(),
        )),
    ]
    .into_iter()
    .map(|(name, d)| (name, Case::Frame(d)))
    .chain([
        ("u8_image", Case::Texels(vec![1, 2, 3], vec![0, 255, 128, 255, 0, 128], Meta::new())),
        ("f16_line", Case::Halves(arr(&[4], le_bytes(&HALVES), Meta::new()))),
    ])
    .collect()
}

#[test]
fn the_browser_fixture_is_what_the_encoder_writes() {
    // Every case survives its round trip.
    for (name, case) in build_cases() {
        let frame = case.encode();
        if let Case::Frame(d) = &case {
            let back = goofi_codec::decode(&frame).unwrap_or_else(|e| panic!("[{name}] {e}"));
            assert_eq!(encode(&back), frame, "[{name}] did not survive the round trip");
            assert_eq!(back.meta().sfreq(), d.meta().sfreq(), "[{name}] sfreq");
            assert_eq!(back.meta().channels(), d.meta().channels(), "[{name}] axis labels ride the frame");
        }
        // The half-float hop comes back as the f32 it was made from: these values it holds exactly.
        if let Case::Halves(d) = &case {
            let back = goofi_codec::decode(&frame).unwrap_or_else(|e| panic!("[{name}] {e}"));
            assert_eq!(encode(&back), encode(d), "[{name}] did not survive the half-float hop");
        }
    }

    // `tests/codec_golden.json`: every case as hex, with what the browser must decode it to. The
    // encoder is the source of truth, so a drift here rewrites the fixture for review.
    let entries: Vec<serde_json::Value> = build_cases()
        .iter()
        .map(|(name, case)| {
            let hex: String = case.encode().iter().map(|b| format!("{b:02x}")).collect();
            serde_json::json!({ "name": name, "hex": hex, "decoded": case.decoded() })
        })
        .collect();
    let want = serde_json::to_string_pretty(&serde_json::json!({ "entries": entries })).unwrap() + "\n";
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/codec_golden.json");
    if std::fs::read_to_string(&path).ok().as_deref() != Some(want.as_str()) {
        std::fs::write(&path, &want).expect("rewriting the fixture");
        panic!("tests/codec_golden.json was stale; it has been regenerated — review and commit it");
    }
}

/// A frame built by hand around `meta` and `body`, as the codec lays one out: the body on the
/// boundary after the meta.
fn framed(tag: u8, meta: &[u8], body: &[u8]) -> Vec<u8> {
    let mut frame = b"GOOF".to_vec();
    frame.push(tag);
    frame.extend_from_slice(&(meta.len() as u32).to_le_bytes());
    frame.extend_from_slice(&(body.len() as u32).to_le_bytes());
    frame.extend_from_slice(meta);
    frame.resize((HEADER_SIZE + meta.len()).div_ceil(ALIGN) * ALIGN, 0);
    frame.extend_from_slice(body);
    frame
}

#[test]
fn malformed_and_deep_frames_are_refused_before_reduction() {
    // The decoder reads lengths out of the frame, and runs in the browser: it must refuse, never panic.
    let good = encode(&arr(&[2], vec![0u8; 8], Meta::new().with_sfreq(Some(1.0))));
    assert!(goofi_codec::decode(&good).is_ok(), "the fixture is a frame that DOES decode");
    assert!(goofi_codec::decode(b"NOPE").is_err(), "bad magic");
    for cut in 0..good.len() {
        // Every prefix — the shape a partially-flushed socket delivers.
        assert!(goofi_codec::decode(&good[..cut]).is_err(), "a truncated frame decoded at {cut}");
    }
    let mut wrong_tag = good.clone();
    wrong_tag[4] = 0x7f;
    assert!(goofi_codec::decode(&wrong_tag).is_err(), "an unknown dtype tag");
    // A channels dim beyond any array rank: a pad to it would overflow or allocate gigabytes.
    for key in ["dim18446744073709551615", "dim4000000000"] {
        let (tag, _, body) = goofi_codec::split_frame(&good).unwrap();
        let channels = rmpv::Value::Map(vec![(key.into(), rmpv::Value::Array(vec!["a".into()]))]);
        let mut meta = Vec::new();
        rmpv::encode::write_value(&mut meta, &rmpv::Value::Map(vec![("channels".into(), channels)])).unwrap();
        assert!(goofi_codec::decode(&framed(tag, &meta, body)).unwrap_err().contains("rank"), "{key} must be refused");
    }

    use goofi_core::reduce::reduce_axis;
    for shape in [vec![usize::MAX, 2], vec![10], vec![0, usize::MAX]] {
        assert!(reduce_axis(&[], &shape, 0, 1).is_none());
    }
    let bytes = le_bytes(&[1.0, 2.0, 3.0, 4.0]);
    assert!(reduce_axis(&bytes, &[4], 0, usize::MAX).is_none());
    assert!(reduce_axis(&bytes, &[4], usize::MAX, 1).is_none());
    let reduced = reduce_axis(&bytes, &[4], 0, 1).unwrap();
    assert_eq!(reduced.bytes, le_bytes(&[1.0]), "a subsample keeps entries the producer emitted");

    // Build nested table frames directly so the encoder cannot hide a decoder depth fault.
    let mut frame = encode(&Data::string("leaf", Meta::new()));
    for _ in 0..70 {
        let mut body = 1u32.to_le_bytes().to_vec();
        body.extend_from_slice(&1u16.to_le_bytes());
        body.push(b'x');
        body.extend_from_slice(&(frame.len() as u32).to_le_bytes());
        body.extend_from_slice(&frame);
        frame = framed(2, &[], &body);
    }
    assert!(goofi_codec::decode(&frame).unwrap_err().contains("nesting"));
    assert!(goofi_codec::decode(&encode(&Data::string("next frame", Meta::new()))).is_ok());
}
