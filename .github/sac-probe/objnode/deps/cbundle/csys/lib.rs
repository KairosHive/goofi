//! Safe functions over three `-sys` crates whose C code the `cc` crate compiles in their
//! build scripts: zstd (compression), libsoxr (a resampler) and libusb (USB devices). A node file
//! is safe Rust, so it reaches C only through a crate like this one.
use std::ffi::c_void;

/// The zstd library version as a number (10600 for 1.6.0).
pub fn zstd_version() -> u32 {
    // SAFETY: no argument; answers a constant.
    unsafe { zstd_sys::ZSTD_versionNumber() }
}

/// `src` compressed at `level`, as one zstd frame.
pub fn zstd_compress(src: &[u8], level: i32) -> Vec<u8> {
    // SAFETY: `dst` has `bound` bytes; zstd writes at most that and answers the length or an error.
    unsafe {
        let bound = zstd_sys::ZSTD_compressBound(src.len());
        let mut dst = vec![0u8; bound];
        let n = zstd_sys::ZSTD_compress(dst.as_mut_ptr().cast::<c_void>(), bound, src.as_ptr().cast::<c_void>(), src.len(), level);
        assert!(zstd_sys::ZSTD_isError(n) == 0, "zstd: compress failed");
        dst.truncate(n);
        dst
    }
}

/// One zstd frame decompressed into at most `cap` bytes.
pub fn zstd_decompress(src: &[u8], cap: usize) -> Vec<u8> {
    // SAFETY: as above.
    unsafe {
        let mut dst = vec![0u8; cap];
        let n = zstd_sys::ZSTD_decompress(dst.as_mut_ptr().cast::<c_void>(), cap, src.as_ptr().cast::<c_void>(), src.len());
        assert!(zstd_sys::ZSTD_isError(n) == 0, "zstd: decompress failed");
        dst.truncate(n);
        dst
    }
}

/// Mono `input` at `from` Hz resampled to `to` Hz by libsoxr (high quality, one shot).
pub fn soxr_resample(input: &[f32], from: f64, to: f64) -> Vec<f32> {
    let cap = (input.len() as f64 * to / from).ceil() as usize + 16;
    let mut out = vec![0f32; cap];
    let (mut idone, mut odone) = (0usize, 0usize);
    // SAFETY: the buffers have the lengths given; the specs are values libsoxr makes.
    unsafe {
        let io = soxr_sys::soxr_io_spec(soxr_sys::soxr_datatype_t_SOXR_FLOAT32_I, soxr_sys::soxr_datatype_t_SOXR_FLOAT32_I);
        let q = soxr_sys::soxr_quality_spec(soxr_sys::SOXR_20_BITQ as _, 0);
        let err = soxr_sys::soxr_oneshot(from, to, 1, input.as_ptr().cast(), input.len(), &mut idone, out.as_mut_ptr().cast(), cap, &mut odone, &io, &q, std::ptr::null());
        assert!(err.is_null(), "soxr: {}", std::ffi::CStr::from_ptr(err).to_string_lossy());
    }
    out.truncate(odone);
    out
}

/// libusb: `[version, devices]`, or `[version, -error]` when libusb cannot list devices; `[]`
/// when the bundle was built without the feature `usb`.
pub fn usb() -> Vec<f32> {
    #[cfg(feature = "usb")]
    {
        vec![usb_version() as f32, usb_devices().map_or_else(|e| e as f32, |n| n as f32)]
    }
    #[cfg(not(feature = "usb"))]
    {
        Vec::new()
    }
}

#[cfg(feature = "usb")]
/// The USB devices libusb lists, or libusb's error code.
pub fn usb_devices() -> Result<usize, i32> {
    // SAFETY: one context made and ended here; the list is freed with its devices.
    unsafe {
        let mut ctx = std::ptr::null_mut();
        let rc = libusb1_sys::libusb_init(&mut ctx);
        if rc != 0 {
            return Err(rc);
        }
        let mut list = std::ptr::null();
        let n = libusb1_sys::libusb_get_device_list(ctx, &mut list);
        if n >= 0 {
            libusb1_sys::libusb_free_device_list(list, 1);
        }
        libusb1_sys::libusb_exit(ctx);
        if n < 0 {
            Err(n as i32)
        } else {
            Ok(n as usize)
        }
    }
}

#[cfg(feature = "usb")]
/// The libusb version as `major*10000 + minor*100 + micro`.
pub fn usb_version() -> u32 {
    // SAFETY: answers a pointer to a static record.
    let v = unsafe { &*libusb1_sys::libusb_get_version() };
    v.major as u32 * 10000 + v.minor as u32 * 100 + v.micro as u32
}
