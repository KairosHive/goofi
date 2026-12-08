//! What a run-time-built node is today: an unsigned DLL made on this machine.
#[no_mangle]
pub extern "C" fn victim_answer() -> u32 {
    1234
}
