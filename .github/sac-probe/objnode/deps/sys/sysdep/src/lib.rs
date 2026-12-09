//! The bundle's own helper crate: what a device crate does that a node file may not write, a
//! library opened by the crate itself (`libloading`, as wgpu opens Vulkan).

/// Open the system library `name` by the crate's own `dlopen` or `LoadLibraryExW`, find the C
/// function `cos` in it and call it with 0: 1 when the library answered.
pub fn cos_from(name: &str) -> Result<f64, String> {
    // SAFETY: `cos` of the C math library is `extern "C" fn(f64) -> f64`; opening a system
    // library runs its initializers, which the system's own programs run too.
    unsafe {
        let lib = libloading::Library::new(name).map_err(|e| e.to_string())?;
        let cos: libloading::Symbol<unsafe extern "C" fn(f64) -> f64> = lib.get(b"cos\0").map_err(|e| e.to_string())?;
        Ok(cos(0.0))
    }
}

/// The state of a new CoreBluetooth central manager (`CBManagerState`: 0 unknown, 1 resetting,
/// 2 unsupported, 3 unauthorized, 4 powered off, 5 powered on), read right after it is made:
/// the framework answers the first state later, on its queue, so this is usually 0.
#[cfg(target_os = "macos")]
pub fn ble_state() -> isize {
    // SAFETY: `new` and `state` of CBCentralManager take no argument and answer plain values.
    unsafe { objc2_core_bluetooth::CBCentralManager::new().state().0 }
}
