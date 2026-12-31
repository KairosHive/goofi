//! The manager side of Python. A node runs in a child interpreter of its own ([`subproc`]); the
//! embedded free-threaded interpreter evaluates param expressions and nothing else.

pub mod subproc;

mod expr;

pub use expr::PyExprEvaluator;

/// What a launch does for Python, before any use of it. It names each environment's place in
/// its variable, for every child. And it hands the EMBEDDED interpreter its home and its program:
/// pyo3 links `libpython` from the BASE install of the expressions' environment, which is told by
/// `PYTHONHOME`. The program is the environment's: `site` then takes its site-packages and no
/// other, and a `python` on PATH or a site-packages of the user has no part.
pub fn configure_embedded() {
    use goofi_supervisor::layout::{self, PythonEnv};
    layout::name_python_envs();
    // goofi runs its own interpreter, whatever Python the caller's shell names.
    goofi_supervisor::child::EMBEDDED_ONLY.iter().for_each(|key| std::env::remove_var(key));
    let venv = layout::runtime().python(PythonEnv::Expressions);
    if let Some(home) = layout::venv_prefix(&venv) {
        std::env::set_var("PYTHONHOME", home);
    }
    if let Some(python) = layout::venv_python(&venv) {
        std::env::set_var("PYTHONEXECUTABLE", python);
    }
}

/// Every use of the embedded interpreter attaches through [`attach`].
mod pyinit {
    use pyo3::prelude::*;

    /// The first import of `signal` claims a SIGINT the C runtime still has at SIG_DFL. On
    /// Windows that is always so, and the runtime's console handler would then swallow Ctrl+C
    /// before goofi's. Import it once, on the thread that initializes Python, and give SIGINT back.
    fn keep_sigint() {
        #[cfg(windows)]
        {
            static INIT: std::sync::Once = std::sync::Once::new();
            INIT.call_once(|| {
                Python::attach(|py| {
                    let _ = py.run(c"import signal\nsignal.signal(signal.SIGINT, signal.SIG_DFL)", None, None);
                });
            });
        }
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

    /// `Python::attach` on a thread that holds its Python state.
    pub(crate) fn attach<F, R>(f: F) -> R
    where
        F: for<'py> FnOnce(Python<'py>) -> R,
    {
        keep_sigint();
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

pub(crate) use pyinit::attach;
