//! What every format's link shares: what it asks of the process it links into ([`Host`]), and
//! the names the loader itself reads.
/// What the linker asks of the process it links into: each system's host answers (`os`).
pub trait Host {
    /// The address of `name` (its C name) outside the image: an export of the runtime library,
    /// a C symbol it lends, or a symbol of the process.
    fn find(&mut self, name: &str) -> Option<u64>;
    /// The system's handle of a thread-local variable of the runtime library (std's own).
    fn thread_local(&mut self, _name: &str) -> Option<Var> {
        None
    }
    /// The resolver of a TLS descriptor, where the system has descriptors (ELF AArch64).
    fn tls_entry(&mut self) -> Option<u64> {
        None
    }
}

/// The system's handle of a thread-local variable of the runtime library.
#[derive(Clone, Copy, Debug)]
pub enum Var {
    #[cfg_attr(not(target_os = "linux"), expect(dead_code, reason = "only the Linux host makes one"))]
    /// ELF: glibc's pair (module id, offset).
    Pair(u64, u64),
    #[cfg_attr(not(target_os = "macos"), expect(dead_code, reason = "only the macOS host makes one"))]
    /// macOS: the address of the variable's descriptor.
    Descriptor(u64),
}

/// Why a name that nothing answers for is refused.
pub(crate) fn missing(name: &str) -> String {
    format!("`{name}` is neither a symbol of the runtime library nor a C symbol of the process")
}

/// The refusal of an object that declares thread-local data: the loader gives an image no
/// thread-local block. The thread-locals of std, which the runtime library holds, are reached.
pub(crate) fn own_thread_local(section: &str) -> String {
    format!("the object has thread-local data of its own (section `{section}`): a node keeps its state in its struct")
}

/// Is `name` the build tag of a runtime library: `goofi_rt_tag_<hex>`.
pub fn tag(name: &str) -> bool {
    name.starts_with("goofi_rt_tag_")
}

/// Is a defined global `name` (its C name: a Mach-O object's leading underscore removed) an entry
/// the host may look up: what a cdylib exports. A cdylib exports the `#[no_mangle]` and
/// `#[export_name]` items of its crates, and no Rust-mangled name. The names rustc and LLVM give
/// to their own globals across codegen units are not entries: anonymous constants (`anon.*`,
/// `alloc_*`), the personality reference (`DW.ref.*`) and the Windows import cells (`__imp_*`).
pub(crate) fn entry(name: &str) -> bool {
    const INTERNAL: &[&str] = &["_R", "_ZN", "__imp_", "anon.", "alloc_", "DW.ref.", ".L", "GCC_except_table", "__unnamed_", "__rust", "rust_eh_personality", "__real@", "__xmm@", "__ymm@"];
    !name.is_empty() && !INTERNAL.iter().any(|p| name.starts_with(p)) && !tag(name)
}
