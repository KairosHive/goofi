//! The names of std that the runtime library takes over for an image (`probe_rt::hook::holds`),
//! so that the image stays mapped exactly as long as code of it can run, and no longer.
//!
//! Code of a dropped image can still run for three reasons, each a name the image binds:
//! - a thread the image started has not ended: std's `Thread::new` of the system's thread
//!   module, called on the starting thread, and `ChildSpawnHooks::inherit_and_run`, the first
//!   call of the new thread into std ([`Taken::Start`], [`Taken::Enter`]);
//! - a thread holds a value of the image's `thread_local!` whose destructor is code of the
//!   image: std's `destructors::register` ([`Taken::Register`]);
//! - the panic hook (or a spawn hook) is a closure of the image: the gate refuses the names
//!   (class `hooks`), and an image loaded without the gate is pinned (`crate::outlives`).
//!
//! Each name of the first two binds to a function of the runtime library in place of std's. The
//! runtime counts a hold for each such thread and value, runs a value's destructor on its own
//! thread (at the thread's exit, or at a drain of the host where no node code is on the stack),
//! and calls the loader's release when the image is dropped and holds nothing more. One rule on
//! every system; the names differ by system only in the module of std that defines them.

use crate::os::Runtime;

/// A name of std that the runtime library takes over.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Taken {
    /// `std::sys::thread::<system>::Thread::new`: std starts a thread.
    Start,
    /// `std::thread::spawnhook::ChildSpawnHooks::inherit_and_run`: a thread's first call.
    Enter,
    /// `std::sys::thread_local::destructors::<system>::register`.
    Register,
}

impl Taken {
    /// The name of std that `name` (a C name, v0 mangling) is, when it is one of them.
    pub(crate) fn of(name: &str) -> Option<Taken> {
        // v0 spells each identifier of a path with its length; the crate is `std`.
        if name.ends_with("6Thread3new") && name.contains("_3std3sys6thread") {
            Some(Taken::Start)
        } else if name.ends_with("15inherit_and_run") && name.contains("_3std6thread9spawnhook") {
            Some(Taken::Enter)
        } else if name.ends_with("8register") && name.contains("_3std3sys12thread_local11destructors") {
            Some(Taken::Register)
        } else {
            None
        }
    }

    /// The runtime library's function of the same signature.
    pub(crate) fn runtime(self) -> &'static str {
        match self {
            Taken::Start => "goofi_rt_thread_start",
            Taken::Enter => "goofi_rt_thread_enter",
            Taken::Register => "goofi_rt_tls_register",
        }
    }

    /// A forward of the runtime calls std's own function after its hold: its number there.
    pub(crate) fn forwards(self) -> Option<usize> {
        match self {
            Taken::Start => Some(0),
            Taken::Enter => Some(1),
            Taken::Register => None,
        }
    }
}

/// The runtime library's functions of the holds, looked up by name once, when the runtime
/// library opens: a lookup costs microseconds on macOS, and a load needs two to four.
#[derive(Clone, Copy, Default)]
pub(crate) struct Hooks {
    add: Option<extern "C" fn(usize, usize, usize, usize) -> usize>,
    drop: Option<unsafe extern "C" fn(usize, unsafe extern "C" fn(usize), usize) -> bool>,
    forward: Option<extern "C" fn(usize, usize) -> usize>,
    drain: Option<extern "C" fn()>,
    held: Option<extern "C" fn() -> usize>,
}

impl Hooks {
    /// The functions of `symbol`, a lookup in the runtime library.
    pub(crate) fn of(symbol: &dyn Fn(&str) -> Option<*const u8>) -> Hooks {
        // SAFETY: the runtime's functions of `hook::holds`, with these C signatures.
        unsafe {
            Hooks {
                add: symbol("goofi_rt_image_add").map(|f| std::mem::transmute::<*const u8, extern "C" fn(usize, usize, usize, usize) -> usize>(f)),
                drop: symbol("goofi_rt_image_drop").map(|f| std::mem::transmute::<*const u8, unsafe extern "C" fn(usize, unsafe extern "C" fn(usize), usize) -> bool>(f)),
                forward: symbol("goofi_rt_forward").map(|f| std::mem::transmute::<*const u8, extern "C" fn(usize, usize) -> usize>(f)),
                drain: symbol("goofi_rt_drain").map(|f| std::mem::transmute::<*const u8, extern "C" fn()>(f)),
                held: symbol("goofi_rt_images_held").map(|f| std::mem::transmute::<*const u8, extern "C" fn() -> usize>(f)),
            }
        }
    }
}

/// Point the runtime's forward `which` at std's own function `real`: the address the image
/// then binds, or None when the runtime has no forwards or knows another `real`.
pub(crate) fn forward(rt: &Runtime, which: usize, real: u64) -> Option<u64> {
    let at = (rt.hooks().forward?)(which, real as usize);
    (at != 0).then_some(at as u64)
}

/// The runtime library's record of one image (`goofi_rt_image_add`).
pub(crate) struct Held {
    record: usize,
    drop: unsafe extern "C" fn(usize, unsafe extern "C" fn(usize), usize) -> bool,
}

impl Held {
    /// The image's code is `code`, its writable data `data` (start, length). None: the runtime
    /// has no records of images.
    pub(crate) fn add(rt: &Runtime, code: (usize, usize), data: (usize, usize)) -> Option<Held> {
        let hooks = rt.hooks();
        let (add, drop) = (hooks.add?, hooks.drop?);
        Some(Held { record: add(code.0, code.1, data.0, data.1), drop })
    }

    /// The image is dropped: `gone` goes now when nothing holds the image, else when the last
    /// hold goes, on that hold's thread.
    pub(crate) fn drop_with<T: Send>(self, gone: Box<T>) {
        unsafe extern "C" fn release<T>(ctx: usize) {
            // SAFETY: the box `drop_with` gave, released once.
            drop(unsafe { Box::from_raw(ctx as *mut T) });
        }
        let ctx = Box::into_raw(gone);
        // SAFETY: the record `add` made, given once; `release::<T>` takes back `ctx` once.
        if unsafe { (self.drop)(self.record, release::<T>, ctx as usize) } {
            // SAFETY: nothing holds the image: the runtime does not call `release`.
            drop(unsafe { Box::from_raw(ctx) });
        }
    }
}

/// Run the calling thread's destructors of values of dropped images (`goofi_rt_drain`). The host
/// calls it on its own threads where no code of a node is on the stack (an engine thread after
/// a settle). A thread that ends runs them by itself.
pub fn drain(rt: &Runtime) {
    if let Some(f) = rt.hooks().drain {
        f();
    }
}

/// The dropped images that something still holds (`goofi_rt_images_held`): a thread they
/// started that runs, or a value of theirs on a thread that has not drained or ended.
pub fn held(rt: &Runtime) -> usize {
    rt.hooks().held.map_or(0, |f| f())
}

#[cfg(test)]
mod tests {
    use super::Taken;

    /// The names of std 1.100 that an image binds for a thread and a thread-local destructor,
    /// on each system, and names beside them that are not taken.
    #[test]
    fn the_taken_names() {
        let cases = [
            ("_RNvMs0_NtNtNtCs6dJFaLZZr4u_3std3sys6thread4unixNtB5_6Thread3new", Some(Taken::Start)),
            ("_RNvMs0_NtNtNtCs6dJFaLZZr4u_3std3sys6thread7windowsNtB5_6Thread3new", Some(Taken::Start)),
            ("_RNvMs_NtNtCs6dJFaLZZr4u_3std6thread9spawnhookNtB4_15ChildSpawnHooks15inherit_and_run", Some(Taken::Enter)),
            ("_RNvNtNtNtNtCs6dJFaLZZr4u_3std3sys12thread_local11destructors10linux_like8register", Some(Taken::Register)),
            ("_RNvNtNtNtNtCs6dJFaLZZr4u_3std3sys12thread_local11destructors4list8register", Some(Taken::Register)),
            // The handle of a thread, made by every spawn, is not its start.
            ("_RNvMs_NtNtCs6dJFaLZZr4u_3std6thread6threadNtB4_6Thread3new", None),
            ("_RNvNtNtCs6dJFaLZZr4u_3std6thread9spawnhook15run_spawn_hooks", None),
            ("_RNvMs0_NtNtNtCs6dJFaLZZr4u_3std3sys6thread4unixNtB5_6Thread4join", None),
        ];
        for (name, taken) in cases {
            assert_eq!(Taken::of(name), taken, "{name}");
        }
    }
}
