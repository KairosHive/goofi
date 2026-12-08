//! The same node as a native DLL, built on this machine.
#[no_mangle]
pub extern "C" fn victim_answer() -> u32 {
    1234
}
