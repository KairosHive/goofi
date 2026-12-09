//! The broken variant: the same dependency linked by the machine's linker into a DLL (a dylib on
//! macOS). Smart App Control and the stand-in policy refuse it: it is unsigned and was made here.
#[no_mangle]
pub extern "C" fn victim_answer() -> u32 {
    zdep::checked_sqrt(1764.0) as u32
}
