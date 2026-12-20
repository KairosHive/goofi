//! What every format's link shares: what it asks of the process it links into ([`Host`]) and
//! where an outside name comes from ([`outside`]).

use crate::objload::System;

/// What the linker asks of the process it links into: each system's host answers (`os`).
pub trait Host {
    /// The address of `name` (its C name) outside the image, and whether the runtime library
    /// defines it.
    fn find(&mut self, name: &str) -> Option<(u64, bool)>;
    /// A place for the image's own thread-local block in every thread. `template` is the
    /// block's initial bytes, whole, in the image at address `at`.
    fn tls_block(&mut self, template: &[u8], at: u64, align: usize) -> Result<Block, String>;
    /// The system's handle of a thread-local variable of the runtime library (std's own).
    fn thread_local(&mut self, _name: &str) -> Option<Var> {
        None
    }
    /// The function the image's thread-local accesses call, where the system has one:
    /// `__tls_get_addr` (ELF x86-64) or the TLS descriptor resolver (ELF AArch64).
    fn tls_entry(&mut self) -> Option<u64> {
        None
    }
    /// The address an image binds in place of std's own function at `real`: the runtime's
    /// forward `which` (`holds::Taken::forwards`), once the runtime knows `real`.
    fn forward(&mut self, which: usize, real: u64) -> Option<u64>;
}

/// Where the system keeps an image's own thread-local block: the one fact of its thread-local
/// model that the link needs.
#[derive(Clone, Copy, Debug)]
pub enum Block {
    #[cfg_attr(not(target_os = "linux"), expect(dead_code, reason = "only the Linux host makes one"))]
    /// ELF: at this offset from the thread pointer in every thread. An access is rewritten to
    /// the local-exec form.
    Fixed(i64),
    #[cfg_attr(not(windows), expect(dead_code, reason = "only the Windows host makes one"))]
    /// Windows: in the runtime library's per-thread block: that library's TLS index, and the
    /// offset of the image's block in it. The node's own access sequence (`_tls_index`, the
    /// TEB's thread-local array, a section-relative offset) then reads it unchanged.
    Index(u32, u64),
    #[cfg_attr(not(target_os = "macos"), expect(dead_code, reason = "only the macOS host makes one"))]
    /// macOS: behind a key: the thunk and the key that every descriptor of the image gets,
    /// and the offset of the image's block in what the key holds.
    Key(u64, u64, u64),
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
    format!("`{name}` is neither a symbol of the runtime library nor one of the C symbols a node may use")
}

/// The address of the outside name `name` (its C name on `system`), the same on every system:
/// from the runtime library, else a C symbol of the loader's list from the process. `Ok(None)`:
/// nothing has it, which a weak reference allows. `Err`: the name has an address that a node
/// may not use.
pub(crate) fn outside(name: &str, system: System, host: &mut dyn Host) -> Result<Option<u64>, String> {
    if let Some(taken) = crate::objload::holds::Taken::of(name) {
        return taken_by_runtime(name, taken, host).map(Some);
    }
    match host.find(name) {
        Some((addr, true)) => Ok(Some(addr)),
        Some((addr, false)) if crate::objload::system_symbol(name, system) => Ok(Some(addr)),
        Some(_) => Err(missing(name)),
        None => Ok(None),
    }
}

/// A name of std that the runtime takes over (`holds`): the runtime's function, which forwards
/// to std's own where it must.
fn taken_by_runtime(name: &str, taken: crate::objload::holds::Taken, host: &mut dyn Host) -> Result<u64, String> {
    let ours = match host.find(taken.runtime()) {
        Some((addr, true)) => addr,
        _ => return Err(format!("`{name}` is taken over by the runtime library, which has no `{}`", taken.runtime())),
    };
    let Some(which) = taken.forwards() else { return Ok(ours) };
    match host.find(name) {
        Some((real, true)) => host.forward(which, real).ok_or_else(|| format!("the runtime library did not take `{name}`")),
        _ => Err(missing(name)),
    }
}
