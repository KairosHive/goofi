//! r7/G: open the library `lib` (a name or a path) with libloading and look up `symbol`: the
//! call a GPU crate makes for its driver API (ash for `libvulkan.so.1`, the D3D12 runtime, Metal).
//! Under the system grant the open goes to goofi's checked loader.

/// 1.0 when the library opens and has `symbol`, else the loader's error.
pub fn probe(lib: &str, symbol: &str) -> Result<f32, String> {
    // SAFETY: a library of the GPU stack; its initialisers are the system's; the symbol is only
    // looked up, never called.
    unsafe {
        let library = libloading::Library::new(lib).map_err(|e| format!("libloading: {e}"))?;
        let name = format!("{symbol}\0");
        library.get::<unsafe extern "C" fn()>(name.as_bytes()).map_err(|e| format!("libloading: {e}"))?;
        std::mem::forget(library);
    }
    Ok(1.0)
}
