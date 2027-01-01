//! Cables: the links of a patch, and every rule that reads or writes one.
//!
//! A cable runs from an output slot to an input slot that face the same scope. The set has one
//! order, and the cables into one input slot, read in that order, are the slot's WIRE ORDER: a
//! multi input hands its node the frames in it. A single input holds one cable. A boundary port
//! holds one on each side of its wall, because it relays one stream.
//!
//! Every write goes through [`Cables`]. A write that puts one cable in the place of another (a
//! sub-patch wall put up or taken down, a removed node bridged, a cable moved) leaves the wire
//! where it stood in its input's order.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use goofi_core::SlotType;
use indexmap::IndexMap;

use crate::subpatch::{self, Dir};
use crate::{doc, Graph, Kind, NodeEntry, SlotFace, Uid};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Link {
    pub node_out: Uid,
    pub slot_out: &'static str,
    pub node_in: Uid,
    pub slot_in: &'static str,
}

impl Link {
    pub(crate) fn key(&self) -> String {
        doc::link_key(self.node_out, self.slot_out, self.node_in, self.slot_in)
    }

    fn enters(&self, node: Uid, slot: &str) -> bool {
        self.node_in == node && self.slot_in == slot
    }

    /// The same source on another input: what stands in a cable's place behind a wall.
    fn from(&self, node_out: Uid, slot_out: &'static str) -> Link {
        Link { node_out, slot_out, ..*self }
    }
}

/// The cables of a patch, keyed by [`Link::key`], in the one order that is every input's wire
/// order. It reads as its map; it is written through its own three acts alone.
#[derive(Clone, Default)]
pub(crate) struct Cables(IndexMap<String, Link>);

impl std::ops::Deref for Cables {
    type Target = IndexMap<String, Link>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Cables {
    /// The cable that arrives at `node`: the one a port holds on its fed side.
    pub(crate) fn feed(&self, node: Uid) -> Option<&Link> {
        self.0.values().find(|l| l.node_in == node)
    }

    /// Put `link` in. A single input holds one cable, so the new one takes the place of the one
    /// held. A multi input takes it at `at` of its wire order, or last; a cable it holds already
    /// moves to `at`, and stays where it is without one.
    fn connect(&mut self, link: Link, multi: bool, at: Option<usize>) {
        let key = link.key();
        if at.is_none() && self.0.contains_key(&key) {
            return;
        }
        self.0.shift_remove(&key);
        let held = |c: &Self| -> Vec<usize> {
            c.0.values().enumerate().filter(|(_, l)| l.enters(link.node_in, link.slot_in)).map(|(i, _)| i).collect()
        };
        let place = match multi {
            true => at.and_then(|n| held(self).get(n).copied()),
            false => {
                let first = held(self).first().copied();
                self.0.retain(|_, l| !l.enters(link.node_in, link.slot_in));
                first
            }
        };
        match place {
            Some(i) => self.0.shift_insert(i, key, link),
            None => self.0.insert(key, link),
        };
    }

    fn disconnect(&mut self, link: &Link) -> bool {
        self.0.shift_remove(&link.key()).is_some()
    }

    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }

    /// The set rebuilt in one pass: each cable stays, goes, or gives its place to another. A cable
    /// that comes up twice keeps its earlier place.
    fn rewritten(&self, mut each: impl FnMut(&Link) -> Option<Link>) -> Cables {
        let mut next = IndexMap::with_capacity(self.0.len());
        for l in self.0.values().filter_map(&mut each) {
            next.entry(l.key()).or_insert(l);
        }
        Cables(next)
    }
}

impl Graph {
    pub(crate) fn cables_mut(&mut self) -> &mut Cables {
        Arc::make_mut(&mut self.patch.links)
    }

    /// Swap a rebuilt set in. A rebuild that changed nothing leaves the snapshot's own set, so the
    /// settle sees no write.
    fn set_cables(&mut self, next: Cables) {
        if !next.0.keys().eq(self.patch.links.keys()) {
            self.patch.links = Arc::new(next);
        }
    }

    /// All cables, in order.
    pub fn links_view(&self) -> Vec<Link> {
        self.patch.links.values().copied().collect()
    }

    /// The cables into one input slot, in its wire order.
    pub fn wires_into(&self, node: Uid, slot: &str) -> Vec<Link> {
        self.patch.links.values().filter(|l| l.enters(node, slot)).copied().collect()
    }

    /// One hop back from a port to whatever feeds it: the cable arriving AT it, whichever side of
    /// the wall that is.
    pub(crate) fn stub_feed(&self, port: Uid) -> Option<(Uid, &'static str)> {
        self.patch.links.feed(port).map(|l| (l.node_out, l.slot_out))
    }

    /// The scope an end of a cable FACES: a leaf its own, a port its scope on one side and the
    /// parent on the other. Two ends may be linked exactly when their faces agree.
    fn face(&self, uid: Uid, producer: bool) -> Option<Option<Uid>> {
        if let Some((scope, st)) = self.stub(uid) {
            let inward = st.dir == Dir::In;
            return Some(match inward == producer {
                true => Some(scope),
                false => self.scope_of(scope),
            });
        }
        self.patch.nodes.contains_key(&uid).then(|| self.scope_of(uid))
    }

    /// The cable two addresses name, with the face of each end. A facade address is folded onto
    /// its port here, so no stored cable names a scope.
    fn cable(&self, node_out: Uid, slot_out: &str, node_in: Uid, slot_in: &str) -> Result<(Link, SlotFace, SlotFace), String> {
        let (node_out, slot_out) = self.normalise(node_out, slot_out);
        let (node_in, slot_in) = self.normalise(node_in, slot_in);
        let out = self
            .slot_face(node_out, &slot_out, Dir::Out)
            .ok_or_else(|| format!("no output slot `{slot_out}` on {node_out}"))?;
        let inp = self
            .slot_face(node_in, &slot_in, Dir::In)
            .ok_or_else(|| format!("no input slot `{slot_in}` on {node_in}"))?;
        Ok((Link { node_out, slot_out: out.name, node_in, slot_in: inp.name }, out, inp))
    }

    fn end_label(&self, uid: Uid, slot: &str) -> String {
        format!("{}.{slot}", self.name(uid).unwrap_or("?"))
    }

    /// Both ends must face the same scope, or the cable crosses a wall without a port to carry it:
    /// which is also what refuses an IN port wired from inside, its consumer side being out.
    fn same_scope(&self, l: &Link) -> Result<(), String> {
        if self.face(l.node_out, true) == self.face(l.node_in, false) {
            return Ok(());
        }
        let label = |uid: Uid| self.name(uid).unwrap_or("?").to_string();
        Err(format!(
            "cannot link {} to {}: they are not in the same sub-patch — wire it to a boundary port",
            label(l.node_out),
            label(l.node_in),
        ))
    }

    /// Whether the patch may hold this cable: one scope, one kind.
    fn admits(&self, l: &Link, out: SlotFace, inp: SlotFace) -> Result<(), String> {
        self.same_scope(l)?;
        if out.kind.feeds(inp.kind) {
            return Ok(());
        }
        Err(format!(
            "cannot link {} ({}) to {} ({}): the slots carry different data types",
            self.end_label(l.node_out, l.slot_out),
            out.kind.name(),
            self.end_label(l.node_in, l.slot_in),
            inp.kind.name(),
        ))
    }

    /// Does this exact cable exist? What makes a `link add` of it the no-op.
    pub fn has_link(&self, node_out: Uid, slot_out: &str, node_in: Uid, slot_in: &str) -> bool {
        self.cable(node_out, slot_out, node_in, slot_in).is_ok_and(|(l, _, _)| self.patch.links.contains_key(&l.key()))
    }

    /// Where a cable stands in the wire order of its input, counted from 0.
    pub fn wire_index(&self, node_out: Uid, slot_out: &str, node_in: Uid, slot_in: &str) -> Option<usize> {
        let (link, _, _) = self.cable(node_out, slot_out, node_in, slot_in).ok()?;
        self.patch.links.values().filter(|l| l.enters(link.node_in, link.slot_in)).position(|l| *l == link)
    }

    /// Add a cable, last in its input's wire order. One the patch holds already is left as it is.
    pub fn add_link(&mut self, node_out: Uid, slot_out: &str, node_in: Uid, slot_in: &str) -> Result<(), String> {
        self.place_link(node_out, slot_out, node_in, slot_in, None)
    }

    /// Add a cable at `at` of its input's wire order, or move one the patch holds to there.
    pub fn place_link(&mut self, node_out: Uid, slot_out: &str, node_in: Uid, slot_in: &str, at: Option<usize>) -> Result<(), String> {
        let (link, out, inp) = self.cable(node_out, slot_out, node_in, slot_in)?;
        self.admits(&link, out, inp)?;
        self.connect(link, inp, at)
    }

    fn connect(&mut self, link: Link, inp: SlotFace, at: Option<usize>) -> Result<(), String> {
        if at.is_some() && !inp.multi {
            return Err(format!(
                "{} takes one cable, so it has no wire order to place one in",
                self.end_label(link.node_in, link.slot_in)
            ));
        }
        if at.is_some() || !self.patch.links.contains_key(&link.key()) {
            self.cables_mut().connect(link, inp.multi, at);
        }
        Ok(())
    }

    pub fn remove_link(&mut self, node_out: Uid, slot_out: &str, node_in: Uid, slot_in: &str) -> Result<(), String> {
        let (link, _, _) = self.cable(node_out, slot_out, node_in, slot_in).map_err(|_| "no such link".to_string())?;
        match self.patch.links.contains_key(&link.key()) {
            true => self.cables_mut().disconnect(&link),
            false => return Err("no such link".into()),
        };
        Ok(())
    }

    /// The node that carries a frame of kind `from` onto the plane of `into`, as
    /// `(type, input, output)`: the seam node of the consumer's engine, `<engine>:<Plane>In`,
    /// when the library has it.
    pub fn seam(&self, from: SlotType, into: SlotType) -> Option<(String, &'static str, &'static str)> {
        let type_id = goofi_core::seam_type(from, into)?;
        let (_, entry) = self.resolve_type(&type_id).ok()?;
        let input = entry.manifest.inputs.iter().find(|s| s.kind == from)?.name;
        let output = entry.manifest.outputs.iter().find(|o| o.kind == into)?.name;
        Some((type_id, input, output))
    }

    /// The last hop of a cable from `out` to `inp`. It is the cable itself where the kinds agree.
    /// Where they differ and `convert` is set, a seam node is born in the scope the ends face, at
    /// the place given or between the two, the source is wired into it, and the hop is its output
    /// to `inp`. Answers the hop and the converter.
    fn last_hop(&mut self, link: Link, out: SlotFace, inp: SlotFace, convert: Option<Option<[f64; 2]>>) -> Result<(Link, Option<Uid>), String> {
        let Some(pos) = convert.filter(|_| !out.kind.feeds(inp.kind)) else {
            self.admits(&link, out, inp)?;
            return Ok((link, None));
        };
        self.same_scope(&link)?;
        let (ty, input, output) = self.seam(out.kind, inp.kind).ok_or_else(|| {
            format!(
                "cannot link {} ({}) to {} ({}): no node carries one onto the other",
                self.end_label(link.node_out, link.slot_out),
                out.kind.name(),
                self.end_label(link.node_in, link.slot_in),
                inp.kind.name(),
            )
        })?;
        let scope = self.face(link.node_in, false).flatten();
        // A port's other side is drawn as a slot of its facade, so the facade is where that end is.
        let drawn = |g: &Self, uid: Uid| g.member_in(scope, uid).unwrap_or(uid);
        let pos = pos.unwrap_or_else(|| crate::canvas::middle(self, &[drawn(self, link.node_out), drawn(self, link.node_in)]));
        let via = self.create_node(&ty, None, "", None, scope)?;
        self.set_node_pos(via, pos)?;
        self.add_link(link.node_out, link.slot_out, via, input)?;
        Ok((Link { node_out: via, slot_out: output, ..link }, Some(via)))
    }

    /// Wire `out` to `inp`, at `at` of a multi input's wire order or last. `convert` lets a cable
    /// between two planes go through the seam node that carries one onto the other, born at the
    /// place it names, or between the two ends when it names none. Answers the converter.
    pub fn wire(
        &mut self,
        (node_out, slot_out): (Uid, &str),
        (node_in, slot_in): (Uid, &str),
        at: Option<usize>,
        convert: Option<Option<[f64; 2]>>,
    ) -> Result<Option<Uid>, String> {
        let (link, out, inp) = self.cable(node_out, slot_out, node_in, slot_in)?;
        let (hop, via) = self.last_hop(link, out, inp, convert)?;
        self.connect(hop, inp, at)?;
        Ok(via)
    }

    /// Move one cable onto another source, another input, or both. With its input kept, the cable
    /// keeps its place in that input's wire order; on a new input it is last, and a single input
    /// gives up the cable it held. `convert` is [`Graph::wire`]'s. Answers the converter.
    pub fn move_link(
        &mut self,
        was: (Uid, &str, Uid, &str),
        (node_out, slot_out): (Uid, &str),
        (node_in, slot_in): (Uid, &str),
        convert: Option<Option<[f64; 2]>>,
    ) -> Result<Option<Uid>, String> {
        let old = self.cable(was.0, was.1, was.2, was.3).ok().map(|(l, _, _)| l);
        let Some(old) = old.filter(|l| self.patch.links.contains_key(&l.key())) else {
            return Err("no such link".into());
        };
        let (link, out, inp) = self.cable(node_out, slot_out, node_in, slot_in)?;
        if link == old {
            return Ok(None);
        }
        let (hop, via) = self.last_hop(link, out, inp, convert)?;
        if hop.enters(old.node_in, old.slot_in) {
            let next = self.patch.links.rewritten(|l| Some(if *l == old { hop } else { *l }));
            self.set_cables(next);
        } else {
            self.cables_mut().disconnect(&old);
            self.connect(hop, inp, None)?;
        }
        Ok(via)
    }

    /// Mint a port of `scope` for `end.slot`, placed beside `at` on the side `dir` faces.
    fn mint_port(&mut self, scope: Uid, dir: Dir, end: Uid, slot: &str, at: [f64; 2]) -> Result<Uid, String> {
        let dtype = self.slot_face(end, slot, dir).map_or(SlotType::Array, |f| f.kind);
        let id = self.create_node(subpatch::boundary_type_name(dir, dtype), None, "", None, Some(scope))?;
        let dx = if dir == Dir::Out { 220.0 } else { -40.0 };
        let _ = self.set_node_pos(id, [at[0] + dx, at[1]]);
        Ok(id)
    }

    /// The single common parent scope of `members`, or an error if they span several scopes.
    fn common_parent(&self, members: &[Uid]) -> Result<Option<Uid>, String> {
        let mut parent: Option<Option<Uid>> = None;
        for &m in members {
            if !self.patch.nodes.contains_key(&m) {
                return Err(format!("group: no such member {m}"));
            }
            let s = self.scope_of(m);
            match parent {
                None => parent = Some(s),
                Some(prev) if prev != s => return Err("group: members span multiple scopes".into()),
                _ => {}
            }
        }
        parent.ok_or_else(|| "group: empty selection".into())
    }

    /// Group `members` into a new scope at `pos`: the facade, a port for every stream that crosses
    /// its wall, and the members moved inside. A boundary port among `members` stays where it is: it
    /// is a port of the scope it is in. Answers the scope's uid.
    pub fn group_nodes(&mut self, members: &[Uid], pos: [f64; 2]) -> Result<Uid, String> {
        // 1. Validate BEFORE any mutation: each exists, and all share one parent scope.
        let parent = self.common_parent(members)?;
        let members: Vec<Uid> = members.iter().copied().filter(|m| self.stub(*m).is_none()).collect();
        if members.is_empty() {
            return Err("group: a boundary port stays with its sub-patch — select a node to group".into());
        }
        let member_set: HashSet<Uid> = members.iter().copied().collect();
        let scope_uid = self.mint();
        // Registered BEFORE its ports are minted, so each port's fresh name sees the ones before it
        // and `nd()` can tell two ports apart.
        let disp = goofi_core::fresh_name("subpatch", 0, |name| self.name_taken(name, None));
        self.patch.nodes.insert(scope_uid, Arc::new(NodeEntry::new(Kind::Facade, disp, pos)));
        self.set_member_scope(scope_uid, parent);

        // 2. A cable with exactly one end inside crosses the wall, at a port. A port relays ONE
        //    stream: an output of a member has one port, whatever it fans out to; a cable coming in
        //    has its own, so a multi input keeps every wire it held.
        let inside = |g: &Self, u: Uid| g.ancestors(u).any(|a| member_set.contains(&a));
        let mut outs: HashMap<(Uid, &'static str), Uid> = HashMap::new();
        let mut cut: HashMap<Link, Uid> = HashMap::new();
        let (mut in_n, mut out_n) = (0usize, 0usize);
        for l in self.links_view() {
            let port = match (inside(self, l.node_out), inside(self, l.node_in)) {
                (true, false) => match outs.get(&(l.node_out, l.slot_out)) {
                    Some(id) => *id,
                    None => {
                        let id = self.mint_port(scope_uid, Dir::Out, l.node_out, l.slot_out, [pos[0], pos[1] + 40.0 * out_n as f64])?;
                        out_n += 1;
                        outs.insert((l.node_out, l.slot_out), id);
                        id
                    }
                },
                (false, true) => {
                    in_n += 1;
                    self.mint_port(scope_uid, Dir::In, l.node_in, l.slot_in, [pos[0], pos[1] + 40.0 * (in_n - 1) as f64])?
                }
                _ => continue,
            };
            cut.insert(l, port);
        }

        // 3. Re-tag membership. Members stay live; only `scope_of` changes.
        for &m in &members {
            self.set_member_scope(m, Some(scope_uid));
        }

        // 4. Each cut cable is two halves. The half that reaches the cable's input stands where the
        //    cable stood, so the input's wire order is as it was; the half that feeds the port is new.
        let value = subpatch::BOUNDARY_SLOT;
        let mut next = self.patch.links.rewritten(|l| Some(cut.get(l).map_or(*l, |port| l.from(*port, value))));
        for l in self.links_view() {
            if let Some(port) = cut.get(&l) {
                let feed = Link { node_in: *port, slot_in: value, ..l };
                next.0.entry(feed.key()).or_insert(feed);
            }
        }
        for l in next.values().filter(|l| cut.values().any(|p| *p == l.node_out || *p == l.node_in)) {
            self.same_scope(l)?;
        }
        self.set_cables(next);
        Ok(scope_uid)
    }

    /// Dissolve a scope, joining the cables it cut: the halves that met at a port are one cable
    /// again, in the place the input's half stood, and a cable that ran straight through the scope
    /// from an IN port to an OUT port is joined across both. Uid-stable.
    pub fn expand_instance(&mut self, scope: Uid) -> Result<(), String> {
        if !self.is_facade(scope) {
            return Err(format!("expand_instance: no such scope {scope}"));
        }
        let restored = self.scope_members(Some(scope));
        let parent = self.scope_of(scope); // the grandparent scope members fall back to
        let ports: HashSet<Uid> = self.ports_of(scope).into_iter().collect();

        // The source behind a port of this wall, through every port of it the stream passes.
        let links = self.patch.links.clone();
        let source = |port: Uid| {
            let mut seen: HashSet<Uid> = HashSet::new();
            let mut at = port;
            loop {
                let feed = links.feed(at).filter(|_| seen.insert(at))?;
                if !ports.contains(&feed.node_out) {
                    return Some((feed.node_out, feed.slot_out));
                }
                at = feed.node_out;
            }
        };
        let next = links.rewritten(|l| match (ports.contains(&l.node_out), ports.contains(&l.node_in)) {
            (_, true) => None,
            (false, false) => Some(*l),
            (true, false) => source(l.node_out).map(|(node, slot)| l.from(node, slot)),
        });

        let mut gone = ports;
        gone.insert(scope);
        let unbind = self.arrangement().unbind(&gone);
        for &m in &restored {
            self.set_member_scope(m, parent);
        }
        for u in &gone {
            self.patch.nodes.shift_remove(u);
        }
        self.set_cables(next);
        if !unbind.is_empty() {
            self.arrangement_mut().set_contents(&unbind);
        }
        Ok(())
    }

    /// The cables of a removed set gone, and each cable a removed leaf fed given to the source that
    /// bridges it, in the place it stood.
    pub(crate) fn drop_cables(&mut self, gone: &HashSet<Uid>, bridges: &HashMap<Link, Link>) {
        let next = self.patch.links.rewritten(|l| match bridges.get(l) {
            Some(bridge) => Some(*bridge),
            None => (!gone.contains(&l.node_out) && !gone.contains(&l.node_in)).then_some(*l),
        });
        self.set_cables(next);
    }

    /// The cables a leaf about to go leaves behind, by the cable each one replaces: each consumer of
    /// one of its outputs is fed by the first wired input of the leaf, in declaration order, whose
    /// source feeds the consumer's slot.
    pub(crate) fn bridges_around(&self, uid: Uid) -> HashMap<Link, Link> {
        let links = &self.patch.links;
        let sources: Vec<(Uid, &'static str, SlotType)> = self
            .slots(uid, Dir::In)
            .iter()
            .filter_map(|(name, _, _)| links.values().find(|l| l.enters(uid, name)))
            .filter_map(|l| self.slot_face(l.node_out, l.slot_out, Dir::Out).map(|f| (l.node_out, l.slot_out, f.kind)))
            .collect();
        links
            .values()
            .filter(|l| l.node_out == uid && l.node_in != uid)
            .filter_map(|l| {
                let into = self.slot_face(l.node_in, l.slot_in, Dir::In)?.kind;
                let &(node_out, slot_out, _) = sources.iter().find(|(src, _, kind)| *src != l.node_in && kind.feeds(into))?;
                Some((*l, l.from(node_out, slot_out)))
            })
            .collect()
    }

    /// Drop the cables of `uid` that its slots no longer take: a slot the class retired, a kind
    /// that no longer feeds, and every cable after the first on an input that is no longer multi.
    pub(crate) fn prune_cables(&mut self, uid: Uid) {
        let mut single: HashSet<&'static str> = HashSet::new();
        let next = self.patch.links.rewritten(|l| {
            if l.node_in != uid && l.node_out != uid {
                return Some(*l);
            }
            let out = self.slot_face(l.node_out, l.slot_out, Dir::Out)?;
            let inp = self.slot_face(l.node_in, l.slot_in, Dir::In)?;
            let fits = out.kind.feeds(inp.kind) && (inp.multi || l.node_in != uid || single.insert(l.slot_in));
            fits.then_some(*l)
        });
        self.set_cables(next);
    }
}
