// GENERATED from the Rust types in goofi-core, goofi-graph and goofi-bridge — do not edit by
// hand. The document, its deltas, a variable and a param descriptor are each declared once,
// in Rust; a field that is not there is a type error here. Regenerate by running
// `cargo test -p goofi-tests contracts::`, which rewrites this file when it drifts.

export type JsonValue = number | string | boolean | Array<JsonValue> | { [key in string]: JsonValue } | null;
export type Literal = number | string | boolean | Literal[];
export type Face = "plain" | "color" | "envelope";
export type Widget = "colormap";
export type Mode = "constant" | "expression";
export type ParamEntry = { value?: Literal, mode?: Mode, expression?: string, };
export type VideoQuality = "small" | "high" | "very_high";
export type RecordedOutput = { slot: string, quality: VideoQuality, };
export type NodeRecord = { type: string, name: string, pos: [number, number], 
/**
 * The scope this record is a member of; absent is ROOT.
 */
scope?: string, params?: { [key in string]: { [key in string]: ParamEntry } }, viewers?: JsonValue, baseline?: JsonValue, record?: Array<RecordedOutput>, };
export type Link = { node_out: string, slot_out: string, node_in: string, slot_in: string, };
export type ControlKind = "knob" | "slider" | "number" | "text" | "toggle" | "dropdown" | "paint" | "vector" | "color" | "envelope";
export type Control = { kind: ControlKind, min?: number, max?: number, step?: number, options?: Array<string>, 
/**
 * A paint pad's side in texels; absent is 128.
 */
resolution?: number, x: number, y: number, w: number, h: number, };
export type Lock = { config: boolean, value: boolean, };
export type VariableRecord = { value?: Literal, control?: Control, 
/**
 * The expression the manager computes it by, bare or in Python; absent is set by hand.
 */
expression?: string, lock?: Lock, };
export type Owner = { "midi": string } | { "machine": string } | { "track": string };
export type Group = { lock: Lock, owner?: Owner, };
export type AttributeKind = { "type": "num", vmin: number, vmax: number, int: boolean, face: Face, } | { "type": "bool" } | { "type": "string", options?: Array<string>, };
export type Attribute = { name: string, default: Literal, kind: AttributeKind, curve: Curve, };
export type Decision = "sequence" | "random" | "expression";
export type Span = number | { min: number, max: number, };
export type State = { name: string, pos: [number, number], values?: Record<string, Literal>, 
/**
 * Per attribute set here, the ADSR that scales its value from a playhead's arrival: attack, decay
 * and release in seconds, sustain in 0..1; a release of -1 holds the sustain.
 */
envelopes?: Record<string, [number, number, number, number]>, 
/**
 * What a playhead leaving the state takes with it, by attribute id: set as it leaves, before
 * the transition's own values and the flight.
 */
exit_values?: Record<string, Literal>, 
/**
 * Per attribute id in `values`, the expression that is its source in the value's place: read
 * as a playhead lands, and again when what it reads moves. Unreadable, the value stands.
 */
value_expressions?: Record<string, string>, 
/**
 * Seconds between decisions, from arrival; 0 decides once, on arrival; -1 never. With no
 * transition out, each interval lands the values again and plays the envelopes.
 */
interval: Span, 
/**
 * Python over the machine's scope to the seconds instead, read for the playhead each time a
 * beat is armed: on arrival and at each beat; a negative value is none. Empty, `interval` holds.
 */
interval_expression?: string, mode: Decision, 
/**
 * The weight of a decision that waits one more interval, in `random`.
 */
noop: number, 
/**
 * Per transition out, by id, its weight in `random`; one left out weighs 1, so a new state
 * draws evenly.
 */
weights: { [key in string]: number }, 
/**
 * In `expression`: Python over `vars.*`, `nd()`, `me`, `sm()` and `t` to the index of the
 * transition out to take; a negative one waits.
 */
expression: string, 
/**
 * The transitions out that go first, by id, in this order: what `sequence` steps through,
 * an `expression` indexes and a tie of conditions falls to. One left out follows, as made.
 */
order: Array<string>, };
export type Curve = "smooth" | "step" | "linear" | "easing" | { "custom": Array<[number, number, number, number, number, number]> };
export type Edge = "rising" | "falling" | "change" | "level";
export type Transition = { 
/**
 * A state's id, or `*` for any state.
 */
from: string, to: string, 
/**
 * Python over `vars.*`, `nd()`, `me`, `sm()` and `t`, read for each playhead resting in `from`
 * as it arrives and at every instant the machine settles after: the playhead takes the
 * transition the instant the condition turns as `edge` says. Empty, the state's decision and
 * a fire alone take it.
 */
condition?: string, edge: Edge, 
/**
 * Seconds; 0 is instant. Each attribute eases over it by its own curve.
 */
duration: Span, 
/**
 * What a playhead taking the transition is set to as it leaves, by attribute id: after the
 * state's exit values, before the flight.
 */
values?: Record<string, Literal>, 
/**
 * A self-transition that sets its values and nothing else: no exit, no entry, and the
 * state's beat and conditions go on as they were.
 */
internal: boolean, };
export type Playhead = { name: string, color: string, start: string, };
export type Machine = { name: string, attributes?: { [key in string]: Attribute }, states?: { [key in string]: State }, transitions?: { [key in string]: Transition }, playheads?: { [key in string]: Playhead }, 
/**
 * What the random draws start from; absent is 0.
 */
seed?: number, };
export type Note = { at: number, length: number, pitch: number, velocity: number, };
export type Key = { at: number, value: number, curve: Curve, };
export type Lanes = { "kind": "note", notes: Array<Note>, } | { "kind": "curve", range: [number, number], 
/**
 * The most samples a second a recording takes of the input.
 */
rate: number, keys: Array<Key>, };
export type Track = { name: string, 
/**
 * What a recording into the track takes in: an expression, as a param's. A note track reads
 * the keys it holds, a device's `vars.pads.notes`; a curve reads its first number. Empty is
 * none.
 */
input: string, } & ({ "kind": "note", notes: Array<Note>, } | { "kind": "curve", range: [number, number], 
/**
 * The most samples a second a recording takes of the input.
 */
rate: number, keys: Array<Key>, });
export type PatchDoc = { 
/**
 * Keyed by uid spelling; a key that is not one is reminted on the way in.
 */
nodes: { [key in string]: NodeRecord }, 
/**
 * Keyed `out.slot>in.slot`, which is derived from the link and never read back.
 */
links?: { [key in string]: Link }, variables?: { [key in string]: VariableRecord }, variable_groups?: { [key in string]: Group }, machines?: { [key in string]: Machine }, timeline?: { [key in string]: Track }, arrangement?: JsonValue, 
/**
 * What each plugin keeps with the patch, by plugin id; a plugin this host lacks keeps its own.
 */
plugins?: { [key in string]: JsonValue }, };
export type Archive = { version: number, goofi: string, 
/**
 * The patch's identity: it names the workspace directory the patch opens in, so an agent
 * harness finds the patch in one place every time. A save-as keeps it.
 */
id?: string, patch: PatchDoc, viewpoint?: JsonValue, };
export type Op = { "op": "put", path: Array<string>, value: JsonValue, } | { "op": "del", path: Array<string>, };
export type ParamShow = { group: string, name: string, any_of: Array<string>, };
export type ParamRole = { "as": "count", section: string, widget: Widget | null, } | { "as": "member", section: string, base: string, slot: number | null, } | { "as": "feed", slot: string, group: string, };
export type ParamBase = { doc: string | null, 
/**
 * What the declaration says this param is worth untouched; `None` for a pulse.
 */
default: Literal | null, 
/**
 * The index of the param's section inside its group; the inspector draws a line between two.
 */
section: number, 
/**
 * The inspector shows the param only while every rule holds; none shows it always.
 */
show: Array<ParamShow>, 
/**
 * The part the param plays in a declared section; `None` for a row of its own.
 */
role: ParamRole | null, 
/**
 * True when the node declared a refresh method for this param.
 */
refreshable: boolean, mode: Mode, expression: string | null, 
/**
 * The active source's bind, compile or arrival error.
 */
error: string | null, };
export type ParamKind = { "type": "num", value: number | number[], vmin: number, vmax: number, int: boolean, options: Array<number>, face: Face, } | { "type": "bool", value: boolean, } | { "type": "string", value: string, options: Array<string> | null, } | { "type": "pulse", value: null, };
/** The control plane's protocol version: a client on another one is told to reload. */
export const PROTOCOL_VERSION = 7;
/** Where a node's code runs. Absent for a port and a facade, which run nowhere. */
export type NodeRuntime = 'native' | 'in-process' | 'subprocess' | 'shader' | 'hosted';
