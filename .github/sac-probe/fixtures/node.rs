//! A node in the smallest form: one exported function, built to WebAssembly on this machine.
#[no_mangle]
pub extern "C" fn answer(x: i32) -> i32 {
    x + 1000
}
