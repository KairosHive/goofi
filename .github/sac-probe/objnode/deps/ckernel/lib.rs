//! r6/D: the Rust side of a dependency with C code: the C functions of `ckernel.c` (compiled by
//! the bundled C compiler to one object) behind safe functions a node file may call.
extern "C" {
    fn r6d_crc32(p: *const u8, n: usize) -> u32;
    fn r6d_lowpass(x: *mut f32, n: usize, a: f32) -> f64;
}

/// The CRC-32 (IEEE) of `bytes`, computed by the C code.
pub fn crc32(bytes: &[u8]) -> u32 {
    // SAFETY: the C function reads `n` bytes from `p`.
    unsafe { r6d_crc32(bytes.as_ptr(), bytes.len()) }
}

/// `x` low-pass filtered in place by the C code; the sum of the output.
pub fn lowpass(x: &mut [f32], a: f32) -> f64 {
    // SAFETY: the C function reads and writes `n` values at `x`.
    unsafe { r6d_lowpass(x.as_mut_ptr(), x.len(), a) }
}
