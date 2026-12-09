//! r7/H: the sections a node's image needs, as a linker's section garbage collection finds them
//! (`--gc-sections`, `/OPT:REF`, `-dead_strip`). Today's cdylib form of a node is linked that way;
//! the loader keeps the same set, so the capability gate classifies only the names that kept
//! code and data ask for, and only kept sections get memory.
//!
//! The rule, the same for the three formats (each backend gives its own edges and roots):
//! - The roots: every section that defines an entry (a global name the host may look up, see
//!   [`entry`]); every section a format marks as kept with no reference (`SHF_GNU_RETAIN`,
//!   `/INCLUDE:` in `.drectve`, `S_ATTR_NO_DEAD_STRIP` / `N_NO_DEAD_STRIP`); every section that
//!   names the runtime build tag (the loader's own check reads it).
//! - A section is kept when a kept section has a relocation to one of its symbols. A section that
//!   lives with another (an ELF group, a COMDAT group, an associative COMDAT section, an
//!   `SHF_LINK_ORDER` section, an unwind entry) is an edge from its leader to it, never back.
//! - An outside name is an import only when a kept section names it.
//!
//! Why no kept code reaches a dropped section: in a relocatable object every address of another
//! section is a relocation, because the assembler does not know where the linker puts a
//! section. The cases with no relocation, and what keeps them sound, are in each backend.

/// r8/L: why one section keeps another, for a chain a person reads.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Via {
    /// The section's bytes hold the address of the other (a relocation): a call, a load, or a
    /// pointer in a table.
    Reference,
    /// The other section lives with this one (an ELF or COMDAT group, an associative section, an
    /// `SHF_LINK_ORDER` section).
    Group,
    /// The unwind entry of this function names the other (its LSDA, its personality).
    Unwind,
}

/// r8/L: why a section is a root.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Root {
    /// It defines an entry the host may look up.
    Entry,
    /// The object marks it as kept (`#[used]`, a retain flag), or the loader reads it (the build
    /// tag), or it is an unwind table this loader cannot split.
    Kept,
}

/// A directed graph of sections, numbered from 0 across all objects.
pub(crate) struct Graph {
    edges: Vec<Vec<(u32, Via)>>,
    roots: Vec<(usize, Root)>,
    /// r8/L: (section, outside name) for each outside name a section names, recorded only for an
    /// explanation ([`Graph::explaining`]); the name is the bare C name (`caps::undecorate`).
    asks: Option<Vec<(usize, String)>>,
}

impl Graph {
    pub fn new(sections: usize) -> Graph {
        Graph { edges: vec![Vec::new(); sections], roots: Vec::new(), asks: None }
    }

    /// r8/L: a graph that also records which section names each outside name: the input of
    /// [`Why`]. The load path never builds one.
    pub fn explaining(sections: usize) -> Graph {
        Graph { asks: Some(Vec::new()), ..Graph::new(sections) }
    }

    /// `from` kept keeps `to`.
    pub fn edge(&mut self, from: usize, to: usize) {
        self.link(from, to, Via::Reference);
    }

    /// `from` kept keeps `to`, for the reason `via`.
    pub fn link(&mut self, from: usize, to: usize, via: Via) {
        if from != to {
            self.edges[from].push((to as u32, via));
        }
    }

    pub fn root(&mut self, section: usize) {
        self.roots.push((section, Root::Kept));
    }

    /// A section that defines an entry: a root.
    pub fn entry(&mut self, section: usize) {
        self.roots.push((section, Root::Entry));
    }

    /// Section `from` names the outside name `bare`. Recorded only by an explaining graph.
    pub fn ask(&mut self, from: usize, bare: &str) {
        if let Some(asks) = &mut self.asks {
            asks.push((from, bare.to_string()));
        }
    }

    /// Every section a root reaches.
    pub fn mark(&self) -> Vec<bool> {
        self.mark_with(|_, _| {})
    }

    /// r8/M: every section a root reaches, where `more(s, out)` adds to `out` the sections that
    /// `s` keeps beside its edges, once, when `s` is first kept: the targets of its relocations,
    /// which a backend reads only for a kept section.
    pub fn mark_with(&self, mut more: impl FnMut(usize, &mut Vec<usize>)) -> Vec<bool> {
        let n = self.edges.len();
        let mut kept = vec![false; n];
        let mut work: Vec<usize> = Vec::new();
        for &(r, _) in &self.roots {
            if r < n && !kept[r] {
                kept[r] = true;
                work.push(r);
            }
        }
        let mut found: Vec<usize> = Vec::new();
        while let Some(s) = work.pop() {
            found.clear();
            found.extend(self.edges[s].iter().map(|e| e.0 as usize));
            more(s, &mut found);
            for &t in &found {
                if t < n && !kept[t] {
                    kept[t] = true;
                    work.push(t);
                }
            }
        }
        kept
    }
}

/// r8/L: what one section of the graph is, as the backend that made it reads it.
pub(crate) struct Label {
    /// The object it comes from (an index into the objects given to the loader).
    pub object: usize,
    /// The section's name in its object (ELF, COFF), or `segment,section` (Mach-O).
    pub section: String,
    /// The symbol that names the section: the function or datum defined at its start, else
    /// the first one defined in it. None: no named symbol (an anonymous constant).
    pub symbol: Option<String>,
    /// How many functions the section defines (a C object without one section per function
    /// has many; a chain step then names one of them, not the one on the path).
    pub functions: usize,
    /// Is it code.
    pub code: bool,
}

/// r8/L: one step of a chain: a section (ELF, COFF) or an atom (Mach-O), named by its symbol.
#[derive(Clone, Debug)]
pub struct Step {
    /// The symbol as a person reads it (demangled, without the hash).
    pub name: String,
    /// The same, shortened for a refusal line (`short`).
    pub short: String,
    /// The crate whose source holds the item (the first path segment of its name).
    pub krate: Option<String>,
    pub object: usize,
    pub section: String,
    /// Why the step before keeps this one; for the first step, None.
    pub via: Option<Via>,
    /// Where the step can mislead: a section of several functions, or a table of pointers.
    pub note: Option<String>,
}

/// r8/L: the shortest chain from a root to a section that names one outside name.
#[derive(Clone, Debug)]
pub struct Chain {
    pub root: Root,
    pub steps: Vec<Step>,
    /// The outside name, bare (`caps::undecorate`) and as a person reads it.
    pub name: String,
    pub readable: String,
}

impl Chain {
    /// One line: `probe_node -> reach::case -> ... -> `name``.
    pub fn line(&self) -> String {
        let mut parts: Vec<String> = Vec::with_capacity(self.steps.len() + 1);
        for s in &self.steps {
            let mut text = s.short.clone();
            if let Some(k) = s.krate.as_deref().filter(|k| !s.short.starts_with(&format!("{k}::"))) {
                text.push_str(&format!(" ({k})"));
            }
            match s.via {
                Some(Via::Group) => text = format!("[lives with] {text}"),
                Some(Via::Unwind) => text = format!("[unwind entry names] {text}"),
                _ => {}
            }
            if let Some(n) = &s.note {
                text.push_str(&format!(" [{n}]"));
            }
            parts.push(text);
        }
        parts.push(format!("`{}`", short(&self.readable)));
        parts.join(" -> ")
    }
}

/// The section before one in a chain, and why it keeps it; None for a root.
type Parent = Option<(u32, Via)>;

/// r8/L: the reach graph of a node's objects with the path the mark took to each section, read
/// on demand (a refusal, `capscan --why`), never on the load path.
pub struct Why {
    labels: Vec<Label>,
    edges: Vec<Vec<(u32, Via)>>,
    /// For each section: (depth, the section before it and why), None when no root reaches it.
    /// Depth 0 is a root.
    tree: Vec<Option<(u32, Parent)>>,
    root_kind: Vec<Option<Root>>,
    /// Bare outside name -> the sections that name it.
    asks: std::collections::HashMap<String, Vec<usize>>,
}

impl Why {
    pub(crate) fn new(graph: Graph, labels: Vec<Label>) -> Why {
        let n = graph.edges.len();
        let mut tree: Vec<Option<(u32, Parent)>> = vec![None; n];
        let mut root_kind = vec![None; n];
        let mut queue = std::collections::VecDeque::new();
        // An entry is the better first step: roots of that kind go first.
        let mut roots = graph.roots.clone();
        roots.sort_by_key(|r| r.1 != Root::Entry);
        for (r, kind) in roots {
            if tree[r].is_none() {
                tree[r] = Some((0, None));
                root_kind[r] = Some(kind);
                queue.push_back(r);
            }
        }
        // Breadth first: the first path found to a section is a shortest one.
        while let Some(s) = queue.pop_front() {
            let depth = tree[s].map_or(0, |t| t.0);
            for &(t, via) in &graph.edges[s] {
                if tree[t as usize].is_none() {
                    tree[t as usize] = Some((depth + 1, Some((s as u32, via))));
                    queue.push_back(t as usize);
                }
            }
        }
        let mut asks: std::collections::HashMap<String, Vec<usize>> = std::collections::HashMap::new();
        for (s, name) in graph.asks.unwrap_or_default() {
            asks.entry(name).or_default().push(s);
        }
        Why { labels, edges: graph.edges, tree, root_kind, asks }
    }

    /// The shortest chain from a root to a kept section that names `bare` (an outside name
    /// without the format's decoration), or None when no kept section names it.
    pub fn chain(&self, bare: &str) -> Option<Chain> {
        let &end = self.asks.get(bare)?.iter().filter(|s| self.tree[**s].is_some()).min_by_key(|s| self.tree[**s].map_or(u32::MAX, |t| t.0))?;
        let mut path = vec![(end, None)];
        let mut at = end;
        while let Some((_, Some((prev, via)))) = self.tree[at] {
            path.last_mut().expect("a step").1 = Some(via);
            at = prev as usize;
            path.push((at, None));
        }
        // Each step holds the reason of the edge into it; the root has none.
        path.reverse();
        let steps = path.iter().map(|&(s, via)| self.step(s, via)).collect();
        Some(Chain { root: self.root_kind[at].unwrap_or(Root::Kept), steps, name: bare.to_string(), readable: crate::caps::readable(bare) })
    }

    /// The bare outside names some kept section names.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.asks.iter().filter(|(_, s)| s.iter().any(|s| self.tree[*s].is_some())).map(|(n, _)| n.as_str())
    }

    fn step(&self, s: usize, via: Option<Via>) -> Step {
        let l = &self.labels[s];
        // A name that is neither a Rust path nor an entry is an anonymous constant of LLVM.
        let name = match &l.symbol {
            Some(sym) if entry(sym) || sym.starts_with("_R") || sym.starts_with("_ZN") => crate::caps::readable(sym),
            _ if l.code => format!("a local function in `{}`", l.section),
            _ => "an anonymous constant".to_string(),
        };
        let note = if l.code && l.functions > 1 {
            Some(format!("one of {} functions in this section", l.functions))
        } else if !l.code {
            // A table of pointers: a vtable holds its type's drop function first.
            let refs = self.edges[s].iter().filter(|e| e.1 == Via::Reference).count();
            let drop = self.edges[s].iter().filter_map(|&(t, _)| self.labels[t as usize].symbol.as_deref()).map(crate::caps::readable).find_map(|n| n.strip_prefix("core::ptr::drop_in_place::<").and_then(|r| r.strip_suffix('>')).map(str::to_string));
            match (drop, refs) {
                (Some(t), _) => Some(format!("a vtable of {} with {refs} entries", short(&t))),
                (None, r) if r > 1 => Some(format!("a table of {r} pointers")),
                _ => None,
            }
        } else {
            None
        };
        let krate = l.symbol.as_deref().and_then(v0_crate).or_else(|| krate(&name));
        Step { short: short(&name), krate, name, object: l.object, section: l.section.clone(), via, note }
    }
}

/// The crate of a v0 symbol (`_R...`) whose code it is: the crate root of its path, and of an
/// impl's (`X`, `M`) the crate the impl is written in, which the symbol spells. None for another
/// form, and for a default method of a trait (`Y`), whose crate the name does not spell first.
fn v0_crate(sym: &str) -> Option<String> {
    let b = sym.strip_prefix("_R")?.trim_start_matches(|c: char| c.is_ascii_digit()).as_bytes();
    let mut i = 0;
    loop {
        match *b.get(i)? {
            b'N' => i += 2,
            b'I' => i += 1,
            b'X' | b'M' => {
                i += 1;
                if b.get(i) == Some(&b's') {
                    i += b[i..].iter().position(|c| *c == b'_')? + 1;
                }
            }
            b'C' => {
                i += 1;
                if b.get(i) == Some(&b's') {
                    i += b[i..].iter().position(|c| *c == b'_')? + 1;
                }
                let digits = b[i..].iter().take_while(|c| c.is_ascii_digit()).count();
                let len: usize = std::str::from_utf8(&b[i..i + digits]).ok()?.parse().ok()?;
                i += digits;
                // An identifier that starts with a digit or `_` has one `_` before it.
                if b.get(i) == Some(&b'_') {
                    i += 1;
                }
                return std::str::from_utf8(b.get(i..i + len)?).ok().map(str::to_string);
            }
            _ => return None,
        }
    }
}

/// The crate of a demangled name: the first segment of its path. Of `<A as B>::f` the impl is
/// in the crate of `A` or of `B`; std, core and alloc depend on no other crate, so when one of
/// the two is one of them, the impl is in the other.
pub fn krate(name: &str) -> Option<String> {
    let first = |p: &str| {
        let p = p.trim_start_matches(['&', '*', '[', '(']).trim_start_matches("mut ").trim_start_matches("const ").trim_start_matches("dyn ");
        p.split_once("::").map(|(c, _)| c).filter(|c| !c.is_empty() && c.chars().all(|ch| ch.is_alphanumeric() || ch == '_')).map(str::to_string)
    };
    let std_family = |c: &Option<String>| c.as_deref().is_some_and(|c| matches!(c, "std" | "core" | "alloc"));
    match split_impl(name) {
        Some((a, Some(b), _)) => {
            let (ca, cb) = (first(a), first(b));
            if std_family(&ca) && cb.is_some() && !std_family(&cb) {
                cb
            } else {
                ca.or(cb)
            }
        }
        Some((a, None, _)) => first(a),
        None => first(name),
    }
}

/// `<A as B>::rest` -> (A, Some(B), rest); `<A>::rest` -> (A, None, rest).
fn split_impl(name: &str) -> Option<(&str, Option<&str>, &str)> {
    let body = name.strip_prefix('<')?;
    let mut depth = 0usize;
    for (i, ch) in body.char_indices() {
        match ch {
            '<' => depth += 1,
            '>' if depth == 0 => {
                let inner = &body[..i];
                let rest = body[i + 1..].strip_prefix("::").unwrap_or(&body[i + 1..]);
                let mut d = 0usize;
                let bytes = inner.as_bytes();
                for j in 0..inner.len() {
                    match bytes[j] {
                        b'<' => d += 1,
                        b'>' => d = d.saturating_sub(1),
                        b' ' if d == 0 && inner[j..].starts_with(" as ") => return Some((&inner[..j], Some(&inner[j + 4..]), rest)),
                        _ => {}
                    }
                }
                return Some((inner, None, rest));
            }
            '>' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// A path cut to its crate and its last two segments; each generic argument cut to its last
/// segment, and dropped when they are long.
fn short_path(path: &str) -> String {
    // Split at the top-level `::`, keep each segment's generic arguments apart.
    let mut segs: Vec<(String, String)> = vec![(String::new(), String::new())];
    let (mut depth, mut chars) = (0usize, path.chars().peekable());
    while let Some(ch) = chars.next() {
        match ch {
            '<' => {
                depth += 1;
                segs.last_mut().expect("a segment").1.push(ch);
            }
            '>' => {
                depth = depth.saturating_sub(1);
                segs.last_mut().expect("a segment").1.push(ch);
            }
            ':' if depth == 0 && chars.peek() == Some(&':') => {
                chars.next();
                segs.push((String::new(), String::new()));
            }
            _ if depth == 0 => segs.last_mut().expect("a segment").0.push(ch),
            _ => segs.last_mut().expect("a segment").1.push(ch),
        }
    }
    let mut out: Vec<String> = Vec::new();
    for (n, g) in segs {
        let args = g.strip_prefix('<').and_then(|g| g.strip_suffix('>')).map(|inner| split_args(inner).iter().map(|a| last_segment(a)).collect::<Vec<_>>().join(", "));
        let args = match args {
            Some(a) if !a.is_empty() && a.len() <= 40 => format!("<{a}>"),
            Some(_) => "<..>".to_string(),
            None => String::new(),
        };
        match out.last_mut() {
            // `f::<T>`: the arguments belong to the segment before.
            Some(last) if n.is_empty() => last.push_str(&format!("::{args}")),
            _ if n.is_empty() && args.is_empty() => {}
            _ => out.push(format!("{n}{args}")),
        }
    }
    let segs = out;
    if segs.len() > 4 {
        format!("{}::...::{}::{}", segs[0], segs[segs.len() - 2], segs[segs.len() - 1])
    } else {
        segs.join("::")
    }
}

/// The arguments of a generic list, split at the top-level commas.
fn split_args(inner: &str) -> Vec<&str> {
    let (mut out, mut depth, mut start) = (Vec::new(), 0usize, 0);
    for (i, ch) in inner.char_indices() {
        match ch {
            '<' | '(' | '[' => depth += 1,
            '>' | ')' | ']' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                out.push(inner[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(inner[start..].trim());
    out
}

/// The last segment of a path, without its generic arguments.
fn last_segment(path: &str) -> String {
    let mut depth = 0usize;
    let mut plain = String::new();
    for ch in path.chars() {
        match ch {
            '<' => depth += 1,
            '>' => depth = depth.saturating_sub(1),
            _ if depth == 0 => plain.push(ch),
            _ => {}
        }
    }
    plain.rsplit("::").next().unwrap_or_default().to_string()
}

/// A demangled name, short enough for one step of a refusal line: `<A as B>::f` as
/// `<last of A as last of B>::f`, a plain path as [`short_path`].
pub fn short(name: &str) -> String {
    let last = |p: &str| short_path(p).rsplit("::").next().unwrap_or_default().to_string();
    match split_impl(name) {
        Some((a, Some(b), rest)) => format!("<{} as {}>::{}", last(a), last(b), short_path(rest)),
        Some((a, None, rest)) => format!("<{}>::{}", last(a), short_path(rest)),
        None => short_path(name),
    }
}

/// Is a defined global `name` (its C name: a Mach-O object's leading underscore removed) an entry
/// the host may look up: what a cdylib exports. A cdylib exports the `#[no_mangle]` and
/// `#[export_name]` items of its crates, and no Rust-mangled name. The names rustc and LLVM give
/// to their own globals across codegen units are not entries: anonymous constants (`anon.*`,
/// `alloc_*`), the personality reference (`DW.ref.*`), emulated thread-local records
/// (`__emutls_v.*`, `__emutls_t.*`) and the Windows import cells (`__imp_*`, r6/E). On ELF the
/// backend also asks for default or protected visibility.
pub(crate) fn entry(name: &str) -> bool {
    const INTERNAL: &[&str] = &["_R", "_ZN", "__imp_", "__emutls_", "anon.", "alloc_", "DW.ref.", ".L", "GCC_except_table", "__unnamed_", "__rust", "rust_eh_personality", "__real@", "__xmm@", "__ymm@"];
    !name.is_empty() && !INTERNAL.iter().any(|p| name.starts_with(p)) && crate::caps::tag_of(name).is_none()
}

/// Is `name` an outside name that the loader itself reads: the runtime build tag. A section that
/// names it is a root, so the tag check sees it whether or not code reaches the reference (a
/// `#[used]` static; on COFF a local `#[used]` symbol carries no `/INCLUDE:`).
pub(crate) fn loader_reads(name: &str) -> bool {
    crate::caps::tag_of(name).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_what_the_roots_reach() {
        // 0 -> 1 -> 2; 3 -> 2; 4 alone; 5 follows 1 (a group member).
        let mut g = Graph::new(6);
        g.edge(0, 1);
        g.edge(1, 2);
        g.edge(3, 2);
        g.edge(1, 5);
        g.root(0);
        assert_eq!(g.mark(), [true, true, true, false, false, true]);
    }

    #[test]
    fn entries() {
        assert!(entry("probe_node") && entry("main") && entry("goofi_describe"));
        for internal in ["_RNvCs1_4zdep4MINE", "_ZN4core3fmt5write17h0E", "__imp_probe_node", "__emutls_v._RNv", "anon.0123.4.llvm.5", "DW.ref.rust_eh_personality", "probe_rt_tag_x"] {
            assert!(!entry(internal), "{internal}");
        }
    }

    /// r8/L: the chain is a shortest path from a root, each step with the reason of its edge.
    #[test]
    fn chain_is_a_shortest_path() {
        // 0 -> 1 -> 2 -> 3 and 0 -> 4 -> 3 (4 keeps 3 as a group member); 0 -> 6; 5 -> 3 with 5
        // unreached. `w` is named by 2 (depth 2) first and by 6 (depth 1) after.
        let mut g = Graph::explaining(7);
        for (a, b) in [(0, 1), (1, 2), (2, 3), (0, 4), (5, 3), (0, 6)] {
            g.edge(a, b);
        }
        g.link(4, 3, Via::Group);
        g.entry(0);
        g.ask(3, "x");
        g.ask(1, "y");
        g.ask(5, "z");
        g.ask(2, "w");
        g.ask(6, "w");
        let label = |i: usize| Label { object: 0, section: format!(".text.f{i}"), symbol: Some(format!("f{i}")), functions: 1, code: true };
        let why = Why::new(g, (0..7).map(label).collect());
        let x = why.chain("x").unwrap();
        assert_eq!(x.steps.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["f0", "f4", "f3"]);
        assert_eq!(x.steps.iter().map(|s| s.via).collect::<Vec<_>>(), [None, Some(Via::Reference), Some(Via::Group)]);
        assert_eq!(x.line(), "f0 -> f4 -> [lives with] f3 -> `x`");
        assert_eq!(why.chain("y").unwrap().line(), "f0 -> f1 -> `y`");
        assert_eq!(why.chain("w").unwrap().line(), "f0 -> f6 -> `w`", "the nearer of two sections that name it");
        assert!(why.chain("z").is_none(), "a name of an unreached section has no chain");
        let mut names: Vec<&str> = why.names().collect();
        names.sort();
        assert_eq!(names, ["w", "x", "y"]);
    }

    #[test]
    fn short_names() {
        assert_eq!(short("<std::sys::stdio::unix::Stderr as core::io::write::Write>::write"), "<Stderr as Write>::write");
        assert_eq!(short("<std::sys::thread_local::native::lazy::Storage<parking_lot_core::parking_lot::ThreadData, ()>>::get_or_init_slow"), "<Storage<ThreadData, ()>>::get_or_init_slow");
        assert_eq!(short("core::io::write::default_write_fmt::<std::sys::stdio::unix::Stderr>"), "core::io::write::default_write_fmt::<Stderr>");
        assert_eq!(short("parking_lot_core::parking_lot::with_thread_data::THREAD_DATA::init"), "parking_lot_core::...::THREAD_DATA::init");
        assert_eq!(krate("<std::sys::stdio::unix::Stderr as core::io::write::Write>::write").as_deref(), Some("std"));
        assert_eq!(krate("<u8 as core::fmt::Debug>::fmt").as_deref(), Some("core"));
        assert_eq!(krate("probe_node"), None);
        assert_eq!(krate("<std::collections::hash::map::HashMap<K, V> as dbus::arg::Get>::get").as_deref(), Some("dbus"));
        // v0: the crate the impl is written in (the `Drop` of `RawVec` is alloc's), of a path its root.
        assert_eq!(v0_crate("_RNvXs4_NtCs5SeityxpVkl_5alloc7raw_vecINtB5_6RawVecfENtNtNtCsiNekjdl96nZ_4core3ops4drop4Drop4dropCsiYOoyjGm1O7_5reach").as_deref(), Some("alloc"));
        assert_eq!(v0_crate("_RNvMs1_NtCs7kYMzys0x6F_11parking_lot9raw_mutexNtB5_8RawMutex9lock_slow").as_deref(), Some("parking_lot"));
        assert_eq!(v0_crate("_RINvCs3GtjzelgYll_9probe_sdk4callNtNtCsiYOoyjGm1O7_5reach4node5ReachEBz_").as_deref(), Some("probe_sdk"));
        assert_eq!(v0_crate("_RNvYNtNtNtNtCs6dJFaLZZr4u_3std3sys5stdio4unix6StderrNtNtNtCsiNekjdl96nZ_4core2io5write5Write9write_fmt"), None);
    }
}

