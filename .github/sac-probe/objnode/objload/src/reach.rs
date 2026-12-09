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

/// A directed graph of sections, numbered from 0 across all objects.
pub(crate) struct Graph {
    edges: Vec<Vec<usize>>,
    roots: Vec<usize>,
}

impl Graph {
    pub fn new(sections: usize) -> Graph {
        Graph { edges: vec![Vec::new(); sections], roots: Vec::new() }
    }

    /// `from` kept keeps `to`.
    pub fn edge(&mut self, from: usize, to: usize) {
        if from != to {
            self.edges[from].push(to);
        }
    }

    pub fn root(&mut self, section: usize) {
        self.roots.push(section);
    }

    /// Every section a root reaches.
    pub fn mark(&self) -> Vec<bool> {
        let mut kept = vec![false; self.edges.len()];
        let mut work: Vec<usize> = Vec::new();
        for &r in &self.roots {
            if !kept[r] {
                kept[r] = true;
                work.push(r);
            }
        }
        while let Some(s) = work.pop() {
            for &t in &self.edges[s] {
                if !kept[t] {
                    kept[t] = true;
                    work.push(t);
                }
            }
        }
        kept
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
}
