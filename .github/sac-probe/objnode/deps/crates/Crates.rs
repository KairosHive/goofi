//! r8/K: a node whose only use of its dependencies is ONE typical function of ONE crate, picked by
//! `--cfg crates_<case>`. The reply is a few numbers that both forms (today's library and objects
//! linked in memory) must give word for word: no time, no random value, no address in it.
use probe_sdk::Node;

#[derive(Default)]
pub struct Crates;

impl Node for Crates {
    fn process(&mut self, input: &[f32]) -> Vec<f32> {
        case(input.first().copied().unwrap_or(0.0))
    }
}

#[cfg(any(crates_bincode, crates_postcard, crates_rmp_serde, crates_toml, crates_csv, crates_serde_yaml, crates_ciborium))]
#[derive(serde::Serialize, serde::Deserialize, PartialEq, Debug)]
struct Point {
    x: f32,
    n: u32,
    name: String,
}

#[cfg(any(crates_bincode, crates_postcard, crates_rmp_serde, crates_toml, crates_csv, crates_serde_yaml, crates_ciborium))]
fn point(x: f32) -> Point {
    Point { x, n: 7, name: "goofi".into() }
}

#[cfg(crates_none)]
fn case(x: f32) -> Vec<f32> {
    vec![x + 1.0]
}

// ---- audio and DSP ----
#[cfg(crates_hound)]
fn case(x: f32) -> Vec<f32> {
    let spec = hound::WavSpec { channels: 1, sample_rate: 8000, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut bytes = std::io::Cursor::new(Vec::new());
    {
        let mut w = hound::WavWriter::new(&mut bytes, spec).unwrap();
        for i in 0..8 {
            w.write_sample((i as f32 * 1000.0 * x) as i16).unwrap();
        }
        w.finalize().unwrap();
    }
    bytes.set_position(0);
    let r = hound::WavReader::new(bytes).unwrap();
    let s: Vec<f32> = r.into_samples::<i16>().map(|s| s.unwrap() as f32).collect();
    vec![s.len() as f32, s[7]]
}
#[cfg(crates_rubato)]
fn case(x: f32) -> Vec<f32> {
    use rubato::audioadapter::Adapter;
    use rubato::Resampler;
    let mut r = rubato::Fft::<f32>::new(48000, 44100, 1024, 1, rubato::FixedSync::Input).unwrap();
    let input = vec![vec![x; 1024]];
    let out = r.process(&rubato::audioadapter_buffers::direct::SequentialSliceOfVecs::new(&input, 1, 1024).unwrap(), None).unwrap();
    vec![out.frames() as f32]
}
#[cfg(crates_biquad)]
fn case(x: f32) -> Vec<f32> {
    use biquad::{Biquad, ToHertz};
    let c = biquad::Coefficients::<f32>::from_params(biquad::Type::LowPass, 8.khz(), 1.khz(), biquad::Q_BUTTERWORTH_F32).unwrap();
    let mut f = biquad::DirectForm1::<f32>::new(c);
    let y: Vec<f32> = (0..4).map(|_| f.run(x)).collect();
    vec![(y[3] * 1000.0).round()]
}
#[cfg(crates_dasp_sample)]
fn case(x: f32) -> Vec<f32> {
    use dasp_sample::Sample;
    let s: i16 = (x * 0.5).to_sample();
    vec![s as f32]
}
#[cfg(crates_realfft)]
fn case(x: f32) -> Vec<f32> {
    let mut p = realfft::RealFftPlanner::<f32>::new();
    let fft = p.plan_fft_forward(8);
    let mut input = vec![x; 8];
    let mut out = fft.make_output_vec();
    fft.process(&mut input, &mut out).unwrap();
    vec![out[0].re, out.len() as f32]
}
#[cfg(crates_microfft)]
fn case(x: f32) -> Vec<f32> {
    let mut input = [x; 8];
    let out = microfft::real::rfft_8(&mut input);
    vec![out[0].re]
}
#[cfg(crates_symphonia)]
fn case(x: f32) -> Vec<f32> {
    // A WAV file of 4 samples, made by hand, decoded from memory.
    let mut wav = Vec::new();
    let data: Vec<u8> = (0..4i16).flat_map(|i| ((i as f32 * 100.0 * x) as i16).to_le_bytes()).collect();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&8000u32.to_le_bytes());
    wav.extend_from_slice(&16000u32.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(data.len() as u32).to_le_bytes());
    wav.extend_from_slice(&data);
    let source = symphonia::core::io::MediaSourceStream::new(Box::new(std::io::Cursor::new(wav)), Default::default());
    let format = symphonia::default::get_probe().probe(&Default::default(), source, Default::default(), Default::default());
    vec![format.is_ok() as u8 as f32]
}
#[cfg(crates_midly)]
fn case(x: f32) -> Vec<f32> {
    let bytes = [0x90u8, 60, (x * 10.0) as u8];
    let mut stream = midly::live::LiveEvent::parse(&bytes);
    match stream.as_mut() {
        Ok(midly::live::LiveEvent::Midi { message: midly::MidiMessage::NoteOn { key, vel }, .. }) => vec![key.as_int() as f32, vel.as_int() as f32],
        _ => vec![-1.0],
    }
}
#[cfg(crates_wmidi)]
fn case(x: f32) -> Vec<f32> {
    let bytes = [0x90u8, 60, (x * 10.0) as u8];
    match wmidi::MidiMessage::try_from(&bytes[..]) {
        Ok(wmidi::MidiMessage::NoteOn(_, note, vel)) => vec![u8::from(note) as f32, u8::from(vel) as f32],
        _ => vec![-1.0],
    }
}

// ---- linear algebra and numbers ----
#[cfg(crates_glam)]
fn case(x: f32) -> Vec<f32> {
    let v = glam::Vec3::new(x, 2.0, 3.0);
    vec![v.dot(v), v.cross(glam::Vec3::Z).x]
}
#[cfg(crates_faer)]
fn case(x: f32) -> Vec<f32> {
    let a = faer::Mat::<f64>::from_fn(3, 3, |i, j| if i == j { x as f64 + 1.0 } else { 0.5 });
    let b = &a * &a;
    vec![b[(0, 0)] as f32, b[(0, 1)] as f32]
}
// ndarray's matrix product is matrixmultiply's `sgemm` (a node file is safe Rust; matrixmultiply's
// own entry is `unsafe`).
#[cfg(crates_ndarray)]
fn case(x: f32) -> Vec<f32> {
    let a = ndarray::arr2(&[[x, 2.0], [3.0, 4.0]]);
    let b = ndarray::Array2::<f32>::eye(2);
    a.dot(&b).iter().copied().collect()
}
#[cfg(crates_num_traits)]
fn case(x: f32) -> Vec<f32> {
    use num_traits::{Float, ToPrimitive};
    vec![Float::powi(x + 1.0, 3), (x as f64).to_i32().unwrap_or(-1) as f32]
}
#[cfg(crates_num_bigint)]
fn case(x: f32) -> Vec<f32> {
    let mut f = num_bigint::BigUint::from(1u32);
    for i in 1..=(30 + x as u32) {
        f *= i;
    }
    vec![f.bits() as f32, (f % 1000u32).to_u32_digits().first().copied().unwrap_or(0) as f32]
}
#[cfg(crates_ordered_float)]
fn case(x: f32) -> Vec<f32> {
    let mut v = vec![ordered_float::OrderedFloat(3.0f32), ordered_float::OrderedFloat(x), ordered_float::OrderedFloat(2.0)];
    v.sort();
    v.into_iter().map(|f| f.0).collect()
}
#[cfg(crates_approx)]
fn case(x: f32) -> Vec<f32> {
    vec![approx::relative_eq!(x + 0.1 + 0.2, x + 0.3) as u8 as f32]
}
#[cfg(crates_libm)]
fn case(x: f32) -> Vec<f32> {
    vec![(libm::sinf(x) * 1e5).round(), (libm::exp(x as f64) * 1e5).round() as f32]
}

// ---- statistics ----
#[cfg(crates_statrs)]
fn case(x: f32) -> Vec<f32> {
    use statrs::distribution::ContinuousCDF;
    let n = statrs::distribution::Normal::new(0.0, 1.0).unwrap();
    vec![(n.cdf(x as f64) * 1e5).round() as f32]
}
#[cfg(crates_rand_distr)]
fn case(x: f32) -> Vec<f32> {
    use rand_distr::Distribution;
    use rand_chacha::rand_core::SeedableRng;
    let mut rng = rand_chacha::ChaCha8Rng::seed_from_u64(7);
    let d = rand_distr::Normal::new(x, 1.0).unwrap();
    let s: f32 = d.sample(&mut rng);
    vec![s.is_finite() as u8 as f32]
}
#[cfg(crates_hdrhistogram)]
fn case(x: f32) -> Vec<f32> {
    let mut h = hdrhistogram::Histogram::<u64>::new(3).unwrap();
    for v in 1..=100u64 {
        h.record(v * (x as u64 + 1)).unwrap();
    }
    vec![h.value_at_quantile(0.5) as f32, h.len() as f32]
}

// ---- random ----
#[cfg(crates_rand_chacha)]
fn case(x: f32) -> Vec<f32> {
    use rand_chacha::rand_core::{Rng, SeedableRng};
    let mut r = rand_chacha::ChaCha8Rng::seed_from_u64(x as u64);
    vec![(r.next_u32() % 1000) as f32]
}
#[cfg(crates_fastrand)]
fn case(x: f32) -> Vec<f32> {
    let mut r = fastrand::Rng::with_seed(x as u64);
    let seeded = r.u32(0..1000) as f32;
    let any = fastrand::f32();
    vec![seeded, ((0.0..1.0).contains(&any)) as u8 as f32]
}
#[cfg(crates_getrandom)]
fn case(x: f32) -> Vec<f32> {
    let mut buf = [0u8; 16];
    vec![getrandom::fill(&mut buf).is_ok() as u8 as f32 + x]
}
#[cfg(crates_uuid)]
fn case(x: f32) -> Vec<f32> {
    vec![uuid::Uuid::new_v4().to_string().len() as f32 + x]
}

// ---- serde and formats ----
#[cfg(crates_bincode)]
fn case(x: f32) -> Vec<f32> {
    let bytes = bincode::serde::encode_to_vec(point(x), bincode::config::standard()).unwrap();
    let (back, _): (Point, usize) = bincode::serde::decode_from_slice(&bytes, bincode::config::standard()).unwrap();
    vec![bytes.len() as f32, back.x]
}
#[cfg(crates_postcard)]
fn case(x: f32) -> Vec<f32> {
    let bytes = postcard::to_allocvec(&point(x)).unwrap();
    let back: Point = postcard::from_bytes(&bytes).unwrap();
    vec![bytes.len() as f32, back.x]
}
#[cfg(crates_rmp_serde)]
fn case(x: f32) -> Vec<f32> {
    let bytes = rmp_serde::to_vec(&point(x)).unwrap();
    let back: Point = rmp_serde::from_slice(&bytes).unwrap();
    vec![bytes.len() as f32, back.x]
}
#[cfg(crates_toml)]
fn case(x: f32) -> Vec<f32> {
    let text = toml::to_string(&point(x)).unwrap();
    let back: Point = toml::from_str(&text).unwrap();
    vec![text.len() as f32, back.x]
}
#[cfg(crates_csv)]
fn case(x: f32) -> Vec<f32> {
    let mut w = csv::Writer::from_writer(Vec::new());
    w.serialize(point(x)).unwrap();
    let bytes = w.into_inner().unwrap();
    let mut r = csv::Reader::from_reader(&bytes[..]);
    let back: Point = r.deserialize().next().unwrap().unwrap();
    vec![bytes.len() as f32, back.x]
}
#[cfg(crates_serde_yaml)]
fn case(x: f32) -> Vec<f32> {
    let text = serde_yaml::to_string(&point(x)).unwrap();
    let back: Point = serde_yaml::from_str(&text).unwrap();
    vec![text.len() as f32, back.x]
}
#[cfg(crates_ciborium)]
fn case(x: f32) -> Vec<f32> {
    let mut bytes = Vec::new();
    ciborium::into_writer(&point(x), &mut bytes).unwrap();
    let back: Point = ciborium::from_reader(&bytes[..]).unwrap();
    vec![bytes.len() as f32, back.x]
}
#[cfg(crates_base64)]
fn case(x: f32) -> Vec<f32> {
    use base64::Engine;
    let text = base64::engine::general_purpose::STANDARD.encode(x.to_le_bytes());
    let back = base64::engine::general_purpose::STANDARD.decode(&text).unwrap();
    vec![text.len() as f32, f32::from_le_bytes(back.try_into().unwrap())]
}
#[cfg(crates_hex)]
fn case(x: f32) -> Vec<f32> {
    let text = hex::encode(x.to_le_bytes());
    let back = hex::decode(&text).unwrap();
    vec![text.len() as f32, f32::from_le_bytes(back.try_into().unwrap())]
}
#[cfg(crates_quick_xml)]
fn case(x: f32) -> Vec<f32> {
    let xml = format!("<a><b v=\"{x}\"/><b v=\"2\"/></a>");
    let mut r = quick_xml::Reader::from_str(&xml);
    let mut n = 0;
    loop {
        match r.read_event() {
            Ok(quick_xml::events::Event::Empty(_)) => n += 1,
            Ok(quick_xml::events::Event::Eof) => break,
            Err(_) => return vec![-1.0],
            _ => {}
        }
    }
    vec![n as f32]
}
#[cfg(crates_url)]
fn case(x: f32) -> Vec<f32> {
    let u = url::Url::parse(&format!("osc.udp://localhost:{}/goofi/a?b=c", 9000 + x as u32)).unwrap();
    vec![u.port().unwrap_or(0) as f32, u.path().len() as f32]
}
#[cfg(crates_httparse)]
fn case(x: f32) -> Vec<f32> {
    let mut headers = [httparse::EMPTY_HEADER; 4];
    let mut req = httparse::Request::new(&mut headers);
    let text = format!("GET /a/{x} HTTP/1.1\r\nHost: x\r\n\r\n");
    let done = req.parse(text.as_bytes()).unwrap().is_complete();
    vec![done as u8 as f32, req.headers.len() as f32]
}
#[cfg(crates_byteorder)]
fn case(x: f32) -> Vec<f32> {
    use byteorder::{BigEndian, ReadBytesExt, WriteBytesExt};
    let mut bytes = Vec::new();
    bytes.write_f32::<BigEndian>(x).unwrap();
    vec![std::io::Cursor::new(bytes).read_f32::<BigEndian>().unwrap()]
}

// ---- async ----
#[cfg(crates_futures)]
fn case(x: f32) -> Vec<f32> {
    let (tx, rx) = futures::channel::oneshot::channel();
    tx.send(x + 1.0).unwrap();
    vec![futures::executor::block_on(rx).unwrap()]
}
#[cfg(crates_async_channel)]
fn case(x: f32) -> Vec<f32> {
    let (s, r) = async_channel::bounded(1);
    s.send_blocking(x + 1.0).unwrap();
    vec![r.recv_blocking().unwrap()]
}
#[cfg(crates_flume)]
fn case(x: f32) -> Vec<f32> {
    let (s, r) = flume::bounded(1);
    s.send(x + 1.0).unwrap();
    vec![r.recv().unwrap()]
}
#[cfg(crates_futures_lite)]
fn case(x: f32) -> Vec<f32> {
    vec![futures_lite::future::block_on(async move { x + 1.0 })]
}
#[cfg(crates_async_lock)]
fn case(x: f32) -> Vec<f32> {
    let m = async_lock::Mutex::new(x);
    *m.lock_blocking() += 1.0;
    let v = *m.lock_blocking();
    vec![v]
}

// ---- collections ----
#[cfg(crates_arrayvec)]
fn case(x: f32) -> Vec<f32> {
    let mut v = arrayvec::ArrayVec::<f32, 4>::new();
    v.push(x);
    v.push(x + 1.0);
    v.to_vec()
}
#[cfg(crates_tinyvec)]
fn case(x: f32) -> Vec<f32> {
    let mut v: tinyvec::TinyVec<[f32; 2]> = tinyvec::TinyVec::new();
    for i in 0..4 {
        v.push(x + i as f32);
    }
    v.to_vec()
}
#[cfg(crates_slab)]
fn case(x: f32) -> Vec<f32> {
    let mut s = slab::Slab::new();
    let a = s.insert(x);
    let b = s.insert(x + 1.0);
    s.remove(a);
    vec![s[b], s.len() as f32]
}
#[cfg(crates_bitvec)]
fn case(x: f32) -> Vec<f32> {
    let mut b = bitvec::bitvec![0; 16];
    b.set(x as usize % 16, true);
    b.set(3, true);
    vec![b.count_ones() as f32, b.leading_zeros() as f32]
}
#[cfg(crates_petgraph)]
fn case(x: f32) -> Vec<f32> {
    let mut g = petgraph::Graph::<(), f32>::new();
    let (a, b, c) = (g.add_node(()), g.add_node(()), g.add_node(()));
    g.add_edge(a, b, x);
    g.add_edge(b, c, 2.0);
    g.add_edge(a, c, 10.0);
    let d = petgraph::algo::dijkstra(&g, a, Some(c), |e| *e.weight());
    vec![d[&c]]
}
#[cfg(crates_ringbuf)]
fn case(x: f32) -> Vec<f32> {
    use ringbuf::traits::{Consumer, Producer, Split};
    let (mut p, mut c) = ringbuf::HeapRb::<f32>::new(4).split();
    p.try_push(x).unwrap();
    p.try_push(x + 1.0).unwrap();
    vec![c.try_pop().unwrap(), c.try_pop().unwrap()]
}
#[cfg(crates_heapless)]
fn case(x: f32) -> Vec<f32> {
    let mut v: heapless::Vec<f32, 4> = heapless::Vec::new();
    v.push(x).unwrap();
    v.push(x + 1.0).unwrap();
    v.to_vec()
}
#[cfg(crates_lru)]
fn case(x: f32) -> Vec<f32> {
    let mut c = lru::LruCache::new(std::num::NonZeroUsize::new(2).unwrap());
    c.put(1, x);
    c.put(2, x + 1.0);
    c.put(3, x + 2.0);
    vec![c.get(&1).is_some() as u8 as f32, *c.get(&3).unwrap()]
}

// ---- concurrency: the kin of parking_lot ----
#[cfg(crates_parking_lot)]
fn case(x: f32) -> Vec<f32> {
    let m = parking_lot::Mutex::new(x);
    *m.lock() += 1.0;
    let v = *m.lock();
    vec![v]
}
#[cfg(crates_dashmap)]
fn case(x: f32) -> Vec<f32> {
    let m = dashmap::DashMap::new();
    m.insert(1u32, x);
    let v = *m.get(&1).unwrap();
    vec![v + 1.0, m.len() as f32]
}
#[cfg(crates_crossbeam_queue)]
fn case(x: f32) -> Vec<f32> {
    let q = crossbeam_queue::ArrayQueue::new(2);
    q.push(x).unwrap();
    vec![q.pop().unwrap() + 1.0]
}
#[cfg(crates_arc_swap)]
fn case(x: f32) -> Vec<f32> {
    let a = arc_swap::ArcSwap::from_pointee(x);
    a.store(std::sync::Arc::new(x + 1.0));
    vec![**a.load()]
}
#[cfg(crates_spin)]
fn case(x: f32) -> Vec<f32> {
    let m = spin::Mutex::new(x);
    *m.lock() += 1.0;
    let v = *m.lock();
    vec![v]
}
#[cfg(crates_concurrent_queue)]
fn case(x: f32) -> Vec<f32> {
    let q = concurrent_queue::ConcurrentQueue::bounded(2);
    q.push(x).unwrap();
    vec![q.pop().unwrap() + 1.0]
}
#[cfg(crates_rtrb)]
fn case(x: f32) -> Vec<f32> {
    let (mut p, mut c) = rtrb::RingBuffer::new(4);
    p.push(x).unwrap();
    vec![c.pop().unwrap() + 1.0]
}
#[cfg(crates_triple_buffer)]
fn case(x: f32) -> Vec<f32> {
    let (mut input, mut output) = triple_buffer::triple_buffer(&0.0f32);
    input.write(x + 1.0);
    vec![*output.read()]
}
#[cfg(crates_atomic_wait)]
fn case(x: f32) -> Vec<f32> {
    let a = std::sync::atomic::AtomicU32::new(0);
    atomic_wait::wake_one(&a);
    // The value is not 1: the wait returns at once.
    atomic_wait::wait(&a, 1);
    vec![x + 1.0]
}
#[cfg(crates_thread_local)]
fn case(x: f32) -> Vec<f32> {
    let t = thread_local::ThreadLocal::new();
    let v = *t.get_or(|| x + 1.0);
    vec![v]
}
#[cfg(crates_sharded_slab)]
fn case(x: f32) -> Vec<f32> {
    let s = sharded_slab::Slab::new();
    let k = s.insert(x).unwrap();
    let v = *s.get(k).unwrap();
    vec![v + 1.0]
}

// ---- network ----
#[cfg(crates_socket2)]
fn case(x: f32) -> Vec<f32> {
    let s = socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::DGRAM, None);
    vec![s.is_ok() as u8 as f32 + x]
}
#[cfg(crates_mio)]
fn case(x: f32) -> Vec<f32> {
    let poll = mio::Poll::new();
    vec![poll.is_ok() as u8 as f32 + x]
}
#[cfg(crates_tungstenite)]
fn case(x: f32) -> Vec<f32> {
    let m = tungstenite::Message::text(format!("{x}"));
    let mut frame = Vec::new();
    tungstenite::protocol::frame::Frame::message(m.into_data(), tungstenite::protocol::frame::coding::OpCode::Data(tungstenite::protocol::frame::coding::Data::Text), true).format(&mut frame).unwrap();
    vec![frame.len() as f32]
}
#[cfg(crates_rosc)]
fn case(x: f32) -> Vec<f32> {
    let p = rosc::OscPacket::Message(rosc::OscMessage { addr: "/goofi/a".into(), args: vec![rosc::OscType::Float(x)] });
    let bytes = rosc::encoder::encode(&p).unwrap();
    match rosc::decoder::decode_udp(&bytes) {
        Ok((_, rosc::OscPacket::Message(m))) => vec![bytes.len() as f32, m.args[0].clone().float().unwrap_or(-1.0)],
        _ => vec![-1.0],
    }
}

// ---- serial ----
#[cfg(crates_serialport)]
fn case(x: f32) -> Vec<f32> {
    // The list of ports: none in a container; the reply is the call's success.
    vec![serialport::available_ports().is_ok() as u8 as f32 + x]
}

// ---- time ----
#[cfg(crates_chrono)]
fn case(x: f32) -> Vec<f32> {
    let now = chrono::Utc::now();
    let t = chrono::DateTime::from_timestamp(86400 * (x as i64 + 1), 0).unwrap();
    vec![(now.timestamp() > 0) as u8 as f32, t.format("%Y%m%d").to_string().parse::<f32>().unwrap()]
}
#[cfg(crates_time)]
fn case(x: f32) -> Vec<f32> {
    let now = time::OffsetDateTime::now_utc();
    let t = time::OffsetDateTime::from_unix_timestamp(86400 * (x as i64 + 1)).unwrap();
    vec![(now.unix_timestamp() > 0) as u8 as f32, t.day() as f32]
}
#[cfg(crates_humantime)]
fn case(x: f32) -> Vec<f32> {
    let text = humantime::format_duration(std::time::Duration::from_secs(3600 + x as u64)).to_string();
    vec![text.len() as f32]
}
#[cfg(crates_jiff)]
fn case(x: f32) -> Vec<f32> {
    let now = jiff::Timestamp::now();
    let t = jiff::Timestamp::from_second(86400 * (x as i64 + 1)).unwrap();
    vec![(now.as_second() > 0) as u8 as f32, t.to_string().len() as f32]
}

// ---- logging ----
#[cfg(crates_log)]
fn case(x: f32) -> Vec<f32> {
    log::info!("value {x}");
    vec![x + 1.0]
}
#[cfg(crates_env_logger)]
fn case(x: f32) -> Vec<f32> {
    let _ = env_logger::builder().is_test(true).try_init();
    log::info!("value {x}");
    vec![x + 1.0]
}
#[cfg(crates_tracing)]
fn case(x: f32) -> Vec<f32> {
    tracing::info!(value = x, "a value");
    vec![x + 1.0]
}
#[cfg(crates_tracing_subscriber)]
fn case(x: f32) -> Vec<f32> {
    let _ = tracing_subscriber::fmt().with_max_level(tracing::Level::WARN).try_init();
    tracing::info!(value = x, "a value");
    vec![x + 1.0]
}

// ---- text ----
#[cfg(crates_unicode_segmentation)]
fn case(x: f32) -> Vec<f32> {
    use unicode_segmentation::UnicodeSegmentation;
    vec!["goofi née 🎛️".graphemes(true).count() as f32 + x]
}
#[cfg(crates_aho_corasick)]
fn case(x: f32) -> Vec<f32> {
    let ac = aho_corasick::AhoCorasick::new(["alpha", "beta"]).unwrap();
    vec![ac.find_iter("alpha beta gamma alpha").count() as f32 + x]
}
#[cfg(crates_nom)]
fn case(x: f32) -> Vec<f32> {
    use nom::Parser;
    let text = format!("{}abc", 12 + x as u32);
    let r: nom::IResult<&str, &str> = nom::character::complete::digit1.parse(&text);
    vec![r.map(|(_, d)| d.parse::<f32>().unwrap_or(-1.0)).unwrap_or(-1.0)]
}
#[cfg(crates_strsim)]
fn case(x: f32) -> Vec<f32> {
    vec![strsim::levenshtein("goofi", "goofy") as f32 + x]
}
#[cfg(crates_unicode_width)]
fn case(x: f32) -> Vec<f32> {
    use unicode_width::UnicodeWidthStr;
    vec!["goofi 日本".width() as f32 + x]
}
#[cfg(crates_encoding_rs)]
fn case(x: f32) -> Vec<f32> {
    let (text, _, bad) = encoding_rs::WINDOWS_1252.decode(&[0x67, 0x6f, 0x6f, 0x66, 0x69, 0xe9]);
    vec![text.chars().count() as f32 + x, bad as u8 as f32]
}

// ---- compression and hashes ----
#[cfg(crates_flate2)]
fn case(x: f32) -> Vec<f32> {
    use std::io::{Read, Write};
    let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    e.write_all(&vec![x as u8; 1000]).unwrap();
    let packed = e.finish().unwrap();
    let mut back = Vec::new();
    flate2::read::ZlibDecoder::new(&packed[..]).read_to_end(&mut back).unwrap();
    vec![packed.len() as f32, back.len() as f32]
}
#[cfg(crates_crc32fast)]
fn case(x: f32) -> Vec<f32> {
    vec![(crc32fast::hash(&x.to_le_bytes()) % 100000) as f32]
}
#[cfg(crates_sha2)]
fn case(x: f32) -> Vec<f32> {
    use sha2::Digest;
    let d = sha2::Sha256::digest(x.to_le_bytes());
    vec![d[0] as f32, d[31] as f32]
}
#[cfg(crates_lz4_flex)]
fn case(x: f32) -> Vec<f32> {
    let packed = lz4_flex::compress_prepend_size(&vec![x as u8; 1000]);
    let back = lz4_flex::decompress_size_prepended(&packed).unwrap();
    vec![packed.len() as f32, back.len() as f32]
}

// ---- errors, hardware ----
#[cfg(crates_anyhow)]
fn case(x: f32) -> Vec<f32> {
    use anyhow::Context;
    let r: anyhow::Result<f32> = "x".parse::<f32>().context("a number");
    vec![r.is_err() as u8 as f32 + x, format!("{:#}", r.unwrap_err()).len() as f32]
}
#[cfg(crates_num_cpus)]
fn case(x: f32) -> Vec<f32> {
    vec![(num_cpus::get() > 0) as u8 as f32 + x]
}
