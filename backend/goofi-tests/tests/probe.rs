//! Probe-based discovery over the real `goofi` extension, with the runtime's interpreters. It
//! FAILS with an actionable message rather than skipping.

use std::path::Path;

use goofi_core::node::Isolation;
use goofi_tests::answers;

/// What the library's read of one file answers, as these tests ask it.
struct Found {
    manifest: &'static goofi_core::node::NodeManifest,
    gil_safe: bool,
}

enum Discovery {
    Found(Found),
    Unavailable { type_name: String, reason: String },
    Skip,
}

/// Read the fixture `file` through the library with `py` alone: as the in-process interpreter for
/// that tier. The probe memo is this process's own.
fn discover_one(file: &str, py: &str, tier: Isolation) -> Discovery {
    let free_threaded = (tier == Isolation::InProcess).then(|| py.to_string());
    let python = goofi_runtime::Python { subproc: py.to_string(), free_threaded, memo: memo() };
    let Some(file) = goofi_runtime::Library::new(Some(python), None).read_one(&fixtures().join(file)) else { return Discovery::Skip };
    let declared = file.read.and_then(|read| Ok(Found { manifest: goofi_core::node::manifest_of(&file.type_name, &read.intro)?, gil_safe: read.intro.gil_safe }));
    match declared {
        Ok(found) => Discovery::Found(found),
        Err(reason) => Discovery::Unavailable { type_name: file.type_name, reason },
    }
}

/// What the fixture `file` declares, or a panic naming it.
fn found(file: &str, py: &str, tier: Isolation) -> Found {
    match discover_one(file, py, tier) {
        Discovery::Found(found) => found,
        _ => panic!("{file} must discover"),
    }
}

/// The type the fixture `file` names and why it is unavailable, or a panic naming it.
fn unavailable(file: &str, py: &str, tier: Isolation) -> (String, String) {
    match discover_one(file, py, tier) {
        Discovery::Unavailable { type_name, reason } => (type_name, reason),
        _ => panic!("{file} must be Unavailable, not Found and not skipped"),
    }
}

/// A runtime venv's interpreter, where goofi-init made it.
fn venv(dir: std::path::PathBuf) -> Option<String> {
    goofi_supervisor::layout::venv_python(&dir).map(|p| p.to_string_lossy().into_owned())
}

fn ft_venv() -> Option<String> {
    venv(goofi_supervisor::layout::runtime().python_ft())
}

fn gil_venv() -> Option<String> {
    venv(goofi_supervisor::layout::runtime().python_gil())
}

/// The first of the runtime's interpreters that can `import goofi`.
fn test_python() -> String {
    let cands: Vec<String> = ft_venv().into_iter().chain(gil_venv()).collect();
    cands.iter().find(|c| answers(c, "import goofi")).cloned().unwrap_or_else(|| panic!(
        "no python with `goofi` importable (tried {cands:?}). Run `cargo run -p goofi-init`, which provisions both venvs"
    ))
}

/// The FREE-THREADED interpreter (the in-process tier's host), for the routing gate's SAFE half.
fn ft_python() -> String {
    // Free-threaded builds are exactly the ones where sys._is_gil_enabled() is False.
    let ft = "import sys; sys.exit(0 if not sys._is_gil_enabled() else 1)";
    ft_venv().filter(|c| answers(c, ft)).unwrap_or_else(|| panic!(
        "no free-threaded python found. Run `cargo run -p goofi-init`, which provisions both venvs"
    ))
}

/// The GIL interpreter (the subprocess tier's host) — the runtime's `gil` venv.
fn gil_python() -> String {
    gil_venv().filter(|p| answers(p, "import goofi")).unwrap_or_else(|| panic!(
        "no GIL python with goofi importable. Run `cargo run -p goofi-init`, which provisions both venvs"
    ))
}

fn fixtures() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

/// A probe memo this process alone writes, so no earlier run's answer stands in for a probe.
fn memo() -> std::path::PathBuf {
    goofi_tests::scratch("probe-memo")
}

#[test]
fn discovers_a_valid_node_with_declarations() {
    let py = test_python();
    let d = found("negate.py", &py, Isolation::Subprocess);
    assert_eq!(d.manifest.type_name, "Negate");
    assert_eq!(d.manifest.doc, "Negate the input.");
    assert_eq!(d.manifest.inputs[0].name, "data");
    assert_eq!(d.manifest.outputs[0].name, "out");
    assert!(!d.manifest.producer, "a node that does not declare itself a producer is not one");
    assert!(found("producer.py", &py, Isolation::InProcess).manifest.producer, "the class attribute reached the manifest");

    // A bare `DataType` is triggering and not required; `InputSlot` sets each without the other.
    let d = found("declared.py", &py, Isolation::Subprocess);
    let slot = |name: &str| {
        d.manifest.inputs.iter().find(|i| i.name == name).unwrap_or_else(|| panic!("slot {name}"))
    };
    assert!(!slot("bare").required && slot("bare").trigger_process, "a bare DataType declares nothing");
    assert!(slot("needed").required && slot("needed").trigger_process, "required does not touch trigger");
    assert!(!slot("passive").trigger_process && !slot("passive").required, "nor trigger required");

    // `doc=` and `show=` cross the probe for every param kind. A list of dicts is a group's
    // sections; `4` and `True` compare as text.
    let d = found("documented.py", &py, Isolation::Subprocess);
    let doc = |name: &str| {
        d.manifest
            .params
            .iter()
            .find(|p| p.name == name)
            .unwrap_or_else(|| panic!("param `{name}` discovered"))
            .doc
    };
    assert_eq!(doc("count"), Some("how many"));
    let count = d.manifest.params.iter().find(|p| p.name == "count").unwrap();
    assert!(matches!(count.spec, goofi_core::node::ParamSpec::Num { int: true, options: &[1, 2, 4, 8], .. }));
    assert_eq!(doc("gain"), Some("how loud"));
    assert_eq!(doc("enabled"), Some("whether to run"));
    assert_eq!(doc("mode"), Some("which mode"));
    assert_eq!(doc("reset"), Some("start over"));
    let layout: Vec<_> = d.manifest.params.iter()
        .map(|p| (p.name, p.section, p.show.first().map(|s| (s.param, s.any_of))))
        .collect();
    assert_eq!(layout, [
        ("count", 0, None),
        ("enabled", 0, None),
        ("gain", 1, Some(("count", &["4", "8"][..]))),
        ("mode", 1, Some(("kinds.enabled", &["true"][..]))),
        ("reset", 1, Some(("mode", &["b"][..]))),
        ("level", 0, None),
    ]);
}

#[test]
fn one_interpreter_reads_each_file_as_its_own_node() {
    let read = |file: &str| format!("goofi.introspect(r'{}')", fixtures().join(file).display());
    let code = format!("import goofi; raise SystemExit({} == {})", read("negate.py"), read("producer.py"));
    assert!(goofi_tests::answers(&test_python(), &code), "the second file was read among the names of the first");
}

#[test]
fn a_node_reads_the_home_that_the_layout_names() {
    // Under a home of its own, which no rule but the layout's knows.
    let named = goofi_tests::scratch("home");
    let code = "import goofi, os; raise SystemExit(goofi.home() != os.path.join(os.environ['GOOFI_HOME'], '.goofi'))";
    let mut child = std::process::Command::new(test_python());
    let child = goofi_supervisor::child::EMBEDDED_ONLY.iter().fold(child.args(["-c", code]), |child, key| child.env_remove(key));
    let ran = child.env(goofi_supervisor::layout::HOME_ENV, &named).status();
    assert!(ran.is_ok_and(|s| s.success()), "`goofi.home()` is `.goofi` in {}", named.display());
}

#[test]
fn a_file_that_declares_no_node_or_a_bad_one_is_unavailable_for_its_own_reason() {
    let py = test_python();
    // A file that imports CLEANLY and simply declares no node is Unavailable too, and for a reason
    // of its own — the palette must be able to say which of the two happened.
    let (type_name, reason) = unavailable("no_node.py", &py, Isolation::Subprocess);
    assert_eq!(type_name, "NoNode");
    assert!(!reason.is_empty(), "a file with no node says so rather than greying out blank");
    // A slot an expression could not read as an attribute — `in` is a keyword — greys the type out
    // with the slot quoted, so a bad name cannot enter through a Python node.
    let (type_name, reason) = unavailable("bad_slot.py", &py, Isolation::Subprocess);
    assert_eq!(type_name, "BadSlot");
    assert!(reason.contains("slot `in`") && reason.contains("letters or digits"), "{reason}");
}

#[test]
fn the_probe_is_the_gil_routing_gate_and_samples_after_the_whole_import() {
    // `Discovered.gil_safe` is the ONE oracle deciding which tier a Python node runs on; a wrong
    // answer either quarantines a fast node or re-enables the GIL for every in-process node.
    let ft = found("negate.py", &ft_python(), Isolation::InProcess);
    assert!(ft.gil_safe, "a free-threaded probe whose imports left the GIL disabled → in-process tier");

    let gil = found("negate.py", &gil_python(), Isolation::Subprocess);
    assert!(!gil.gil_safe, "a GIL interpreter can never host in-process → subprocess tier");

    // The GIL state is read after the module has been IMPORTED: a C extension built without
    // free-threading support re-enables it, and sampled earlier such a node routes to the wrong tier.
    let flip = found("gil_flip.py", &ft_python(), Isolation::InProcess);
    assert!(!flip.gil_safe, "an import that re-enabled the GIL must route to the subprocess tier");
}
