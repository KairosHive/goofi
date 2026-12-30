//! The in-process Python tier: a node whose imports left the GIL disabled, hosted by a
//! pyo3-embedded free-threaded CPython.

mod log;
mod expr;
mod host;

pub use expr::PyExprEvaluator;
pub use host::{build_routed, configure_embedded, PyNode};
