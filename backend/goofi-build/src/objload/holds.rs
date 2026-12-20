//! The names of std that the runtime library takes over for an image (`goofi_rt::holds`),
//! so that the image stays mapped exactly as long as code of it can run, and no longer.
//!
//! Code of a dropped image can still run for three reasons, each a name the image binds:
//! - a thread the image started has not ended: std's `Thread::new` of the system's thread
//!   module, called on the starting thread, and `ChildSpawnHooks::inherit_and_run`, the first
//!   call of the new thread into std ([`Taken::Start`], [`Taken::Enter`]);
//! - a thread holds a value of the image's `thread_local!` whose destructor is code of the
//!   image: std's `destructors::register` ([`Taken::Register`]);
//! - the panic hook (or a spawn hook) is a closure of the image: the gate refuses the names
//!   (class `hooks`), and an image loaded without the gate is pinned (`outlives`).
//!
//! Each name of the first two binds to a function of the runtime library in place of std's. The
//! runtime counts a hold for each such thread and value, runs a value's destructor on its own
//! thread at the thread's exit,
//! and calls the loader's release when the image is dropped and holds nothing more. One rule on
//! every system; the names differ by system only in the module of std that defines them.

use crate::objload::os::Runtime;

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
    add: Option<extern "C" fn(usize, usize) -> usize>,
    drop: Option<unsafe extern "C" fn(usize, unsafe extern "C" fn(usize), usize) -> bool>,
    forward: Option<extern "C" fn(usize, usize) -> usize>,
}

impl Hooks {
    /// The functions of `symbol`, a lookup in the runtime library.
    pub(crate) fn of(symbol: &dyn Fn(&str) -> Option<*const u8>) -> Hooks {
        // SAFETY: the runtime's functions of `holds`, with these C signatures.
        unsafe {
            Hooks {
                add: symbol("goofi_rt_image_add").map(|f| std::mem::transmute::<*const u8, extern "C" fn(usize, usize) -> usize>(f)),
                drop: symbol("goofi_rt_image_drop").map(|f| std::mem::transmute::<*const u8, unsafe extern "C" fn(usize, unsafe extern "C" fn(usize), usize) -> bool>(f)),
                forward: symbol("goofi_rt_forward").map(|f| std::mem::transmute::<*const u8, extern "C" fn(usize, usize) -> usize>(f)),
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
    /// The image's code is `code` (start, length). None: the runtime has no records of images.
    pub(crate) fn add(rt: &Runtime, code: (usize, usize)) -> Option<Held> {
        let hooks = rt.hooks();
        let (add, drop) = (hooks.add?, hooks.drop?);
        Some(Held { record: add(code.0, code.1), drop })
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
