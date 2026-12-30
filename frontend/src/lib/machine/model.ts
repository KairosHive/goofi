/** The machine as the panel and the inspector read it: a state's decision and the transitions out
 * of it in the order the manager picks among them, the shares of a `random` draw linked so they
 * sum to one, a transition's label, and an edit of several states as one step. */
import type { Decision, Edge, State } from '#lib/api/generated.ts';
import type { MachineView } from '#lib/crdt/graphDoc.ts';
import type { IconName } from '#lib/ui/icons.ts';
import { graph, type MachineOp } from '#lib/stores/graph.svelte.ts';
import { history } from '#lib/stores/history.svelte.ts';
import { notify } from '#lib/stores/notify.svelte.ts';
import { variableFrame, variableValue } from '#lib/stores/variableValues.svelte.ts';
import { CARD_H, dotColor } from './layout';
import { boundsOf, seconds } from './span';

/** What the canvas hands the score: the selected states, lit as columns, and the selected
 * transitions. The settings of each, and of every transition of a selected state, are open under the score's rows. */
export type Subject = { selected: string[]; open: string[] };

export const DECISIONS: { id: Decision; label: string; icon: IconName; title: string }[] = [
	{ id: 'sequence', label: 'seq', icon: 'list-ordered', title: 'Each interval, the next transition out, in order' },
	{ id: 'random', label: 'rand', icon: 'dices', title: 'Each interval, a draw by the shares below; wait is no move' },
	{ id: 'expression', label: 'expr', icon: 'square-function', title: 'Each interval, the index an expression gives; a negative one waits' }
];

/** When a condition takes its transition, as the transition's form offers it. */
export const EDGES: { id: Edge; label: string; title: string }[] = [
	{ id: 'rising', label: 'rise', title: 'Taken at the instant the condition turns true' },
	{ id: 'falling', label: 'fall', title: 'Taken at the instant the condition turns false' },
	{ id: 'change', label: 'change', title: 'Taken at the instant the condition turns, either way' },
	{ id: 'level', label: 'while', title: 'Taken at every instant the machine settles while the condition is true, the arrival included' }
];

/** How often a state decides, in the fewest words: its interval, or what stands in for one. */
export function beat(s: State): string {
	const [lo, hi] = boundsOf(s.interval);
	return s.interval_expression ? 'ƒ' : lo < 0 ? 'never' : hi === 0 ? 'once' : seconds(s.interval, (v) => v.toFixed(2));
}

/** The ids of the transitions out of `state`, `*` ones included, in the order a decision counts
 * them: the state's own `order` first, then every other as it was made. */
export function outgoing(m: MachineView, state: string): string[] {
	const leaves = (id: string): boolean => m.transitions[id]?.from === state || m.transitions[id]?.from === '*';
	const first = (m.states[state]?.order ?? []).filter(leaves);
	return [...first, ...Object.keys(m.transitions).filter((id) => leaves(id) && !first.includes(id))];
}

/** The draw's shares, the wait first then each transition out: the weights over their total, all
 * on the wait when nothing weighs. A transition with no weight weighs 1, as the manager draws it. */
export function shares(s: State, out: string[]): number[] {
	const raw = [s.noop, ...out.map((id) => s.weights[id] ?? 1)];
	const total = raw.reduce((a, b) => a + b, 0);
	return total > 0 ? raw.map((w) => w / total) : raw.map((_, k) => (k === 0 ? 1 : 0));
}

/** `p` with share `i` moved to `v`, the others rescaled to fill the rest in their own ratio, or
 * evenly when they are all 0. */
export function relink(p: number[], i: number, v: number): number[] {
	if (p.length < 2) return [1];
	const at = Math.min(1, Math.max(0, v));
	const rest = p.reduce((a, b, k) => (k === i ? a : a + b), 0);
	return p.map((x, k) => (k === i ? at : rest > 0 ? (x * (1 - at)) / rest : (1 - at) / (p.length - 1)));
}

/** Shares as the `machine state edit` fields that hold them. */
export function weightsOf(p: number[], out: string[]): { noop: number; weights: Record<string, number> } {
	return { noop: p[0], weights: Object.fromEntries(out.map((id, k) => [id, p[k + 1]])) };
}

/** The shares each draw in the hand started on, by machine and state: a drag reads from them, so
 * nothing drifts while its previews move the document. */
const grips = new Map<string, number[]>();

/** Move share `k` of `state`'s draw to `v`, 0 the wait and then each transition out, the others
 * keeping their ratio. A preview until `land`, which writes all of them as one edit. */
export function moveShare(machine: string, m: MachineView, state: string, k: number, v: number, land: boolean): void {
	const out = outgoing(m, state);
	const key = `${machine}/${state}`;
	const base = grips.get(key) ?? shares(m.states[state], out);
	const next = weightsOf(relink(base, k, v), out);
	if (land) {
		grips.delete(key);
		void machineOp(machine, 'machine state edit', { name: state, ...next });
	} else {
		grips.set(key, base);
		graph().previewState(machine, state, next);
	}
}

/** A transition's label: its part in its state's decision (its share of the draw, its turn in the
 * sequence, or its index; nothing for a `*` transition, which has no one state), then its
 * duration. A condition shows in the inspector, where it is read whole. */
export function summary(m: MachineView, id: string): string {
	const t = m.transitions[id];
	const s = m.states[t.from];
	const out = outgoing(m, t.from);
	const k = out.indexOf(id);
	const part = !s ? '' : s.mode === 'sequence' ? `#${k + 1}` : s.mode === 'expression' ? `[${k}]` : `${Math.round(shares(s, out)[k + 1] * 100)}%`;
	return part + (boundsOf(t.duration)[1] > 0 ? ` ${seconds(t.duration)}` : '');
}

/** `patch` into each of the states `ids`, as ONE undo step. */
export async function editEach(machine: string, ids: string[], patch: Record<string, unknown>): Promise<void> {
	const g = graph();
	await history().attempt('machine state edit', async (step) => {
		for (const id of ids) await g.op('machine state edit', { machine, name: id, ...patch }, step);
	});
}

/** The states `ids` taken out as ONE undo step, each with its own transitions. */
export async function removeStates(machine: string, ids: string[]): Promise<void> {
	const g = graph();
	await history().attempt(ids.length === 1 ? 'Delete state' : `Delete ${ids.length} states`, async (step) => {
		for (const id of ids) await g.op('machine state remove', { machine, name: id }, step);
	}, 'Remove state');
}

/** The id of the state the playhead `p` is in, or is moving to: its `state` variable spells the
 * name; before its first frame, the state it starts in. */
export function stateOf(m: MachineView, p: string): string {
	const name = variableValue(playheadVariable(m, m.playheads[p].name, 'state'));
	return name === null ? m.playheads[p].start : (Object.keys(m.states).find((id) => m.states[id].name === name) ?? '');
}

/** The variable `m` publishes an element of its playhead `p` as: an entry of the machine's group. */
export const playheadVariable = (m: MachineView, p: string, element: string): string => `${m.name}.${p}_${element}`;

/** The variables a playhead's place is read from: its `state` and its `progress`. */
export const playheadVariables = (m: MachineView): string[] => Object.values(m.playheads).flatMap(({ name: p }) => [playheadVariable(m, p, 'state'), playheadVariable(m, p, 'progress')]);

/** Every playhead of `m` as its variables tell it: the state it rests in or flies to, the one it
 * left, how far it is, and when it arrived. Read in a reactive scope, it follows them. */
export function playheadsOf(m: MachineView) {
	return Object.entries(m.playheads).map(([id, { name: p, color }], i) => {
		const [stateVar, progressVar] = [playheadVariable(m, p, 'state'), playheadVariable(m, p, 'progress')];
		const progress = Number(variableValue(progressVar) ?? 1);
		// The flight's own frame says where it left from; a jump moves the state frame alone and
		// a landing the progress frame alone, so the later arrival of the two is the one that holds.
		const flight = variableFrame(progressVar)?.meta ?? {};
		const prev = String(flight.prev ?? '');
		const transition = String(flight.transition ?? '');
		const arrived = Math.max(Number(flight.arrived ?? 0), Number(variableFrame(stateVar)?.meta.arrived ?? 0));
		return { id, p, color: dotColor(color, i), state: stateOf(m, id), prev, transition, progress, arrived, flying: prev !== '' && progress < 1 };
	});
}

/** One op on `machine`; a refusal is a notice, named by `verb`. */
export function machineOp(machine: string, op: MachineOp, payload: Record<string, unknown>, verb: string = op): Promise<unknown> {
	return graph().op(op, { machine, ...payload }).catch((e) => notify().failure(verb, e));
}

/** The `pairs` a connection adds: each `[from, to]` that is no loop and not wired yet. */
export function unwired(m: MachineView, pairs: [string, string][]): [string, string][] {
	const wired = new Set(Object.values(m.transitions).map((t) => `${t.from}>${t.to}`));
	return pairs.filter(([from, to]) => from !== to && !wired.has(`${from}>${to}`));
}

/** Transitions `pairs` as ONE step, each `[from, to]`; a pair already wired is left alone. */
export async function connect(machine: string, m: MachineView, pairs: [string, string][], label = 'Connect states'): Promise<void> {
	const fresh = unwired(m, pairs);
	if (fresh.length === 0) return;
	const g = graph();
	await history().attempt(label, async (step) => {
		for (const [from, to] of fresh) await g.op('machine transition add', { machine, from, to }, step);
	});
}

/** Every ordered pair among `states`. */
export const allToAll = (states: string[]): [string, string][] => states.flatMap((a) => states.filter((b) => b !== a).map((b): [string, string] => [a, b]));

/** Each state to the next; with `ring`, the last back to the first. */
export const chained = (states: string[], ring = false): [string, string][] => {
	const pairs = states.slice(1).map((to, i): [string, string] => [states[i], to]);
	if (ring && states.length > 1) pairs.push([states[states.length - 1], states[0]]);
	return pairs;
};

/** `states` in reading order on the canvas: by row of their boxes, then left to right. */
export function byPosition(m: MachineView, states: string[]): string[] {
	const row = (s: string): number => Math.round(m.states[s].pos[1] / CARD_H);
	return [...states].sort((a, b) => row(a) - row(b) || m.states[a].pos[0] - m.states[b].pos[0]);
}

/** `n` new states as ONE step, the manager placing each clear of the others; with `chain`, each
 * wired to the next, and the first from `after` when one is given. Answers their ids. */
export async function addStates(machine: string, n: number, chain: boolean, after: string | null): Promise<string[]> {
	const g = graph();
	const names: string[] = [];
	await history().attempt(n === 1 ? 'Add state' : `Add ${n} states`, async (step) => {
		for (let i = 0; i < n; i++) {
			const r = await g.op<{ id: string }>('machine state add', { machine }, step);
			names.push(r.id);
		}
		if (chain) {
			for (const [from, to] of chained(after ? [after, ...names] : names)) await g.op('machine transition add', { machine, from, to }, step);
		}
	}, 'Add states');
	return names;
}

/** What a copy of states carries: each state whole, what it sets keyed by attribute NAME, and the transitions among them. */
export interface Fragment {
	kind: 'goofi-machine';
	states: Record<string, State>;
	transitions: MachineView['transitions'][string][];
}

export function fragmentOf(m: MachineView, states: string[]): Fragment {
	const set = new Set(states);
	const named = <T>(by: Record<string, T> = {}): Record<string, T> => Object.fromEntries(Object.entries(by).map(([a, v]) => [m.attributes[a]?.name ?? a, v]));
	return {
		kind: 'goofi-machine',
		states: Object.fromEntries(states.map((s) => [s, { ...m.states[s], values: named(m.states[s].values), envelopes: named(m.states[s].envelopes), exit_values: named(m.states[s].exit_values), value_expressions: named(m.states[s].value_expressions) }])),
		transitions: Object.values(m.transitions).filter((t) => set.has(t.from) && set.has(t.to)).map((t) => ({ ...t, values: named(t.values) }))
	};
}

export function parseFragment(text: string): Fragment | null {
	try {
		const f = JSON.parse(text);
		return f && f.kind === 'goofi-machine' && f.states && Array.isArray(f.transitions) ? (f as Fragment) : null;
	} catch {
		return null;
	}
}

/** The fragment into `machine` as ONE step, each state `offset` from where it was copied, named
 * by the manager and set on this machine's attributes of the same names, the transitions among
 * them rewired to the new ids; a draw's shares and order are left to its new transitions. Answers the new ids. */
export async function pasteFragment(machine: string, f: Fragment, offset: [number, number]): Promise<string[]> {
	const g = graph();
	const renamed = new Map<string, string>();
	await history().attempt('Paste states', async (step) => {
		for (const [old, s] of Object.entries(f.states)) {
			const r = await g.op<{ id: string }>('machine state add', { machine, pos: [s.pos[0] + offset[0], s.pos[1] + offset[1]], values: s.values ?? {}, envelopes: s.envelopes ?? {}, exit_values: s.exit_values ?? {}, value_expressions: s.value_expressions ?? {} }, step);
			renamed.set(old, r.id);
			await g.op('machine state edit', { machine, name: r.id, interval: s.interval, interval_expression: s.interval_expression ?? '', mode: s.mode, noop: s.noop, expression: s.expression }, step);
		}
		for (const t of f.transitions) {
			await g.op('machine transition add', { machine, from: renamed.get(t.from), to: renamed.get(t.to), condition: t.condition ?? '', edge: t.edge, duration: t.duration, values: t.values ?? {}, internal: t.internal }, step);
		}
	}, 'Paste');
	return [...renamed.values()];
}
