//! A probe node that calls C code through its dependencies (zstd, libsoxr, libusb). The first
//! input value picks a test:
//!   0: zstd round trip of 256 KiB: [version, input bytes, frame bytes, equal, fnv hi, fnv lo]
//!   1: libsoxr 48 kHz to 44.1 kHz of a sine: [samples, sum, s[100], s[1000], fnv hi, fnv lo]
//!   2: libusb: [version, devices or -error]
//!   3: a panic in the bundle's Rust code after a C call (garbage given to zstd)
//!   4, n: n zstd compressions of 1 MiB at level 3 (the speed row); 5, n: n resamples of 1 s
//!   6: (r8/J) the whole libsoxr output of test 1, for `objhost ccompare`
use probe_sdk::Node;

#[derive(Default)]
pub struct CNode;

fn fnv(bytes: &[u8]) -> [f32; 2] {
    let h = bytes.iter().fold(0x811c_9dc5u32, |h, b| (h ^ *b as u32).wrapping_mul(0x0100_0193));
    [(h >> 16) as f32, (h & 0xffff) as f32]
}

/// Text-like bytes from a fixed seed: words from a small table, so zstd finds matches.
fn corpus(len: usize) -> Vec<u8> {
    const WORDS: [&str; 12] = ["node ", "patch ", "signal ", "audio ", "frame ", "clock ", "graph ", "param ", "slot ", "engine ", "the ", "a "];
    let mut out = Vec::with_capacity(len + 16);
    let mut x = 12345u32;
    while out.len() < len {
        x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
        out.extend_from_slice(WORDS[(x >> 16) as usize % WORDS.len()].as_bytes());
        if (x >> 8) % 17 == 0 {
            out.extend_from_slice(format!("{} ", x % 1000).as_bytes());
        }
    }
    out.truncate(len);
    out
}

fn sine(n: usize) -> Vec<f32> {
    (0..n).map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / 48000.0).sin() * 0.5).collect()
}

impl Node for CNode {
    fn process(&mut self, input: &[f32]) -> Vec<f32> {
        let rounds = input.get(1).copied().unwrap_or(1.0) as usize;
        match input.first().copied().unwrap_or(0.0) as u32 {
            0 => {
                let src = corpus(256 * 1024);
                let frame = csys::zstd_compress(&src, 3);
                let back = csys::zstd_decompress(&frame, src.len());
                let [hi, lo] = fnv(&frame);
                vec![csys::zstd_version() as f32, src.len() as f32, frame.len() as f32, (back == src) as u8 as f32, hi, lo]
            }
            1 => {
                let out = csys::soxr_resample(&sine(4800), 48000.0, 44100.0);
                let bytes: Vec<u8> = out.iter().flat_map(|v| v.to_le_bytes()).collect();
                let [hi, lo] = fnv(&bytes);
                vec![out.len() as f32, out.iter().sum(), out[100], out[1000], hi, lo]
            }
            2 => csys::usb(),
            3 => csys::zstd_decompress(b"not a zstd frame", 64).iter().map(|b| *b as f32).collect(),
            4 => {
                let src = corpus(1024 * 1024);
                let mut n = 0;
                for _ in 0..rounds {
                    n = csys::zstd_compress(std::hint::black_box(&src), 3).len();
                }
                vec![n as f32]
            }
            6 => csys::soxr_resample(&sine(4800), 48000.0, 44100.0),
            _ => {
                let src = sine(48000);
                let mut n = 0;
                for _ in 0..rounds {
                    n = csys::soxr_resample(std::hint::black_box(&src), 48000.0, 44100.0).len();
                }
                vec![n as f32]
            }
        }
    }
}
