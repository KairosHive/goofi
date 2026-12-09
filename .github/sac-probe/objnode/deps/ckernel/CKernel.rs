//! r6/D: a probe node that calls C code through the dependency `ckernel`. Input [0]:
//! [crc("123456789") hi, lo, crc(100000 bytes) hi, lo, low-pass sum of 1000 steps].
use probe_sdk::Node;

#[derive(Default)]
pub struct CKernel;

impl Node for CKernel {
    fn process(&mut self, _input: &[f32]) -> Vec<f32> {
        let check = ckernel::crc32(b"123456789");
        let data: Vec<u8> = (0..100_000u32).map(|i| (i * 7 + i / 255) as u8).collect();
        let long = ckernel::crc32(&data);
        let mut x = vec![1.0f32; 1000];
        let sum = ckernel::lowpass(&mut x, 0.01);
        vec![(check >> 16) as f32, (check & 0xffff) as f32, (long >> 16) as f32, (long & 0xffff) as f32, sum as f32]
    }
}
