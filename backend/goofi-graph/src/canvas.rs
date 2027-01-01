//! The grid under both canvases, and the manager's answer when nobody names a place: the footprint
//! a card takes, the packer that fills free cells, and the arrangers that tidy a whole scope.

use goofi_core::node::Uid;
use std::collections::HashMap;

use crate::{machine::Machine, subpatch::Dir, Graph};

/// One cell in flow px: the slot unit, which a hand's drag and the packer both snap to.
pub const GRID: f64 = 24.0;
/// A node card as `app.css` draws it (`--node-*`): width, header, slot unit, open viewer.
const NODE_W: f64 = 233.0;
const HEADER: f64 = 36.0;
const SLOT: f64 = 24.0;
const VIEWER: f64 = 144.0;
/// A state card: `CARD_W` and `CARD_H` in `machine/layout.ts`: its band, its name and one line.
const CARD_W: f64 = 240.0;
const CARD_H: f64 = 96.0;
/// Cells kept clear around a packed card.
const GAP: i64 = 2;

/// A card's place and size in cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
}

fn cells(px: f64) -> i64 {
    (px / GRID).ceil() as i64
}

/// The furthest cell a place is read as: past any canvas a hand reaches, and far inside what
/// the packer's sums hold. A position is whatever a caller wrote, so it is no bound of its own.
const FAR: i64 = 1 << 40;

fn rect_of(pos: [f64; 2], (w, h): (i64, i64)) -> Rect {
    let cell = |px: f64| ((px / GRID).round() as i64).clamp(-FAR, FAR);
    Rect { x: cell(pos[0]), y: cell(pos[1]), w, h }
}

fn px(x: i64, y: i64) -> [f64; 2] {
    [x as f64 * GRID, y as f64 * GRID]
}

/// A node's output slots, each with the height it takes in px: the slot, and its viewer where
/// that is open (the default is open, collapsed on a node with three or more outputs).
fn output_heights(g: &Graph, uid: Uid) -> Vec<(String, f64)> {
    let outs = g.slots(uid, Dir::Out);
    let many = outs.len() >= 3;
    let height = |slot: &str| {
        let collapsed = g.viewers(uid).and_then(|v| v.get(slot)?.get("collapsed")?.as_bool());
        if collapsed.unwrap_or(many) { SLOT } else { SLOT + VIEWER }
    };
    outs.into_iter().map(|(k, _, _)| { let h = height(&k); (k, h) }).collect()
}

/// A node's footprint in cells, from what the document says of it: its slots, and which output
/// viewers are open.
pub fn node_size(g: &Graph, uid: Uid) -> (i64, i64) {
    let ins = g.slots(uid, Dir::In).len().max(1);
    let out_h: f64 = output_heights(g, uid).iter().map(|(_, h)| h).sum();
    (cells(NODE_W), cells(HEADER + out_h.max(ins as f64 * SLOT)))
}

/// The row of a port in cells, counted from its card's first port: an input by its index, an
/// output under the slots and viewers above it. A slot the node does not have reads as the first.
fn port_row(g: &Graph, uid: Uid, slot: &str, dir: Dir) -> i64 {
    match dir {
        Dir::In => g.slots(uid, Dir::In).iter().position(|(k, _, _)| k == slot).unwrap_or(0) as i64,
        Dir::Out => {
            let outs = output_heights(g, uid);
            let at = outs.iter().position(|(k, _)| k == slot).unwrap_or(0);
            cells(outs[..at].iter().map(|(_, h)| h).sum())
        }
    }
}

fn state_size() -> (i64, i64) {
    (cells(CARD_W), cells(CARD_H))
}

fn clear_of(taken: &[Rect], r: Rect) -> bool {
    r.x >= 0
        && r.y >= 0
        && !taken.iter().any(|t| {
            t.x < r.x + r.w + GAP && r.x < t.x + t.w + GAP && t.y < r.y + r.h + GAP && r.y < t.y + t.h + GAP
        })
}

/// The clear place right of `from` in its own row, else down that column, else further right: a
/// chain of adds runs left to right, and a fan-out stacks under the first.
fn pack_right(taken: &[Rect], (w, h): (i64, i64), from: Option<Rect>) -> [f64; 2] {
    // The packer fills cells at or after the origin: a member before it is packed from there.
    let (x0, y0) = from.map_or((0, 0), |f| ((f.x + f.w + GAP).max(0), f.y.max(0)));
    for x in x0.. {
        for y in y0..y0 + 400 {
            if clear_of(taken, Rect { x, y, w, h }) {
                return px(x, y);
            }
        }
    }
    unreachable!("the columns never run out")
}

/// The clear place nearest the centre of what is there, so a machine grows outward.
fn pack_around(taken: &[Rect], (w, h): (i64, i64)) -> [f64; 2] {
    if taken.is_empty() {
        return px(0, 0);
    }
    let n = taken.len() as f64;
    let cx = taken.iter().map(|t| t.x as f64 + t.w as f64 / 2.0).sum::<f64>() / n;
    let cy = taken.iter().map(|t| t.y as f64 + t.h as f64 / 2.0).sum::<f64>() / n;
    let (x0, y0) = (cx.round() as i64, cy.round() as i64);
    let mut best: Option<(f64, i64, i64)> = None;
    for x in (x0 - 40).max(0)..=x0 + 40 {
        for y in (y0 - 40).max(0)..=y0 + 40 {
            if !clear_of(taken, Rect { x, y, w, h }) {
                continue;
            }
            let d = (x as f64 + w as f64 / 2.0 - cx).hypot(y as f64 + h as f64 / 2.0 - cy);
            if best.is_none_or(|b| d < b.0) {
                best = Some((d, x, y));
            }
        }
    }
    best.map_or(px(x0, y0), |(_, x, y)| px(x, y))
}

/// The middle of `uids` on the grid: where a sub-patch born from them goes when its caller names
/// no place, and where a converter goes between the two nodes it joins.
pub fn middle(g: &Graph, uids: &[Uid]) -> [f64; 2] {
    let held: Vec<[f64; 2]> = uids.iter().filter_map(|u| g.pos(*u)).collect();
    let mean = |axis: usize| held.iter().map(|p| p[axis]).sum::<f64>() / held.len().max(1) as f64;
    let snap = |v: f64| (v / GRID).round() * GRID;
    [snap(mean(0)), snap(mean(1))]
}

/// Where a node of a scope goes when its caller names no place: right of the member added before
/// it, which is what it is most often wired from. `uid` is the node as born, so its footprint is
/// read, not guessed.
pub fn place_node(g: &Graph, scope: Option<Uid>, uid: Uid) -> [f64; 2] {
    let taken: Vec<Rect> = g
        .all_uids()
        .into_iter()
        .filter(|u| *u != uid && g.scope_of(*u) == scope)
        .filter_map(|u| Some(rect_of(g.pos(u)?, node_size(g, u))))
        .collect();
    pack_right(&taken, node_size(g, uid), taken.last().copied())
}

/// Where a new state's card goes: the clear cell nearest the machine's other cards.
pub fn place_state(m: &Machine) -> [f64; 2] {
    let taken: Vec<Rect> = m.states.values().map(|s| rect_of(s.pos, state_size())).collect();
    pack_around(&taken, state_size())
}

/// The edges `items` make among themselves, by index; a back edge of a cycle is left out so the
/// rest layers as a flow. `succ(i)` names what i feeds.
fn forward_edges(n: usize, succ: &dyn Fn(usize) -> Vec<usize>) -> Vec<Vec<usize>> {
    let mut preds = vec![Vec::new(); n];
    let mut state = vec![0u8; n]; // 0 unseen, 1 on the stack, 2 done
    fn visit(i: usize, succ: &dyn Fn(usize) -> Vec<usize>, state: &mut [u8], preds: &mut [Vec<usize>]) {
        state[i] = 1;
        for j in succ(i) {
            match state[j] {
                1 => {}
                0 => {
                    preds[j].push(i);
                    visit(j, succ, state, preds);
                }
                _ => preds[j].push(i),
            }
        }
        state[i] = 2;
    }
    for i in 0..n {
        if state[i] == 0 {
            visit(i, succ, &mut state, &mut preds);
        }
    }
    preds
}

/// One cable between two members, by index, with the row of its port at each end.
struct Wire {
    from: usize,
    out: i64,
    to: usize,
    into: i64,
}

/// Layers by depth: a column per dataflow depth, and in it each member on the row where its lead
/// cable runs straight, or under the member before it. The lead cable comes from the nearest
/// column into the topmost input, so the members one node feeds stack in the order of its
/// outputs. Sizes and the answer in cells, per index; `wires` are the forward ones.
fn layer(sizes: &[(i64, i64)], preds: &[Vec<usize>], wires: &[Wire]) -> Vec<(i64, i64)> {
    let n = sizes.len();
    let mut depth = vec![usize::MAX; n];
    fn depth_of(i: usize, preds: &[Vec<usize>], depth: &mut [usize]) -> usize {
        if depth[i] != usize::MAX {
            return depth[i];
        }
        depth[i] = 0;
        let d = preds[i].iter().map(|&p| depth_of(p, preds, depth) + 1).max().unwrap_or(0);
        depth[i] = d;
        d
    }
    for i in 0..n {
        depth_of(i, preds, &mut depth);
    }
    let layers = depth.iter().copied().max().map_or(0, |d| d + 1);
    let columns: Vec<Vec<usize>> = (0..layers).map(|d| (0..n).filter(|&i| depth[i] == d).collect()).collect();
    let lead_in = |i: usize| wires.iter().filter(|w| w.to == i).min_by_key(|w| (depth[i] - depth[w.from], w.into, w.out, w.from));
    let lead_out = |i: usize| wires.iter().filter(|w| w.from == i).min_by_key(|w| (w.out, depth[w.to] - depth[i], w.into, w.to));
    // The row a member wants, then what orders two members that want one row: the port's own.
    type Want = Option<(i64, i64, i64)>;
    let hang = |i: usize, row: &[i64]| -> Want { lead_in(i).map(|w| (row[w.from] + w.out - w.into, row[w.from], w.out)) };
    let reach = |i: usize, row: &[i64]| -> Want { lead_out(i).map(|w| (row[w.to] + w.into - w.out, row[w.to], w.into)) };
    let stack = |column: &[usize], want: &dyn Fn(usize, &[i64]) -> Want, row: &mut [i64]| {
        let mut order: Vec<(Want, usize)> = column.iter().map(|&i| (want(i, row), i)).collect();
        order.sort_by_key(|&(w, i)| (w.is_none(), w, i));
        let mut cursor = i64::MIN;
        for (w, i) in order {
            row[i] = w.map_or(0, |w| w.0).max(cursor);
            cursor = row[i] + sizes[i].1 + GAP;
        }
    };
    // The sources stack in member order and the flow hangs from them; then each source moves to
    // where its own lead cable runs straight, and the flow hangs from them once more.
    let mut row = vec![0i64; n];
    if let Some(sources) = columns.first() {
        stack(sources, &|_, _| None, &mut row);
        for pass in 0..2 {
            for column in &columns[1..] {
                stack(column, &hang, &mut row);
            }
            if pass == 0 {
                stack(sources, &reach, &mut row);
            }
        }
    }
    let first = row.iter().copied().min().unwrap_or(0);
    let mut out = vec![(0, 0); n];
    let mut x = 0i64;
    for column in &columns {
        for &i in column {
            out[i] = (x, row[i] - first);
        }
        x += column.iter().map(|&i| sizes[i].0).max().unwrap_or(0) + GAP;
    }
    out
}

/// The groups that wires join, each in member order, ordered by their first member.
fn components(succ: &[Vec<usize>]) -> Vec<Vec<usize>> {
    let mut near = vec![Vec::new(); succ.len()];
    for (a, bs) in succ.iter().enumerate() {
        for &b in bs {
            near[a].push(b);
            near[b].push(a);
        }
    }
    let mut seen = vec![false; succ.len()];
    let mut groups = Vec::new();
    for i in 0..succ.len() {
        if seen[i] {
            continue;
        }
        seen[i] = true;
        let (mut group, mut todo) = (Vec::new(), vec![i]);
        while let Some(j) = todo.pop() {
            group.push(j);
            for &k in &near[j] {
                if !std::mem::replace(&mut seen[k], true) {
                    todo.push(k);
                }
            }
        }
        group.sort_unstable();
        groups.push(group);
    }
    groups
}

/// The member of `scope` that a link's end lands on, and the slot it wears there: its own, or
/// the port of the sub-patch that holds it.
fn end_in(g: &Graph, scope: Option<Uid>, node: Uid, slot: &str) -> Option<(Uid, String)> {
    let member = g.member_in(scope, node)?;
    Some((member, if member == node { slot.to_string() } else { node.to_hex() }))
}

/// Every member of `scope` moved into dataflow layers: `(uid, pos)` for each, in member order.
/// Each group of wired members is laid out on its own and the groups stack top to bottom, so
/// two flows never share a column. Only links join a group; a param's expression does not.
pub fn arrange_scope(g: &Graph, scope: Option<Uid>) -> Vec<(Uid, [f64; 2])> {
    let members: Vec<Uid> = g.scope_members(scope);
    let index: HashMap<Uid, usize> = members.iter().enumerate().map(|(i, u)| (*u, i)).collect();
    let mut succ = vec![Vec::new(); members.len()];
    let mut wires = Vec::new();
    for l in g.links_view() {
        let (Some((a, out)), Some((b, into))) = (end_in(g, scope, l.node_out, l.slot_out), end_in(g, scope, l.node_in, l.slot_in)) else { continue };
        if a == b {
            continue;
        }
        wires.push(Wire { from: index[&a], out: port_row(g, a, &out, Dir::Out), to: index[&b], into: port_row(g, b, &into, Dir::In) });
        if !succ[index[&a]].contains(&index[&b]) {
            succ[index[&a]].push(index[&b]);
        }
    }
    let sizes: Vec<(i64, i64)> = members.iter().map(|u| node_size(g, *u)).collect();
    let mut out = vec![[0.0, 0.0]; members.len()];
    let mut top = 0i64;
    for group in components(&succ) {
        let local: HashMap<usize, usize> = group.iter().enumerate().map(|(k, &i)| (i, k)).collect();
        let local_succ = |k: usize| succ[group[k]].iter().map(|j| local[j]).collect();
        let preds = forward_edges(group.len(), &local_succ);
        let local_sizes: Vec<(i64, i64)> = group.iter().map(|&i| sizes[i]).collect();
        // A back edge of a cycle hangs nothing: its wires are left out as the edge is.
        let forward: Vec<Wire> = wires
            .iter()
            .filter_map(|w| Some(Wire { from: *local.get(&w.from)?, to: *local.get(&w.to)?, ..*w }))
            .filter(|w| preds[w.to].contains(&w.from))
            .collect();
        let cells = layer(&local_sizes, &preds, &forward);
        for (k, &(x, y)) in cells.iter().enumerate() {
            out[group[k]] = px(x, top + y);
        }
        top += cells.iter().zip(&local_sizes).map(|(c, s)| c.1 + s.1).max().unwrap_or(0) + GAP;
    }
    members.into_iter().zip(out).collect()
}

/// Every state on a ring, in the order a playhead reaches them from its start, the ring sized so
/// the cards clear each other; one state sits at the origin. The machine as it would then be.
pub fn arrange_machine(m: &Machine) -> Machine {
    let names: Vec<&String> = m.states.keys().collect();
    let n = names.len();
    let mut next = m.clone();
    if n == 0 {
        return next;
    }
    let index: HashMap<&String, usize> = names.iter().enumerate().map(|(i, s)| (*s, i)).collect();
    let mut succ = vec![Vec::new(); n];
    for t in m.transitions.values() {
        if let (Some(&a), Some(&b)) = (index.get(&t.from), index.get(&t.to)) {
            if a != b && !succ[a].contains(&b) {
                succ[a].push(b);
            }
        }
    }
    // Reachability order from the first playhead's start, then from whatever is left.
    let first = m.playheads.values().next().and_then(|p| index.get(&p.start).copied()).unwrap_or(0);
    let mut order = Vec::with_capacity(n);
    let mut seen = vec![false; n];
    fn walk(i: usize, succ: &[Vec<usize>], seen: &mut [bool], order: &mut Vec<usize>) {
        seen[i] = true;
        order.push(i);
        for &j in &succ[i] {
            if !seen[j] {
                walk(j, succ, seen, order);
            }
        }
    }
    walk(first, &succ, &mut seen, &mut order);
    for i in 0..n {
        if !seen[i] {
            walk(i, &succ, &mut seen, &mut order);
        }
    }
    let (w, h) = state_size();
    // The smallest ring, grown a cell at a time, on which no two cards meet.
    let ring = |rx: f64| -> Vec<(i64, i64)> {
        let ry = rx * 0.72;
        (0..n)
            .map(|k| {
                let a = -std::f64::consts::FRAC_PI_2 + std::f64::consts::TAU * k as f64 / n as f64;
                ((rx + a.cos() * rx).round() as i64, (ry + a.sin() * ry).round() as i64)
            })
            .collect()
    };
    let clear = |c: &[(i64, i64)]| {
        c.iter().enumerate().all(|(i, a)| c[..i].iter().all(|b| (a.0 - b.0).abs() >= w + GAP || (a.1 - b.1).abs() >= h + GAP))
    };
    let cells = (1..).map(|r| ring(r as f64)).find(|c| clear(c)).unwrap_or_default();
    let min_x = cells.iter().map(|c| c.0).min().unwrap_or(0);
    let min_y = cells.iter().map(|c| c.1).min().unwrap_or(0);
    for (k, &i) in order.iter().enumerate() {
        next.states[names[i]].pos = px(cells[k].0 - min_x, cells[k].1 - min_y);
    }
    next
}
