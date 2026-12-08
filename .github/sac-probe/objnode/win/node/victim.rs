// The broken variant: the same kind of code as a DLL that rustc and a linker make on this
// machine. No certificate signs it, so the policy refuses to load it.
#[no_mangle]
pub extern "C" fn victim_answer() -> u32 {
    42
}
