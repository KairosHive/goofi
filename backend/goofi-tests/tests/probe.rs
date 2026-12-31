//! Probe-based discovery over the real `goofi` extension, with the nodes' interpreter. It FAILS
//! with an actionable message rather than skipping.

use std::path::Path;

use goofi_supervisor::layout::{self, PythonEnv};
use goofi_tests::answers;

/// What the library's read of the fixture `file` answers: its manifest, or its type and why it
/// is unavailable. The probe memo is this process's own.
fn discover_one(file: &str, py: &str) -> Result<&'static goofi_core::node::NodeManifest, (String, String)> {
    let python = goofi_runtime::Python { interpreter: py.to_string(), memo: memo() };
    let file = goofi_runtime::Library::new(Some(python), None).read_one(&fixtures().join(file)).unwrap_or_else(|| panic!("{file} is a node file"));
    let declared = file.read.and_then(|read| goofi_core::node::manifest_of(&file.type_name, &read.intro));
    declared.map_err(|reason| (file.type_name, reason))
}

/// What the fixture `file` declares, or a panic naming it.
fn found(file: &str, py: &str) -> &'static goofi_core::node::NodeManifest {
    discover_one(file, py).unwrap_or_else(|(_, reason)| panic!("{file} must discover: {reason}"))
}

/// The type the fixture `file` names and why it is unavailable, or a panic naming it.
fn unavailable(file: &str, py: &str) -> (String, String) {
    discover_one(file, py).err().unwrap_or_else(|| panic!("{file} must be unavailable"))
}

/// The nodes' interpreter, where the build made it.
fn test_python() -> String {
    let venv = layout::runtime().python(PythonEnv::Nodes);
    let py = layout::venv_python(&venv).map(|p| p.to_string_lossy().into_owned());
    py.filter(|py| answers(py, "import goofi")).unwrap_or_else(|| panic!("no python with `goofi` importable in {}", venv.display()))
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
    let d = found("negate.py", &py);
    assert_eq!(d.type_name, "Negate");
    assert_eq!(d.doc, "Negate the input.");
    assert_eq!(d.inputs[0].name, "data");
    assert_eq!(d.outputs[0].name, "out");
    assert!(!d.producer, "a node that does not declare itself a producer is not one");
    assert!(found("producer.py", &py).producer, "the class attribute reached the manifest");

    // A bare `DataType` is triggering and not required; `InputSlot` sets each without the other.
    let d = found("declared.py", &py);
    let slot = |name: &str| {
        d.inputs.iter().find(|i| i.name == name).unwrap_or_else(|| panic!("slot {name}"))
    };
    assert!(!slot("bare").required && slot("bare").trigger_process, "a bare DataType declares nothing");
    assert!(slot("needed").required && slot("needed").trigger_process, "required does not touch trigger");
    assert!(!slot("passive").trigger_process && !slot("passive").required, "nor trigger required");

    // `doc=` and `show=` cross the probe for every param kind. A list of dicts is a group's
    // sections; `4` and `True` compare as text.
    let d = found("documented.py", &py);
    let doc = |name: &str| {
        d.params
            .iter()
            .find(|p| p.name == name)
            .unwrap_or_else(|| panic!("param `{name}` discovered"))
            .doc
    };
    assert_eq!(doc("count"), Some("how many"));
    let count = d.params.iter().find(|p| p.name == "count").unwrap();
    assert!(matches!(count.spec, goofi_core::node::ParamSpec::Num { int: true, options: &[1, 2, 4, 8], .. }));
    assert_eq!(doc("gain"), Some("how loud"));
    assert_eq!(doc("enabled"), Some("whether to run"));
    assert_eq!(doc("mode"), Some("which mode"));
    assert_eq!(doc("reset"), Some("start over"));
    let layout: Vec<_> = d.params.iter()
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
    let (type_name, reason) = unavailable("no_node.py", &py);
    assert_eq!(type_name, "NoNode");
    assert!(!reason.is_empty(), "a file with no node says so rather than greying out blank");
    // A slot an expression could not read as an attribute — `in` is a keyword — greys the type out
    // with the slot quoted, so a bad name cannot enter through a Python node.
    let (type_name, reason) = unavailable("bad_slot.py", &py);
    assert_eq!(type_name, "BadSlot");
    assert!(reason.contains("slot `in`") && reason.contains("letters or digits"), "{reason}");
}
