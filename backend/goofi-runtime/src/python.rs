//! The manager side of both Python node tiers, behind one `Node` trait.

/// The subprocess tier: `RemoteNode` and the exchange round trip to a child interpreter.
pub mod subproc;

/// The in-process tier: `PyNode` and the param-expression evaluator. Links libpython.
#[cfg(feature = "embed")]
pub mod inproc;

/// Registers the `goofi` module into the inittab, which must happen BEFORE the interpreter
/// initializes — so every Python entry point in this crate attaches through [`attach`].
#[cfg(feature = "embed")]
mod pyinit {
    use std::sync::Once;

    use goofi_pymod::goofi as goofi_module;
    use pyo3::prelude::*;

    fn ensure_goofi_module() {
        static INIT: Once = Once::new();
        INIT.call_once(|| {
            pyo3::append_to_inittab!(goofi_module);
            // The first import of `signal` claims a SIGINT the C runtime still has at SIG_DFL.
            // On Windows that is always so, and the runtime's console handler would then swallow
            // Ctrl+C before goofi's. Import it once here, on the thread that initializes Python,
            // and give SIGINT back.
            #[cfg(windows)]
            Python::attach(|py| {
                let _ = py.run(c"import signal\nsignal.signal(signal.SIGINT, signal.SIG_DFL)", None, None);
            });
            // The venv's site-packages, added as `site` adds one: its `.pth` files are processed,
            // which a `PYTHONPATH` entry's never are (pywin32, editable installs).
            let venv = goofi_supervisor::layout::runtime().python_ft();
            if let Some(site) = goofi_supervisor::layout::site_packages(&venv) {
                Python::attach(|py| {
                    let add = || -> PyResult<()> {
                        let module = py.import("site")?;
                        module.getattr("addsitedir")?.call1((site.display().to_string(),))?;
                        Ok(())
                    };
                    if let Err(e) = add() {
                        eprintln!("the embedded interpreter did not take its site-packages: {e}");
                    }
                });
            }
        });
    }

    /// A thread's Python state, made at its first attach and kept until the thread ends. Without
    /// one held, every attach would make a state and tear it down again, heap purge included.
    ///
    /// It is given back by [`release`], a thread end hook, and never by a destructor: giving it
    /// back finalizes what other threads freed for this one, and a finalizer may wait on a thread
    /// (an LSL resolver joins its own). In a thread-local's destructor that wait holds the Windows
    /// loader lock and stops every thread start and end in the process. A thread that ends without
    /// the hook leaves its state to the interpreter.
    struct Held {
        gil: pyo3::ffi::PyGILState_STATE,
        tstate: *mut pyo3::ffi::PyThreadState,
    }

    thread_local! {
        static HELD: std::cell::RefCell<Option<Held>> = const { std::cell::RefCell::new(None) };
    }

    /// Give this thread's Python state back, while the thread still runs.
    fn release() {
        let Some(held) = HELD.with(|h| h.borrow_mut().take()) else { return };
        // SAFETY: the state was made by this thread and is detached; an interpreter that is gone
        // or going owns nothing to give back.
        unsafe {
            if pyo3::ffi::Py_IsInitialized() != 0 && pyo3::ffi::Py_IsFinalizing() == 0 {
                pyo3::ffi::PyEval_RestoreThread(held.tstate);
                pyo3::ffi::PyGILState_Release(held.gil);
            }
        }
    }

    /// `Python::attach` preceded by the one-time inittab registration, on a thread that holds
    /// its Python state.
    pub(crate) fn attach<F, R>(f: F) -> R
    where
        F: for<'py> FnOnce(Python<'py>) -> R,
    {
        ensure_goofi_module();
        HELD.with(|held| {
            let mut held = held.borrow_mut();
            if held.is_none() {
                Python::initialize();
                goofi_supervisor::worker::at_end(release);
                // SAFETY: the interpreter is up; ensure makes this thread's state and save
                // detaches it, so the thread holds a state without blocking the interpreter.
                *held = Some(unsafe {
                    let gil = pyo3::ffi::PyGILState_Ensure();
                    let tstate = pyo3::ffi::PyEval_SaveThread();
                    Held { gil, tstate }
                });
            }
        });
        Python::attach(f)
    }
}

#[cfg(feature = "embed")]
pub(crate) use pyinit::attach;

pub mod catalog;
