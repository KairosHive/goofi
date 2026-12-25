//! Loading a node module + finding its node class — the one implementation the
//! discovery probe and the in-process executor share.

use pyo3::prelude::*;
use pyo3::types::{PyModule, PyType};

use crate::node::Node;

/// Held while a node module's body runs, so no two run at once.
///
/// A package whose `__init__` imports its submodules and whose submodules import back through the
/// package is legal under the GIL — a partially initialized module is visible — and deadlocks
/// without one: two threads entering the cycle at different points each hold the module lock the
/// other wants, and CPython raises `_DeadlockError` rather than hanging. biotuner is such a
/// package, and goofi hosts whatever the user installed, so this is the host's to prevent.
///
/// Only the FIRST import of a package can cycle; after it the module is in `sys.modules` and every
/// later import is a lookup. A node body is where a node's imports first run, so serializing the
/// bodies is enough — and it costs nothing after, since nothing here is on the frame path.
fn one_at_a_time(py: Python<'_>) -> std::sync::MutexGuard<'static, ()> {
    static BODIES: goofi_supervisor::sync::Mutex<()> = goofi_supervisor::sync::Mutex::new(());
    loop {
        match BODIES.try_lock() {
            Some(held) => return held,
            // A guard cannot cross `detach`, so waiting and holding are two steps: block DETACHED
            // until it is free, then race for it attached. Waiting attached is what must not
            // happen — the GIL tripwire can turn the GIL back on, and a waiter holding it would
            // stop the very thread it waits for.
            None => py.detach(|| drop(BODIES.lock())),
        }
    }
}

/// Compile a node module from an in-memory source string (the host factory path).
pub fn module_from_source<'py>(
    py: Python<'py>,
    name: &str,
    source: &str,
) -> PyResult<Bound<'py, PyModule>> {
    compile(py, name, &format!("{name}.py"), source)
}

/// Compile the node module of the file at `path` (the probe path). From its text, as the host
/// does: an import of the file would write a bytecode cache beside it.
pub fn module_from_path<'py>(py: Python<'py>, path: &str) -> PyResult<Bound<'py, PyModule>> {
    let source = std::fs::read_to_string(path).map_err(|e| pyo3::exceptions::PyImportError::new_err(format!("cannot load {path}: {e}")))?;
    let module = compile(py, "goofi_probe_mod", path, &source)?;
    // Not kept by name: the next file read in this process would run among this one's names.
    py.import("sys")?.getattr("modules")?.call_method1("pop", ("goofi_probe_mod", py.None()))?;
    Ok(module)
}

fn compile<'py>(py: Python<'py>, name: &str, file: &str, source: &str) -> PyResult<Bound<'py, PyModule>> {
    let _bodies = one_at_a_time(py);
    PyModule::from_code(
        py,
        std::ffi::CString::new(source)?.as_c_str(),
        std::ffi::CString::new(file)?.as_c_str(),
        std::ffi::CString::new(name)?.as_c_str(),
    )
}

/// The first class the module defines on an engine base, and the engine of that base; else raise.
pub fn find_node_class<'py>(
    py: Python<'py>,
    module: &Bound<'py, PyModule>,
) -> PyResult<(Bound<'py, PyType>, &'static str)> {
    let bases = crate::node::engines(py);
    let node_ty = py.get_type::<Node>();
    let mut bare = false;
    for (_name, val) in module.dict().iter() {
        let Ok(ty) = val.cast_into::<PyType>() else {
            continue;
        };
        if ty.is(&node_ty) || bases.iter().any(|(_, base)| ty.is(base)) {
            continue;
        }
        for (engine, base) in &bases {
            if ty.is_subclass(base)? {
                return Ok((ty, engine));
            }
        }
        bare |= ty.is_subclass(&node_ty)?;
    }
    Err(pyo3::exceptions::PyTypeError::new_err(if bare {
        "the node derives `goofi.Node`, which names no engine: derive `goofi.SignalNode` or `goofi.GraphicsNode`"
    } else {
        "no `goofi.SignalNode` or `goofi.GraphicsNode` subclass in the module"
    }))
}
