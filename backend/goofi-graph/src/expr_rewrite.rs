//! The expression rewrite: `nd('lfo').out.sig.mean() * vars.desk.gain` becomes
//! `__v0.mean() * __v1` plus the variable map the graph resolves. Slots live behind `.out`,
//! params behind `.params`, a bare `nd('x')` is the single output, `me` is this node and
//! `sm('machine').ph.x` a playhead's element. A machine's expression is rewritten by
//! [`rewrite_machine`] instead: there `me` is the playhead and `sm('A')` a state or a playhead of
//! the machine, each a record Python reads by attribute. A group that holds records, a machine's,
//! names a variable `vars.<group>.<record>.<field>`: `records` says which groups do.

use goofi_core::node::expr::is_ident;
use goofi_core::node::ExprError;

/// One variable of a rewritten expression, before the graph resolves it to a service or a value.
#[derive(Clone, Debug, PartialEq)]
pub struct VarRef {
    pub var: String,
    pub target: Target,
}

/// What a term refers to. Two terms with equal targets share one variable, and one mailbox.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// `nd('name').out.slot`, or bare `nd('name')` for a single-output node.
    Node { name: String, slot: Option<String> },
    /// `nd('name').params.group.param` — a node's param, read where the binding is derived.
    NodeParam { name: String, group: String, param: String },
    /// `me.out.slot`, or bare `me` for a node with one output.
    MeOut { slot: Option<String> },
    /// `me.params.group.param` — this node's own param.
    MeParam { group: String, param: String },
    Variable { key: String },
    /// A node's `sm('machine').playhead.element`: one element of a playhead in the machine's
    /// group, read as the variable it is published as.
    PlayheadField { machine: String, playhead: String, field: String },
    /// A machine's bare `me`: the playhead, a record of its name, state, arrival and attributes.
    Playhead,
    /// A machine's `sm('name')`: a state, a record of who rests in it and who moved this instant,
    /// or a playhead, the record `me` is.
    State { name: String },
}

/// One span of the source to replace, and what it refers to.
struct Term {
    start: usize,
    end: usize,
    target: Target,
}

/// The path a reference names: nothing (the single output), a slot, or a param.
enum Path {
    Bare { end: usize },
    Out { slot: String, end: usize },
    Params { group: String, param: String, end: usize },
}

const SPELLING: &str = "read `.out.<slot>` for an output or `.params.<group>.<param>` for a param";

/// Parse the attribute path after a reference head. No path is the single-output shorthand; a
/// method call (`.mean()`) belongs to the value and counts as none.
fn path_after(source: &str, end: usize, head: &str) -> Result<Path, ExprError> {
    let Some((ns, at)) = ident_after(source, end) else {
        return Ok(Path::Bare { end });
    };
    match ns {
        "out" => {
            let (slot, end) = ident_after(source, at).ok_or_else(|| {
                ExprError(format!("`{head}.out` needs a slot: `{head}.out.<slot>`"))
            })?;
            Ok(Path::Out { slot: slot.to_string(), end })
        }
        "params" => {
            let missing =
                || ExprError(format!("`{head}.params` needs a path: `{head}.params.<group>.<param>`"));
            let (group, at) = ident_after(source, at).ok_or_else(missing)?;
            let (param, end) = ident_after(source, at).ok_or_else(missing)?;
            Ok(Path::Params { group: group.to_string(), param: param.to_string(), end })
        }
        other => Err(ExprError(format!("`{head}.{other}` is not a reference: {SPELLING}"))),
    }
}

/// Every `nd(..)` term of `source` as a node reference: the single output, a slot or a param.
fn node_terms(source: &str, terms: &mut Vec<Term>) -> Result<(), ExprError> {
    for call in goofi_core::node::expr::scan_calls(source, "nd") {
        // `nd('')` names nothing however it is spelled, so this precedes the unclosed-call check.
        if call.name.is_empty() {
            return Err(ExprError("nd() needs a node name".to_string()));
        }
        // An unclosed call is left verbatim, so the binding reports a NameError rather than being
        // quietly rewired.
        let Some(end) = call.end else { continue };
        let head = format!("nd('{}')", call.name);
        let target = match path_after(source, end, &head)? {
            Path::Bare { end: at } => (at, Target::Node { name: call.name.to_string(), slot: None }),
            Path::Out { slot, end: at } => {
                (at, Target::Node { name: call.name.to_string(), slot: Some(slot) })
            }
            Path::Params { group, param, end: at } => {
                (at, Target::NodeParam { name: call.name.to_string(), group, param })
            }
        };
        terms.push(Term { start: call.start, end: target.0, target: target.1 });
    }
    Ok(())
}

/// One `sm(..)` call and, where they follow, the two names after it, each with where it ends.
type MachineCall<'a> = (goofi_core::node::expr::Call<'a>, Option<[(&'a str, usize); 2]>);

/// Every `sm(..)` call of `source` with its name and, where they follow, the two names after it.
fn machine_calls(source: &str) -> Result<Vec<MachineCall<'_>>, ExprError> {
    let mut out = Vec::new();
    for call in goofi_core::node::expr::scan_calls(source, "sm") {
        if call.name.is_empty() {
            return Err(ExprError("sm() needs a machine's name, or in a machine a state's or a playhead's".to_string()));
        }
        let path = call.end.and_then(|end| {
            let playhead = ident_after(source, end)?;
            Some([playhead, ident_after(source, playhead.1)?])
        });
        out.push((call, path));
    }
    Ok(out)
}

/// Every `vars.*` read of `source` as a variable: a record's field where `records` holds the group.
fn variable_terms(source: &str, records: &dyn Fn(&str) -> bool, terms: &mut Vec<Term>) {
    for read in goofi_core::node::expr::scan_variables(source) {
        let group = read.name.split_once('.').map_or(read.name, |(g, _)| g);
        let (end, key) = read.deep.filter(|_| records(group)).unwrap_or((read.end, read.name));
        terms.push(Term { start: read.start, end, target: Target::Variable { key: key.to_string() } });
    }
}

/// Rewrite every `nd(..)`, `sm(..)`, `me` and `vars.*` term into a generated variable, answering
/// the rewritten source and the variables it names, in first-seen order.
pub fn rewrite(source: &str, records: &dyn Fn(&str) -> bool) -> Result<(String, Vec<VarRef>), ExprError> {
    refuse_generated(source)?;
    let mut terms: Vec<Term> = Vec::new();
    node_terms(source, &mut terms)?;
    for (call, path) in machine_calls(source)? {
        if call.end.is_none() {
            continue;
        }
        let Some([(playhead, _), (field, at)]) = path else {
            return Err(ExprError(format!(
                "sm('{}') needs a playhead and an element here: `.<playhead>.state`, `.<playhead>.progress` or `.<playhead>.<attribute>`",
                call.name
            )));
        };
        let target = Target::PlayheadField { machine: call.name.to_string(), playhead: playhead.to_string(), field: field.to_string() };
        terms.push(Term { start: call.start, end: at, target });
    }
    for (start, end) in goofi_core::node::expr::scan_me(source) {
        let target = match path_after(source, end, "me")? {
            Path::Bare { end: at } => (at, Target::MeOut { slot: None }),
            Path::Out { slot, end: at } => (at, Target::MeOut { slot: Some(slot) }),
            Path::Params { group, param, end: at } => (at, Target::MeParam { group, param }),
        };
        terms.push(Term { start, end: target.0, target: target.1 });
    }
    variable_terms(source, records, &mut terms);
    Ok(generate(source, terms))
}

/// Rewrite a machine's expression: every `nd(..)`, `vars.*`, bare `me` and `sm('name')` term into
/// a generated variable, answering the rewritten source and what each names, in first-seen order.
pub fn rewrite_machine(source: &str, records: &dyn Fn(&str) -> bool) -> Result<(String, Vec<VarRef>), ExprError> {
    refuse_generated(source)?;
    let mut terms: Vec<Term> = Vec::new();
    node_terms(source, &mut terms)?;
    for (call, _) in machine_calls(source)? {
        let Some(end) = call.end else { continue };
        terms.push(Term { start: call.start, end, target: Target::State { name: call.name.to_string() } });
    }
    for (start, end) in goofi_core::node::expr::scan_me(source) {
        terms.push(Term { start, end, target: Target::Playhead });
    }
    variable_terms(source, records, &mut terms);
    Ok(generate(source, terms))
}

/// The prefix of every generated variable. A source may not spell a name that starts with it.
const GENERATED: &str = "__v";

/// Refuse a source that spells a generated name: it would read as a reference that names nothing.
fn refuse_generated(source: &str) -> Result<(), ExprError> {
    let spelled = goofi_core::node::expr::tokens(source)
        .into_iter()
        .filter(|t| t.kind == goofi_core::node::expr::Kind::Ident)
        .map(|t| &source[t.start..t.end])
        .find(|name| name.starts_with(GENERATED));
    match spelled {
        Some(name) => Err(ExprError(format!("`{name}` is a reserved name: names that start with `{GENERATED}` are goofi's own"))),
        None => Ok(()),
    }
}

/// Splice `terms` out of `source`, each for a generated variable, in first-seen order.
fn generate(source: &str, terms: Vec<Term>) -> (String, Vec<VarRef>) {
    let mut vars: Vec<VarRef> = Vec::new();
    let mut out = String::with_capacity(source.len());
    let mut cursor = 0;
    for term in merge(terms) {
        // Two spellings of one reference share ONE variable: `nd('a').out.x + nd('a').out.x`
        // subscribes once.
        let var = match vars.iter().find(|v| v.target == term.target) {
            Some(v) => v.var.clone(),
            None => {
                let var = format!("{GENERATED}{}", vars.len());
                vars.push(VarRef { var: var.clone(), target: term.target });
                var
            }
        };
        out.push_str(&source[cursor..term.start]);
        out.push_str(&var);
        cursor = term.end;
    }
    out.push_str(&source[cursor..]);
    (out, vars)
}

/// The scans' terms as ONE ascending, non-overlapping list — the only shape the splice can
/// consume. An unsorted or nested term slices backwards, which panics under the graph mutex.
fn merge(mut terms: Vec<Term>) -> Vec<Term> {
    terms.sort_by_key(|t| t.start);
    let mut merged: Vec<Term> = Vec::with_capacity(terms.len());
    for term in terms {
        if merged.last().is_none_or(|prev| prev.end <= term.start) {
            merged.push(term);
        }
    }
    merged
}

/// Rewrite the `nd('name').out.slot` terms `rename` answers for — a replacement name, a
/// replacement slot, or neither — leaving every other byte alone. Both positions, because a
/// display name is read in both: a node's own, and, when that node is a boundary port, the slot
/// label its facade wears. A `.params` path offers no slot: a param never renames.
pub fn rename_refs(
    source: &str,
    rename: impl Fn(&str, Option<&str>) -> (Option<String>, Option<String>),
) -> Option<String> {
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    for call in goofi_core::node::expr::scan_calls(source, "nd") {
        let slot = call
            .end
            .and_then(|end| path_after(source, end, "").ok())
            .and_then(|p| match p {
                Path::Out { slot, end } => Some((slot, end)),
                Path::Bare { .. } | Path::Params { .. } => None,
            });
        let (name, label) = rename(call.name, slot.as_ref().map(|(s, _)| s.as_str()));
        if let Some(name) = name {
            edits.push((call.name_start, call.name_end, name));
        }
        if let (Some((was, at)), Some(label)) = (slot, label) {
            edits.push((at - was.len(), at, label));
        }
    }
    splice(source, edits)
}

/// Rewrite the variable reads `rename` answers for, leaving every other byte alone — spelled
/// `vars.<group>.<element>`, a record's field with it, or `sm('<machine>').<playhead>.<element>`.
pub fn rename_variables(source: &str, rename: impl Fn(&str) -> Option<String>) -> Option<String> {
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    for read in goofi_core::node::expr::scan_variables(source) {
        // The longer name first: a record's field is a variable, the record before it is none.
        let named = |(end, name): (usize, &str)| Some((end - name.len(), end, rename(name)?));
        edits.extend(read.deep.and_then(named).or_else(|| named((read.end, read.name))));
    }
    for (call, path) in machine_calls(source).unwrap_or_default() {
        let Some([(playhead, mid), (field, at)]) = path else { continue };
        let Some(to) = rename(&format!("{}.{playhead}.{field}", call.name)) else { continue };
        let mut parts = to.split('.');
        let (Some(machine), Some(head), Some(element)) = (parts.next(), parts.next(), parts.next()) else { continue };
        edits.push((call.name_start, call.name_end, machine.to_string()));
        edits.push((mid - playhead.len(), mid, head.to_string()));
        edits.push((at - field.len(), at, element.to_string()));
    }
    splice(source, edits)
}

/// Rewrite the `sm('name')` terms `rename` answers for, leaving every other byte alone.
pub fn rename_states(source: &str, rename: impl Fn(&str) -> Option<String>) -> Option<String> {
    let edits = goofi_core::node::expr::scan_calls(source, "sm")
        .into_iter()
        .filter_map(|call| Some((call.name_start, call.name_end, rename(call.name)?)))
        .collect();
    splice(source, edits)
}

/// Rewrite the `me.<field>` terms `rename` answers for, leaving every other byte alone: a
/// playhead's attribute reads under its name.
pub fn rename_me_fields(source: &str, rename: impl Fn(&str) -> Option<String>) -> Option<String> {
    let edits = goofi_core::node::expr::scan_me(source)
        .into_iter()
        .filter_map(|(_, end)| {
            let (field, at) = ident_after(source, end)?;
            Some((at - field.len(), at, rename(field)?))
        })
        .collect();
    splice(source, edits)
}

/// Apply `edits` right-to-left, so earlier byte offsets stay valid; `None` when there are none.
fn splice(source: &str, mut edits: Vec<(usize, usize, String)>) -> Option<String> {
    if edits.is_empty() {
        return None;
    }
    let mut out = source.to_string();
    edits.sort_by_key(|(start, _, _)| *start);
    for (start, end, repl) in edits.into_iter().rev() {
        out.replace_range(start..end, &repl);
    }
    Some(out)
}

/// Whether a rewritten expression is BARE: exactly one target with an optional flat index, which
/// an engine reads in Rust and never hands the interpreter. The one owner of that predicate.
/// The space around it is ASCII, as the tokens are: any other byte is part of a name.
pub fn is_bare(rewritten: &str) -> bool {
    let Ok((var, _)) = goofi_core::node::mailbox::split_index(rewritten.trim_ascii()) else { return false };
    var.strip_prefix(GENERATED).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The identifier after a `.` at `end`, and where it stops. `None` when the next thing is a
/// method call, or not an attribute at all.
fn ident_after(source: &str, end: usize) -> Option<(&str, usize)> {
    let b = source.as_bytes();
    if b.get(end) != Some(&b'.') {
        return None;
    }
    let start = end + 1;
    let mut at = start;
    while at < b.len() && is_ident(b[at]) {
        at += 1;
    }
    if at == start || b[start].is_ascii_digit() {
        return None;
    }
    // `.mean()` is the evaluator's to run; whitespace counts, since `nd('x').out.mean ()` is a call.
    let mut after = at;
    while after < b.len() && (b[after] as char).is_whitespace() {
        after += 1;
    }
    if b.get(after) == Some(&b'(') {
        return None;
    }
    Some((&source[start..at], at))
}

