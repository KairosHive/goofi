//! What every format's link shares: what it asks of the process it links into ([`Host`]) and
//! where an outside name comes from ([`outside`]).

use crate::{Stats, System};

/// What the linker asks of the process it links into. The dry run of a test answers with
/// made-up values.
pub trait Host {
    /// The address of `name` (its C name) outside the image, and whether the runtime library
    /// defines it.
    fn find(&mut self, name: &str) -> Option<(u64, bool)>;
    /// A name of the system class (`caps::system_import`) when the image has the system grant:
    /// its address in the libraries of the grant, or why it has none. None: not such a name, or
    /// no grant; the name then takes the runtime's path.
    fn granted(&mut self, _name: &str) -> Option<Result<u64, String>> {
        None
    }
    /// A place for the image's own thread-local block in every thread. `template` is the
    /// block's initial bytes, whole, in the image at address `at`.
    fn tls_block(&mut self, _template: &[u8], _at: u64, _align: usize) -> Result<Block, String> {
        Ok(Block::Module(0))
    }
    /// The system's handle of a thread-local variable of the runtime library (std's own).
    fn thread_local(&mut self, _name: &str) -> Option<Var> {
        None
    }
    /// The function the image's thread-local accesses call, where the system has one:
    /// `__tls_get_addr` (ELF x86-64) or the TLS descriptor resolver (ELF AArch64).
    fn tls_entry(&mut self) -> Option<u64> {
        None
    }
    /// The Objective-C selector for `name` (`sel_registerName` of the grant's libobjc),
    /// for a slot of `__objc_selrefs`. None: the image has no library that registers selectors.
    fn selector(&mut self, _name: &str) -> Option<u64> {
        None
    }
    /// The address an image binds in place of std's own function at `real`: `ours`, the
    /// runtime's forward `which` (`holds::Taken::forwards`), once the runtime knows `real`.
    /// The dry run of a test has no runtime to tell.
    fn forward(&mut self, _which: usize, _real: u64, ours: u64) -> Option<u64> {
        Some(ours)
    }
}

/// Where the system keeps an image's own thread-local block: the one fact of its thread-local
/// model that the link needs.
#[derive(Clone, Copy, Debug)]
pub enum Block {
    /// ELF: at this offset from the thread pointer in every thread. An access is rewritten to
    /// the local-exec form.
    Fixed(i64),
    /// ELF: wherever the thread-local entry puts it for this module word. An access keeps its
    /// call.
    Module(u64),
    /// Windows: in the runtime library's per-thread block: that library's TLS index, and the
    /// offset of the image's block in it. The node's own access sequence (`_tls_index`, the
    /// TEB's thread-local array, a section-relative offset) then reads it unchanged.
    Index(u32, u64),
    /// macOS: behind a key: the thunk and the key that every descriptor of the image gets.
    Key(u64, u64),
}

/// The system's handle of a thread-local variable of the runtime library.
#[derive(Clone, Copy, Debug)]
pub enum Var {
    /// ELF: glibc's pair (module id, offset).
    Pair(u64, u64),
    /// macOS: the address of the variable's descriptor.
    Descriptor(u64),
}

/// A host that finds names with `find`, with no grant and no thread-locals.
pub struct Finds<F>(F);

/// [`Finds`] of a closure.
pub fn finds<F: FnMut(&str) -> Option<(u64, bool)>>(find: F) -> Finds<F> {
    Finds(find)
}

impl<F: FnMut(&str) -> Option<(u64, bool)>> Host for Finds<F> {
    fn find(&mut self, name: &str) -> Option<(u64, bool)> {
        (self.0)(name)
    }
}

/// Why a name that nothing answers for is refused.
pub(crate) fn missing(name: &str) -> String {
    format!("`{name}` is neither a symbol of the runtime library nor one of the C symbols a node may use")
}

/// The address of the outside name `name` (its C name on `system`), the same on every system:
/// from the grant's libraries when the grant holds it, else from the runtime library, else a C
/// symbol of the loader's list from the process. `Ok(None)`: nothing has it, which a weak
/// reference allows. `Err`: the name has an address that a node may not use, or the grant's
/// libraries refuse it (a weak reference allows that as well).
pub(crate) fn outside(name: &str, weak: bool, system: System, host: &mut dyn Host, stats: &mut Stats) -> Result<Option<u64>, String> {
    if let Some(taken) = crate::holds::Taken::of(name) {
        return taken_by_runtime(name, taken, host, stats).map(Some);
    }
    if let Some(found) = host.granted(name) {
        stats.from_system += 1;
        return match found {
            Ok(addr) => Ok(Some(addr)),
            Err(_) if weak => Ok(None),
            Err(why) => Err(why),
        };
    }
    match host.find(name) {
        Some((addr, true)) => {
            stats.from_runtime += 1;
            Ok(Some(addr))
        }
        Some((addr, false)) if crate::system_symbol(name, system) => {
            stats.from_system += 1;
            Ok(Some(addr))
        }
        Some(_) => Err(missing(name)),
        None => Ok(None),
    }
}

/// A name of std that the runtime takes over (`holds`): the runtime's function, which forwards
/// to std's own where it must.
fn taken_by_runtime(name: &str, taken: crate::holds::Taken, host: &mut dyn Host, stats: &mut Stats) -> Result<u64, String> {
    let ours = match host.find(taken.runtime()) {
        Some((addr, true)) => addr,
        _ => return Err(format!("`{name}` is taken over by the runtime library, which has no `{}`", taken.runtime())),
    };
    stats.from_runtime += 1;
    let Some(which) = taken.forwards() else { return Ok(ours) };
    match host.find(name) {
        Some((real, true)) => host.forward(which, real, ours).ok_or_else(|| format!("the runtime library did not take `{name}`")),
        _ => Err(missing(name)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A host that answers one granted name, one refused name, and what `find` is given.
    struct Fake(Option<(u64, bool)>);

    impl Host for Fake {
        fn find(&mut self, _name: &str) -> Option<(u64, bool)> {
            self.0
        }
        fn granted(&mut self, name: &str) -> Option<Result<u64, String>> {
            match name {
                "granted" => Some(Ok(7)),
                "refused" => Some(Err("the grant's libraries do not have it".into())),
                _ => None,
            }
        }
    }

    /// r11/U: one order on every system. The grant's libraries answer first; then the runtime
    /// library; then a C symbol of the list. An address that is neither is a refusal, also for a
    /// weak reference; a name that nothing has is `None`; a weak reference forgives the grant's
    /// refusal alone.
    #[test]
    fn outside_names_resolve_in_one_order() {
        for system in [System::Linux, System::Windows, System::Macos] {
            let mut stats = Stats::default();
            // The runtime would answer too: the grant wins.
            assert_eq!(outside("granted", false, system, &mut Fake(Some((9, true))), &mut stats), Ok(Some(7)));
            assert_eq!(outside("refused", false, system, &mut Fake(None), &mut stats), Err("the grant's libraries do not have it".into()));
            assert_eq!(outside("refused", true, system, &mut Fake(None), &mut stats), Ok(None));
            assert_eq!(outside("of_the_runtime", false, system, &mut Fake(Some((9, true))), &mut stats), Ok(Some(9)));
            assert_eq!((stats.from_system, stats.from_runtime), (3, 1));
            // `memcpy` is on the list of every system; a name on no list has an address in the
            // process and is refused all the same, weak or not.
            assert_eq!(outside("memcpy", false, system, &mut Fake(Some((11, false))), &mut stats), Ok(Some(11)));
            assert_eq!(outside("goofi_no_such_name", false, system, &mut Fake(Some((11, false))), &mut stats), Err(missing("goofi_no_such_name")));
            assert_eq!(outside("goofi_no_such_name", true, system, &mut Fake(Some((11, false))), &mut stats), Err(missing("goofi_no_such_name")));
            assert_eq!(outside("goofi_no_such_name", false, system, &mut Fake(None), &mut stats), Ok(None));
        }
    }
}
