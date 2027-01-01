//! The panel-type and viewer-kind vocabularies — the one place each word is declared, and the
//! source the frontend's module is generated from. The BEHAVIOUR keyed off a word stays client-side.

use goofi_graph::layout::{DEFAULT_PANEL_TYPE, EMPTY_PANEL_TYPE};
use goofi_core::SlotType;
use goofi_graph::subpatch::{Dir, BOUNDARY_SLOT, BOUNDARY_TYPES, SCOPE_TYPE};
use serde_json::{json, Value};

/// One panel type — what a layout entry's `panel_type` may say.
pub struct PanelType {
    /// The layout key. Stored in the `.gfi`, so renaming one is a migration, not an edit.
    pub id: &'static str,
    pub title: &'static str,
    /// A name from the frontend's one icon set, typed as `IconName` on the generated side.
    pub icon: &'static str,
    /// Whether a node can be BOUND to this panel (`state.node`).
    pub accepts_node: bool,
    /// What the panel shows, in a few words.
    pub doc: &'static str,
}

/// What a viewer kind can be handed: dtype and dimensions in one enum, so "a STRING viewer that
/// draws 2-D arrays" cannot be written down.
pub enum Draws {
    /// `draws` is what the component renders; `accepts` is the equal-or-wider range its ViewSpec
    /// declares, so a frame it only SUMMARISES still arrives reduced.
    Array { draws: (u8, u8), accepts: (u8, u8) },
    /// A kind PINNED to a non-array dtype: that dtype's slots always resolve to this kind.
    Pinned(&'static str),
}

/// One viewer kind — what a viewer panel's `state.kind` and a node's stored per-slot view may say.
pub struct ViewerKind {
    pub id: &'static str,
    pub draws: Draws,
    /// What the kind shows, in a few words.
    pub doc: &'static str,
}

impl ViewerKind {
    /// The `Data` dtype this kind serves, in the spelling the wire uses.
    pub fn dtype(&self) -> &'static str {
        match self.draws {
            Draws::Array { .. } => "ARRAY",
            Draws::Pinned(d) => d,
        }
    }
}

/// Declaration order is the order the panel menu lists them in; `empty` must lead, because the
/// framework registers its placeholder before any app panel.
pub static PANEL_TYPES: &[PanelType] = &[
    PanelType { id: "empty", title: "Empty", icon: "square-dashed", accepts_node: false,
                doc: "a placeholder with no content yet — what a fresh split births" },
    PanelType { id: "node-editor", title: "Node Editor", icon: "workflow", accepts_node: false,
                doc: "the patch canvas — nodes, wires and sub-patches" },
    PanelType { id: "inspector", title: "Inspector", icon: "sliders-horizontal", accepts_node: true,
                doc: "the parameters, metadata and errors of one node" },
    PanelType { id: "viewer", title: "Viewer", icon: "activity", accepts_node: true,
                doc: "live frames from one output slot, drawn by `state.kind`" },
    PanelType { id: "console", title: "Console", icon: "terminal", accepts_node: true,
                doc: "the patch log; a bound node filters it to that node" },
    PanelType { id: "variables", title: "Variables", icon: "globe", accepts_node: false,
                doc: "the patch variables, which any expression can read" },
    PanelType { id: "control", title: "Control", icon: "sliders-vertical", accepts_node: false,
                doc: "knobs, sliders and text widgets over one group of variables" },
    PanelType { id: "machine", title: "State machine", icon: "waypoints", accepts_node: false,
                doc: "one state machine: its states, transitions and playheads on a canvas" },
    PanelType { id: "timeline", title: "Timeline", icon: "chart-no-axes-gantt", accepts_node: false,
                doc: "every track of notes and of keyframed curves on one time axis, and the clock they play on; `state.hidden` lists the track ids this panel hides, `state.sizes` is how large it draws a track by id" },
    PanelType { id: "agent", title: "Agent", icon: "bot", accepts_node: false,
                doc: "a terminal on an agent harness, running in the patch workspace" },
    PanelType { id: "recorder", title: "Recorder", icon: "circle-dot", accepts_node: true,
                doc: "capture the output slots of any node to disk, on one clock" },
];

/// The ARRAY kinds first, in the order the viewer's dropdown offers them; the pinned ones after.
pub static VIEWER_KINDS: &[ViewerKind] = &[
    ViewerKind { id: "line", draws: Draws::Array { draws: (0, 2), accepts: (0, 3) },
                 doc: "a time plot: one series (1-D) or one per channel (C, N); or, as a setting, the trajectory over pairs of rows" },
    ViewerKind { id: "image", draws: Draws::Array { draws: (2, 3), accepts: (2, 3) },
                 doc: "a bitmap: (H, W), or (H, W, C) for 1–4 channels" },
    ViewerKind { id: "brain", draws: Draws::Array { draws: (1, 2), accepts: (1, 2) },
                 doc: "a scalp map of one scalar per channel (1-D), or the connectivity between named channels (2-D) as a ring or in 3-D" },
    ViewerKind { id: "string", draws: Draws::Pinned("STRING"), doc: "the text of a STRING slot" },
    ViewerKind { id: "table", draws: Draws::Pinned("TABLE"), doc: "the rows of a TABLE slot" },
];

pub fn panel_type(id: &str) -> Option<&'static PanelType> {
    PANEL_TYPES.iter().find(|p| p.id == id)
}

pub fn panel_type_ids() -> Vec<&'static str> {
    PANEL_TYPES.iter().map(|p| p.id).collect()
}

/// The viewer kind a slot of each dtype opens with: the first kind that serves that dtype. An
/// engine-local kind reaches a viewer through its engine's tap, so it names what draws the tap's.
pub fn default_kind(dtype: SlotType) -> &'static str {
    if dtype == SlotType::Texture {
        return "image";
    }
    VIEWER_KINDS.iter().find(|k| k.dtype() == dtype.name()).map_or("line", |k| k.id)
}

pub fn viewer_kind_ids() -> Vec<&'static str> {
    VIEWER_KINDS.iter().map(|k| k.id).collect()
}

/// The vocabularies as prose, for the op docs a caller reads BEFORE it calls.
fn described(entries: impl Iterator<Item = (&'static str, &'static str)>) -> String {
    entries.map(|(id, doc)| format!("{id} ({doc})")).collect::<Vec<_>>().join("; ")
}
pub fn panel_types_help() -> String {
    described(PANEL_TYPES.iter().map(|p| (p.id, p.doc)))
}
pub fn viewer_kinds_help() -> String {
    described(VIEWER_KINDS.iter().map(|k| (k.id, k.doc)))
}
pub fn boundary_types_help() -> String {
    BOUNDARY_TYPES.iter().map(|(name, _, _)| *name).collect::<Vec<_>>().join("/")
}

/// The same tables as data: what `op vocabulary` answers, and what a reference is written from.
pub fn catalog() -> Value {
    let dims = |(lo, hi): (u8, u8)| json!([lo, hi]);
    json!({
        "data_types": SlotType::ALL.iter().map(|t| json!({
            "name": t.name(),
            "feeds": SlotType::ALL.iter().filter(|into| t.feeds(**into)).map(|into| into.name()).collect::<Vec<_>>(),
            "engine_local": t.engine_local(),
        })).collect::<Vec<_>>(),
        "seams": seams().map(|(from, into, ty)| json!({ "from": from.name(), "into": into.name(), "type": ty })).collect::<Vec<_>>(),
        "panel_types": PANEL_TYPES.iter().map(|p| json!({
            "id": p.id, "title": p.title, "icon": p.icon, "accepts_node": p.accepts_node, "doc": p.doc,
        })).collect::<Vec<_>>(),
        "default_panel_type": DEFAULT_PANEL_TYPE,
        "viewer_kinds": VIEWER_KINDS.iter().map(|k| {
            let (draws, accepts) = match k.draws {
                Draws::Array { draws, accepts } => (Some(dims(draws)), Some(dims(accepts))),
                Draws::Pinned(_) => (None, None),
            };
            json!({ "id": k.id, "dtype": k.dtype(), "draws": draws, "accepts": accepts, "doc": k.doc })
        }).collect::<Vec<_>>(),
        "boundary_types": BOUNDARY_TYPES.iter().map(|(name, dir, dtype)| json!({
            "type": name, "dir": dir.name(), "dtype": dtype.name(),
        })).collect::<Vec<_>>(),
        "boundary_slot": BOUNDARY_SLOT,
        "scope_type": SCOPE_TYPE,
        "tags": goofi_core::node::Tag::ALL.iter().map(|t| t.as_str()).collect::<Vec<_>>(),
        "control_kinds": goofi_core::variables::ControlKind::ALL.iter().map(|k| json!({
            "id": k.as_str(), "draws": k.draws(),
        })).collect::<Vec<_>>(),
        "expression": {
            "builtins": goofi_core::node::expr::BUILTINS.iter().map(|b| json!({
                "name": b.name, "kind": b.kind, "scope": b.scope, "signature": b.signature, "doc": b.doc,
                "args": b.args.iter().map(|a| json!({
                    "name": a.name, "kind": a.kind, "default": a.default, "options": a.options, "keyword": a.keyword, "doc": a.doc,
                })).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
            "math": goofi_core::node::expr::MATH,
            "math_constants": goofi_core::node::expr::MATH_CONSTANTS,
        },
    })
}

/// Every pair of kinds a seam node joins, with that node's type.
fn seams() -> impl Iterator<Item = (SlotType, SlotType, String)> {
    SlotType::ALL
        .iter()
        .flat_map(|from| SlotType::ALL.iter().filter_map(move |into| Some((*from, *into, goofi_core::seam_type(*from, *into)?))))
}

/// The frontend's vocabulary module, generated from the tables above and checked into the tree.
pub fn typescript() -> String {
    let dtypes = SlotType::ALL.iter().map(|t| format!("'{}'", t.name())).collect::<Vec<_>>().join(" | ");
    let feeds = SlotType::ALL
        .iter()
        .flat_map(|out| SlotType::ALL.iter().filter(|into| out.feeds(**into)).map(move |into| format!("'{}>{}'", out.name(), into.name())))
        .collect::<Vec<_>>()
        .join(", ");
    let seams = seams().map(|(from, into, ty)| format!("'{}>{}': '{ty}'", from.name(), into.name())).collect::<Vec<_>>().join(", ");
    let defaults = SlotType::ALL
        .iter()
        .map(|t| format!("\t{}: '{}',\n", t.name(), default_kind(*t)))
        .collect::<String>();
    let panel_ids = PANEL_TYPES.iter().map(|p| format!("\n\t| '{}'", p.id)).collect::<String>();
    let kind_ids = VIEWER_KINDS.iter().map(|k| format!("\n\t| '{}'", k.id)).collect::<String>();
    let panels = PANEL_TYPES
        .iter()
        .map(|p| {
            format!(
                "\t{{ id: '{}', title: '{}', icon: '{}', doc: '{}' }},\n",
                p.id, p.title, p.icon, p.doc
            )
        })
        .collect::<String>();
    let dims = |r: Option<(u8, u8)>| match r {
        Some((lo, hi)) => format!("[{lo}, {hi}]"),
        None => "null".into(),
    };
    let kinds = VIEWER_KINDS
        .iter()
        .map(|k| {
            let (draws, accepts) = match k.draws {
                Draws::Array { draws, accepts } => (Some(draws), Some(accepts)),
                Draws::Pinned(_) => (None, None),
            };
            format!(
                "\t{{ id: '{}', dtype: '{}', draws: {}, accepts: {}, doc: '{}' }},\n",
                k.id,
                k.dtype(),
                dims(draws),
                dims(accepts),
                k.doc
            )
        })
        .collect::<String>();
    let tags = goofi_core::node::Tag::ALL.iter().map(|t| format!("'{}'", t.as_str())).collect::<Vec<_>>().join(", ");
    let controls = goofi_core::variables::ControlKind::ALL
        .iter()
        .map(|k| {
            let (w, h) = k.born_box();
            format!("\t{{ id: '{}', draws: '{}', w: {w}, h: {h} }},\n", k.as_str(), k.draws())
        })
        .collect::<String>();
    let columns = goofi_core::variables::CONTROL_COLUMNS;
    let quoted = |fields: &[&str]| fields.iter().map(|f| format!("'{f}'")).collect::<Vec<_>>().join(", ");
    let state_fields = quoted(&goofi_graph::machine::STATE_FIELDS);
    let me_fields = quoted(&goofi_graph::machine::ME_FIELDS);
    let playhead_fields = quoted(&goofi_graph::machine::OWN);
    let own_groups = quoted(&goofi_core::variables::OWN_GROUPS);
    let reserved = quoted(goofi_core::variables::RESERVED);
    let note_names = quoted(goofi_core::scale::NOTES);
    // Each named scale as the semitones above its root nearest its degrees: what a keyboard marks.
    let scales: String = goofi_core::scale::PRESET_NAMES
        .iter()
        .map(|name| {
            let mut degrees = [0.0; goofi_core::scale::MAX_DEGREES];
            let n = goofi_core::scale::Recipe::preset(name).degrees(&mut degrees);
            let mut semitones: Vec<u32> = degrees[..n].iter().map(|cents| (cents / 100.0).round() as u32 % 12).collect();
            semitones.sort_unstable();
            semitones.dedup();
            format!("\t{name}: [{}],\n", semitones.iter().map(u32::to_string).collect::<Vec<_>>().join(", "))
        })
        .collect();
    let expr_args = |args: &[goofi_core::node::expr::Arg]| {
        args.iter()
            .map(|a| {
                format!(
                    "\t\t{{ name: '{}', kind: '{}', default: {}, options: [{}], keyword: {}, doc: {} }},\n",
                    a.name,
                    a.kind,
                    a.default.map_or("null".to_string(), |d| json!(d).to_string()),
                    quoted(a.options),
                    a.keyword,
                    json!(a.doc)
                )
            })
            .collect::<String>()
    };
    let builtins = goofi_core::node::expr::BUILTINS
        .iter()
        .map(|b| {
            format!(
                "\t{{ name: '{}', kind: '{}', scope: '{}', signature: {}, doc: {}, pick: {}, args: [\n{}\t] }},\n",
                b.name,
                b.kind,
                b.scope,
                json!(b.signature),
                json!(b.doc),
                b.pick.map_or("null".to_string(), |p| format!("'{p}'")),
                expr_args(b.args)
            )
        })
        .collect::<String>();
    let math = quoted(goofi_core::node::expr::MATH);
    let math_constants = quoted(goofi_core::node::expr::MATH_CONSTANTS);
    let boundaries = BOUNDARY_TYPES
        .iter()
        .map(|(name, dir, dtype)| {
            format!("\t{{ type: '{name}', dir: '{}', dtype: '{}' }},\n", dir.name(), dtype.name())
        })
        .collect::<String>();
    format!(
        "// GENERATED from backend/goofi-bridge/src/vocab.rs — do not edit by hand.\n\
         // Panel types and viewer kinds are declared ONCE, in the manager: naming one that is not\n\
         // in the table is a type error here and a teachable refusal there. The BEHAVIOUR keyed off\n\
         // a word stays client-side — which component renders a panel type (`panels/register.ts`),\n\
         // and whether a particular array draws (`viewers/registry.ts`). Regenerate by running\n\
         // `cargo test -p goofi-tests contracts::`, which rewrites this file when it drifts.\n\
         import type {{ IconName }} from '#lib/ui/index.ts';\n\
         import type {{ ControlKind }} from './generated';\n\
         \n\
         export type PanelTypeId ={panel_ids};\n\
         \n\
         /** The panel type a brand-new tab starts with. */\n\
         export const DEFAULT_PANEL_TYPE = '{DEFAULT_PANEL_TYPE}';\n\
         /** The placeholder a split births, whose in-panel grid chooses its content. */\n\
         export const EMPTY_PANEL_TYPE = '{EMPTY_PANEL_TYPE}';\n\
         \n\
         export type ViewerKind ={kind_ids};\n\
         \n\
         export interface PanelTypeInfo {{\n\
         \treadonly id: PanelTypeId;\n\
         \treadonly title: string;\n\
         \treadonly icon: IconName;\n\
         \treadonly doc: string;\n\
         }}\n\
         \n\
         /** The slot kinds, as the manager names them. */\n\
         export type SlotDtype = {dtypes};\n\
         \n\
         export interface ViewerKindInfo {{\n\
         \treadonly id: ViewerKind;\n\
         \t/** The slot dtype this kind serves. A non-ARRAY dtype PINS its kind: a STRING slot is\n\
         \t * always drawn by the string viewer, whatever kind was stored. */\n\
         \treadonly dtype: SlotDtype;\n\
         \t/** The dimension range the component actually renders — null for a pinned kind. */\n\
         \treadonly draws: readonly [number, number] | null;\n\
         \t/** The dimension range its ViewSpec declares compatible: equal or wider than `draws`,\n\
         \t * so a frame the viewer only summarises still arrives reduced. */\n\
         \treadonly accepts: readonly [number, number] | null;\n\
         \treadonly doc: string;\n\
         }}\n\
         \n\
         export const PANEL_TYPES: readonly PanelTypeInfo[] = [\n{panels}];\n\
         \n\
         export const VIEWER_KINDS: readonly ViewerKindInfo[] = [\n{kinds}];\n\
         \n\
         /** The closed vocabulary a node's `tags` come from — the palette facets by it. */\n\
         export const TAGS = [{tags}] as const;\n\
         \n\
         export interface ControlKindInfo {{\n\
         \treadonly id: ControlKind;\n\
         \t/** What a widget of this kind draws: one number, a text, an image, a vector, a colour, an envelope, or any frame's truth. */\n\
         \treadonly draws: 'number' | 'text' | 'image' | 'vector' | 'color' | 'envelope' | 'any';\n\
         \t/** The box it is born in, in grid units. */\n\
         \treadonly w: number;\n\
         \treadonly h: number;\n\
         }}\n\
         \n\
         /** The widget kinds a control panel offers, in palette order. */\n\
         export const CONTROL_KINDS: readonly ControlKindInfo[] = [\n{controls}];\n\
         \n\
         /** How many columns a control panel's grid is, whatever its pixel width. */\n\
         export const CONTROL_COLUMNS = {columns};\n\
         \n\
         /** What `sm('state')` answers a machine's expression: the residents, their names from the\n\
          * longest resident to the newest, and the arrivals and departures of this instant. */\n\
         export const STATE_FIELDS = [{state_fields}] as const;\n\
         /** What `me` answers a machine's expression before the playhead's attributes. */\n\
         export const ME_FIELDS = [{me_fields}] as const;\n\
         /** What a machine's group holds for a playhead before its attributes: `sm('machine').<playhead>_<x>` in a param's expression. */\n\
         export const PLAYHEAD_FIELDS = [{playhead_fields}] as const;\n\
         /** The variable groups goofi owns: each named for life, and no control panel draws one. */\n\
         export const OWN_GROUPS = [{own_groups}] as const;\n\
         /** Python's keywords and goofi's own `variables`: no name an expression reads is one. */\n\
         export const RESERVED = [{reserved}] as const;\n\
         /** The twelve notes by name, from C: what a root is one of. */\n\
         export const NOTE_NAMES = [{note_names}] as const;\n\
         /** The named scales, each as the semitones above its root nearest its degrees. */\n\
         export const SCALES: Record<string, readonly number[]> = {{\n{scales}}};\n\
         \n\
         export interface ExprArgInfo {{\n\
         \treadonly name: string;\n\
         \t/** What it takes, in a word. */\n\
         \treadonly kind: string;\n\
         \t/** The default as the user would spell it; null is required. */\n\
         \treadonly default: string | null;\n\
         \t/** The closed set of strings it takes, where there is one. */\n\
         \treadonly options: readonly string[];\n\
         \t/** Keyword-only: spelled `name=value`. */\n\
         \treadonly keyword: boolean;\n\
         \treadonly doc: string;\n\
         }}\n\
         \n\
         export interface ExprBuiltinInfo {{\n\
         \treadonly name: string;\n\
         \treadonly kind: 'function' | 'value' | 'namespace';\n\
         \t/** Where it reads: every expression, a param's, or a machine's. */\n\
         \treadonly scope: 'all' | 'node' | 'machine';\n\
         \treadonly signature: string;\n\
         \treadonly doc: string;\n\
         \t/** What its one name argument picks from the live patch. */\n\
         \treadonly pick: 'node' | 'machine' | null;\n\
         \treadonly args: readonly ExprArgInfo[];\n\
         }}\n\
         \n\
         /** Every name an expression may use beyond Python's own, numpy and math: what the editor completes and documents. */\n\
         export const EXPR_BUILTINS: readonly ExprBuiltinInfo[] = [\n{builtins}];\n\
         /** The names `from math import *` brings into every expression. */\n\
         export const EXPR_MATH = [{math}] as const;\n\
         export const EXPR_MATH_CONSTANTS = [{math_constants}] as const;\n\
         \n\
         /** The type a sub-patch facade wears in the document. It is not in the palette — grouping\n\
          * is what makes one. */\n\
         export const SCOPE_TYPE = '{SCOPE_TYPE}';\n\
         \n\
         /** The one slot a boundary port carries. */\n\
         export const BOUNDARY_SLOT = '{BOUNDARY_SLOT}';\n\
         \n\
         export interface BoundaryTypeInfo {{\n\
         \treadonly type: string;\n\
         \t/** An `in` port FEEDS the sub-patch, so it wears an output and is a link's SOURCE. */\n\
         \treadonly dir: 'in' | 'out';\n\
         \treadonly dtype: SlotDtype;\n\
         }}\n\
         \n\
         /** The boundary port types: a port's direction and dtype ARE its type. */\n\
         export const BOUNDARY_TYPES: readonly BoundaryTypeInfo[] = [\n{boundaries}];\n\
         \n\
         export const boundaryType = (type: string): BoundaryTypeInfo | undefined =>\n\
         \tBOUNDARY_TYPES.find((b) => b.type === type);\n\
         \n\
         /** Which output kind may feed which input kind — the manager's one link rule, projected. */\n\
         export const FEEDS: ReadonlySet<string> = new Set([{feeds}]);\n\
         export const feeds = (out: SlotDtype, into: SlotDtype): boolean => FEEDS.has(`${{out}}>${{into}}`);\n\
         \n\
         /** The seam node that carries one kind onto the plane of another, by `from>into`: what\n\
          *  `link add --convert` wires through when the library has it. */\n\
         export const SEAMS: Readonly<Record<string, string>> = {{ {seams} }};\n\
         export const seamType = (from: SlotDtype, into: SlotDtype): string | undefined => SEAMS[`${{from}}>${{into}}`];\n\
         \n\
         /** The kind a slot of each dtype opens with, before a viewer has stored one of its own. */\n\
         export const DEFAULT_KIND: Record<SlotDtype, ViewerKind> = {{\n{defaults}}};\n",
    )
}

/// The table as catalog entries, so a palette and `library list` see one vocabulary of node types.
pub fn boundary_catalog(d: crate::schemas::Detail) -> Vec<(String, String, Value)> {
    BOUNDARY_TYPES
        .iter()
        .map(|(name, dir, dtype)| {
            let slot = json!({ BOUNDARY_SLOT: dtype.name() });
            let (inputs, outputs) = match dir {
                Dir::In => (json!({}), slot),
                Dir::Out => (slot, json!({})),
            };
            let mut info = json!({
                "type": name,
                "doc": format!("Sub-patch {} ({})", dir.name(), dtype.name().to_lowercase()),
            });
            if d != crate::schemas::Detail::Index {
                info["source"] = json!("builtin");
                info["tags"] = json!([]);
                info["available"] = json!(true);
                info["missing_deps"] = json!([]);
                info["input_slots"] = inputs;
                info["input_multi"] = json!([]);
                info["output_slots"] = outputs;
            }
            if d == crate::schemas::Detail::Full {
                info["params"] = json!({});
            }
            (String::new(), name.to_string(), info)
        })
        .collect()
}

/// A node's OUTPUT slots as `(key, label, dtype-name)`. The graph owns this — which slots a thing
/// exposes is a fact about the graph, not a vocabulary — so this is the one read, widened.
pub fn output_slots(g: &goofi_graph::Graph, uid: goofi_graph::Uid) -> Vec<(String, String, &'static str)> {
    g.slots(uid, Dir::Out).into_iter().map(|(k, l, d)| (k, l, d.name())).collect()
}

/// Check one word against a vocabulary, refusing with the whole set.
fn check(field: &str, word: &str, valid: Vec<&'static str>) -> Result<(), String> {
    match valid.contains(&word) {
        true => Ok(()),
        false => Err(format!("no {field} `{word}` — this app has: {}", valid.join(", "))),
    }
}

/// Resolve a slot word — key or display label — to the KEY, refusing by naming the real ones.
pub fn resolve_slot(g: &goofi_graph::Graph, uid: goofi_graph::Uid, slot: &str) -> Result<String, String> {
    let slots = output_slots(g, uid);
    if let Some((key, _, _)) = slots.iter().find(|(key, label, _)| key == slot || label == slot) {
        return Ok(key.clone());
    }
    let have: Vec<&str> = slots.iter().map(|(_, l, _)| l.as_str()).collect();
    Err(format!("node `{}` has no output slot `{slot}` — it has: {}", crate::named(g, uid), have.join(", ")))
}

/// Validate a `node edit` viewer patch — `--viewer` entries already folded to `{slot: view}`. A
/// uid naming no node is left alone, because the engine's own write refuses it by name.
pub fn check_viewers(
    g: &goofi_graph::Graph,
    uid: goofi_graph::Uid,
    viewers: &serde_json::Map<String, Value>,
) -> Result<(), String> {
    if g.node_type(uid).is_none() {
        return Ok(());
    }
    for (slot, view) in viewers {
        resolve_slot(g, uid, slot)?;
        if let Some(kind) = view.get("kind").and_then(Value::as_str).filter(|k| !k.is_empty()) {
            check("viewer kind", kind, viewer_kind_ids())?;
        }
    }
    Ok(())
}

/// Validate a `layout panel edit` write against the vocabularies and the node it binds, BEFORE the layout
/// is planned. `bound` is the node the panel ENDS UP bound to, since a state write merges.
pub fn check_panel(
    plugins: &crate::plugins::Plugins,
    g: &goofi_graph::Graph,
    ty: Option<&str>,
    state: Option<&Value>,
    bound: Option<goofi_graph::Uid>,
) -> Result<(), String> {
    if let Some(t) = ty {
        if !plugins.admits_panel(t) {
            check("panel type", t, panel_type_ids())?;
        }
    }
    let key = |k: &str| state.and_then(|s| s.get(k)).and_then(Value::as_str).filter(|v| !v.is_empty());
    if let Some(kind) = key("kind") {
        check("viewer kind", kind, viewer_kind_ids())?;
    }
    if let (Some(slot), Some(uid)) = (key("slot"), bound) {
        resolve_slot(g, uid, slot)?;
    }
    // Refused against the type this write LEAVES the panel with: a `{type, state}` pair is one act.
    if key("node").is_some() {
        if let Some(t) = ty.and_then(panel_type).filter(|t| !t.accepts_node) {
            return Err(format!("a `{}` panel does not bind a node", t.id));
        }
    }
    Ok(())
}
