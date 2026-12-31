/** The graph store as a replica: what it draws comes from the document and the manager's events. */
import { describe, it, expect, beforeEach } from 'vitest';
import { flushSync } from 'svelte';
import { SCOPE_TYPE, BOUNDARY_SLOT, boundaryType } from '#lib/api/vocab.ts';
import { ROOT_ID } from '#lib/editor/subpatchScene.ts';
import type { NodeTypeDecl } from '#lib/api/control.ts';
import { slotView, isSlotExpanded } from '#lib/viewers/inlineView.ts';
import { liveCatalogue, machineCatalogue } from '#lib/inspector/expr/catalogue.ts';
import { fragmentOf, stateOf } from '#lib/machine/model.ts';
import { FakeControl } from '#lib/test/fakeControl.ts';
import { seed, type DocSeed } from '#lib/test/docSeed.ts';
import { arrayType, boot, snapshot } from '#lib/test/store.ts';
import { floatParam, pulseParam } from '#lib/test/param.ts';
import { GraphStore } from './graph.svelte';
import { history } from './history.svelte';

/** The catalog (`library list`) the manager provides: the static descriptors by type. */
function catalog(): NodeTypeDecl[] {
	return [
		arrayType('signal:Oscillator', {
			doc: 'A generator',
			params: { common: { max_frequency: floatParam({ value: 30, default: 30, vmax: 1000 }) } }
		}),
		arrayType('signal:Buffer'),
		arrayType('Oscillator', {
			doc: 'A generator',
			params: { common: { frequency: floatParam({ value: 1, default: 1, vmax: 1000 }) }, count: { reset: pulseParam() } }
		}),
		arrayType('PSD')
	];
}

/** A node, as the projection writes it. `scope` names the sub-patch it belongs to; a top-level
 * record simply omits the key. */
const node = (type: string, name: string, scope?: string) => ({
	type,
	name,
	pos: [0, 0],
	...(scope ? { scope } : {})
});

interface Port {
	uid: string;
	type: string;
	name: string;
	pos?: [number, number];
	/** `[member uid, slot]` the port's inner wire names, or nothing when it is unwired. */
	inner?: [string, string];
}

/** A scope in the exact shape the projection writes it: a facade record, one record per port, and
 * one LINK per inner wire. Membership rides each member's own record, so seed those with
 * `node(type, name, uid)`. */
function scope(
	uid: string,
	o: { name: string; parent?: string; pos?: [number, number]; ports?: Port[] }
): { nodes: Record<string, unknown>; links: Record<string, unknown> } {
	const pos = o.pos ?? [0, 0];
	const nodes: Record<string, unknown> = {
		[uid]: node(SCOPE_TYPE, o.name, o.parent === ROOT_ID ? undefined : o.parent)
	};
	(nodes[uid] as Record<string, unknown>).pos = [pos[0], pos[1]];
	const links: Record<string, unknown> = {};
	for (const p of o.ports ?? []) {
		const pp = p.pos ?? [0, 0];
		nodes[p.uid] = { type: p.type, name: p.name, pos: [pp[0], pp[1]], scope: uid };
		if (!p.inner) continue;
		const [n, s] = p.inner;
		const l =
			boundaryType(p.type)!.dir === 'in'
				? { node_out: p.uid, slot_out: BOUNDARY_SLOT, node_in: n, slot_in: s }
				: { node_out: n, slot_out: s, node_in: p.uid, slot_in: BOUNDARY_SLOT };
		links[`${l.node_out}.${l.slot_out}>${l.node_in}.${l.slot_in}`] = l;
	}
	return { nodes, links };
}

/** Two nodes and a link, the way the manager sends them. `viewers` rides `n1` when the caller wants
 * the session to have view state to lose (the leaf is a JSON string, as the projection writes it). */
function hydrate(d: DocSeed, viewers?: Record<string, unknown>): DocSeed {
	return d.patch({
		nodes: {
			n1: {
				type: 'Oscillator',
				name: 'osc-n1',
				pos: [0, 0],
				...(viewers ? { viewers } : {})
			},
			n2: { type: 'Oscillator', name: 'osc-n2', pos: [0, 0] }
		},
		links: { 'n1.out>n2.in': { node_out: 'n1', slot_out: 'out', node_in: 'n2', slot_in: 'in' } }
	});
}

const snap = (instance_id: string) => snapshot({ instance_id });

/** The viewer blob as the projection writes it under the node. */
const blob = (v: Record<string, unknown>) => ({ viewers: v });

beforeEach(() => history().reset());

/** The header speaks about the connection only when one was established and then lost. A bare
 * `!connected` would alarm on every page load while the socket opens. */
describe('the connection alarm', () => {
	it('alarms once an ESTABLISHED connection is lost, and clears when it comes back', () => {
		const fc = new FakeControl({ connected: false });
		const g = new GraphStore(fc);
		fc.setConnected(true);
		expect(g.disconnected, 'the first connect is not an alarm').toBe(false);
		fc.setConnected(false);
		expect(g.disconnected, 'a socket that WAS there and is not is').toBe(true);
		fc.setConnected(true);
		expect(g.disconnected, 'and the reconnect clears it').toBe(false);
	});
});

describe('nodes built from the doc, with descriptors from the declaration of their type', () => {
	it('assembles a node from doc identity + the descriptors the doc declares for its type', () => {
		const { g, d } = boot(catalog());
		d.node('n1', 'signal:Oscillator', 'osc0', [10, 20]);

		const n = g.nodeById('n1');
		expect(n, 'node exists purely from the doc').toBeDefined();
		expect([n!.type, n!.name, n!.pos]).toEqual(['signal:Oscillator', 'osc0', [10, 20]]);
		// Descriptors come from the declaration by type.
		expect(n!.doc).toBe('A generator');
		expect(n!.output_slots).toEqual({ out: 'ARRAY' });
		expect(n!.params.common.max_frequency.type).toBe('num');
		// No doc value written → the declared default.
		expect(n!.params.common.max_frequency.value).toBe(30);

		// The palette row draws no node: without the document's declaration the descriptors are gone.
		d.remove('types', 'signal:Oscillator');
		expect(g.nodeTypes!.some((t) => t.type === 'signal:Oscillator'), 'the palette still lists it').toBe(true);
		expect([n!.params, n!.output_slots]).toEqual([{}, {}]);
	});

	it('state_update merges runtime bits without clobbering the doc-owned value', () => {
		const { fc, g, d } = boot(catalog());
		d.node('n1', 'signal:Oscillator', 'osc0', [0, 0]);
		d.patch({ nodes: { n1: { params: { common: { max_frequency: { value: 55 } } } } } });

		// A state_update carries options, never a value or a param error: params are doc-owned,
		// and an op's echo predates the re-evaluation of the source it moved.
		fc.emit({ event: 'state_update', payload: { node: 'n1', options: {}, refreshed_params: [] } });
		const n = g.nodeById('n1')!;
		expect(n.params.common.max_frequency.value).toBe(55); // doc value preserved
		expect(n.params.common.max_frequency.error, 'the echo is one evaluation behind').toBeNull();

		// The live plane is what carries a failure, and what clears it: both maps are WHOLE, so the
		// tick that omits the param is the one that says the expression is working again.
		fc.emit({
			event: 'param_values',
			payload: { nodes: { n1: { values: {}, errors: { common: { max_frequency: 'NameError' } } } } }
		});
		expect(g.nodeById('n1')!.params.common.max_frequency.error).toBe('NameError');
		fc.emit({ event: 'param_values', payload: { nodes: { n1: { values: {}, errors: {} } } } });
		expect(
			g.nodeById('n1')!.params.common.max_frequency.error,
			'a failure that cleared with no op behind it still reaches the replica'
		).toBeNull();
	});

	it('an expression param keeps its param_values live value across an unrelated doc rebuild', () => {
		const { fc, g, d } = boot(catalog());
		d.node('n1', 'signal:Oscillator', 'osc0', [0, 0]);
		// Committed leaf value 99 + an ENABLED expression binding: the displayed value should track
		// the LIVE evaluation, not this committed literal.
		d.patch({
			nodes: {
				n1: {
					params: {
						common: {
							max_frequency: { value: 99, mode: 'expression', expression: "nd('lfo')" }
						}
					}
				}
			}
		});

		// A param_values event delivers the live evaluated value (7) — never written to the doc.
		fc.emit({ event: 'param_values', payload: { nodes: { n1: { values: { common: { max_frequency: 7 } }, errors: {} } } } });
		expect(g.nodeById('n1')!.params.common.max_frequency.value).toBe(7);

		// An unrelated doc change must NOT revert the live value to the committed leaf (99).
		d.node('n2', 'signal:Oscillator', 'osc1', [1, 1]);
		expect(
			g.nodeById('n1')!.params.common.max_frequency.value,
			'live expression value preserved across the doc rebuild'
		).toBe(7);

		// The map is the node's WHOLE live state: one that no longer names the param withdraws its
		// value, and the committed literal shows again — a re-pointed reference leaves exactly this.
		fc.emit({ event: 'param_values', payload: { nodes: { n1: { values: {}, errors: {} } } } });
		expect(g.nodeById('n1')!.params.common.max_frequency.value, 'withdrawn').toBe(99);
	});

	it('seeds stage from the doc and follows node_stage, the error with it', () => {
		const { fc, g, d } = boot(catalog());
		d.node('n1', 'PSD', 'psd0', [0, 0]);
		// The node's identity is doc-owned; its lifecycle stage is event-sourced. A node the client
		// has only just learned of has reported nothing yet, and `creating` is exactly what that
		// means — the add answers before the node's thread has said anything.
		expect(g.nodeById('n1')).toBeDefined();
		expect(g.nodeById('n1')?.stage).toBe('creating');

		// a setup() failure rides the stage plane
		fc.emit({
			event: 'node_stage',
			payload: { node: 'n1', stage: 'setup', error: 'RuntimeError: setup boom' }
		});
		expect(g.nodeById('n1')?.stage).toBe('setup');
		expect(g.nodeById('n1')?.error).toContain('setup boom');

		// a healthy respawn's stage push carries error=null -> the chip clears
		fc.emit({ event: 'node_stage', payload: { node: 'n1', stage: 'ready', error: null } });
		expect(g.nodeById('n1')?.stage).toBe('ready');
		expect(g.nodeById('n1')?.error).toBe(null);

		// node_stage error is terminal and carries the traceback
		fc.emit({
			event: 'node_stage',
			payload: { node: 'n1', stage: 'error', error: 'ModuleNotFoundError: torch' }
		});
		expect(g.nodeById('n1')?.stage).toBe('error');
		expect(g.nodeById('n1')?.error).toContain('ModuleNotFoundError');

		// a node that fails run after run says so, and the run that succeeds takes it back
		fc.emit({ event: 'node_stage', payload: { node: 'n1', stage: 'ready', error: 'boom', warning: 'limited' } });
		expect(g.nodeById('n1')?.warning).toBe('limited');
		fc.emit({ event: 'node_stage', payload: { node: 'n1', stage: 'ready', error: null, warning: null } });
		expect(g.nodeById('n1')?.warning).toBeNull();
	});
});

describe('scopes built from the doc', () => {
	it('assembles a scope from the doc forest, as one node record among the rest', () => {
		const { g, d } = boot(catalog());
		const sp = scope('i1', {
			name: 'subpatch0',
			pos: [5, 6],
			ports: [
				{ uid: 'p0', type: 'OutArray', name: 'wave', inner: ['m1', 'out'] },
				{ uid: 'p1', type: 'InArray', name: 'feed' } // authored, not yet wired inside
			]
		});
		d.patch({
			nodes: {
				n0: node('signal:Oscillator', 'osc0'), // top-level node
				m1: node('signal:Buffer', 'buffer0', 'i1'), // member of i1
				...sp.nodes
			},
			links: sp.links
		});

		// Membership rides the record, so ROOT is simply the scope a top-level record names.
		const members = (scope: string) => g.nodes.filter((n) => n.scope === scope).map((n) => n.uid);
		expect.soft(members(ROOT_ID)).toEqual(['n0', 'i1']);
		// A port is a member like any other node — it is what the canvas draws inside the scope.
		expect.soft(members('i1')).toEqual(['m1', 'p0', 'p1']);

		// The facade is one node in the ONE list, with the position and name the doc gave it.
		const i1 = g.nodeById('i1')!;
		expect(i1.name).toBe('subpatch0');
		expect(i1.pos).toEqual([5, 6]);
		expect(i1.subpatch).toEqual({ memberCount: 3 });

		// It exposes ONE slot per port, by direction. The inner wire is a separate question:
		// authoring `p1` is what gives the parent's facade its input.
		expect.soft(i1.output_slots).toEqual({ p0: 'ARRAY' });
		expect.soft(i1.input_slots).toEqual({ p1: 'ARRAY' });
		expect.soft(i1.slot_labels).toEqual({ p0: 'wave', p1: 'feed' });
	});

	it('a scope removed from the doc vanishes and its member returns to ROOT', () => {
		const { g, d } = boot(catalog());
		d.patch({
			nodes: { m1: node('signal:Buffer', 'buffer0', 'i1'), ...scope('i1', { name: 'sp0' }).nodes }
		});
		expect(g.nodeById('i1')?.subpatch).toBeDefined();
		expect(g.nodeById('m1')!.scope).toBe('i1');

		// Expand: the facade leaves the document and its member loses the `scope` naming it — the
		// exact delta the manager sends, both halves in one patch.
		d.patch({ nodes: { i1: null, m1: { scope: null } } });
		expect(g.nodeById('i1'), 'scope dropped when removed from the doc').toBeNull();
		expect(g.nodeById('m1')!.scope).toBe(ROOT_ID);
	});

	it('a member scope patch refreshes its facade', () => {
		const { g, d } = boot(catalog());
		d.instance('sub', 'sub');
		d.port('inA', 'InArray', 'a', 'sub');
		const facade = g.nodeById('sub')!;
		expect(Object.keys(facade.input_slots)).toEqual(['inA']);
		expect(facade.subpatch?.memberCount).toBe(1);

		// Only the port's record moves, but the facade's face is drawn from it.
		d.patch({ nodes: { inA: { name: 'b' } } });
		expect(g.nodeById('sub')).toBe(facade);
		expect(facade.slot_labels?.inA).toBe('b');
		d.node('uidB', 'Oscillator', 'osc1', [0, 0], { scope: 'sub' });
		expect(facade.subpatch?.memberCount).toBe(2);
	});
});

describe('the expression catalogue — what nd() and sm() can name', () => {
	it('offers a sub-patch by name and its ports by name, beside the leaves', () => {
		const { g, d } = boot(catalog());
		const sp = scope('i2', {
			name: 'subpatch0',
			ports: [
				{ uid: 'p2', type: 'OutArray', name: 'wave', inner: ['m2', 'out'] },
				{ uid: 'p3', type: 'InArray', name: 'feed' }
			]
		});
		d.patch({
			nodes: { n1: node('signal:Oscillator', 'osc0'), m2: node('signal:Buffer', 'buffer0', 'i2'), ...sp.nodes },
			links: sp.links
		});

		const names = liveCatalogue(g).nodes.map((n) => n.name);
		// A facade and a port are things `nd()` resolves, so a completion that cannot offer them
		// hides half the patch from the one surface that exists to say what is nameable.
		expect(names).toContain('subpatch0');
		expect(names).toContain('wave');
		expect(names).toContain('osc0');

		// A facade's slots are keyed by port uid and ADDRESSED by the port's name, so the name is
		// what is offered — a uid would complete to an expression the resolver refuses.
		const facade = liveCatalogue(g).nodes.find((n) => n.name === 'subpatch0');
		expect(facade?.slots.map((s) => s.name)).toEqual(['wave']);
	});

	it('offers names to sm() and me, finds a state by its name, and copies values by attribute name', () => {
		const { g, d } = boot();
		const state = { pos: [0, 0], interval: 1, mode: 'random', noop: 0, weights: {}, expression: '' };
		d.patch({
			machines: {
				'm-1': {
					name: 'sweep',
					attributes: { 'a-1': { name: 'gain', default: 0.5, kind: { type: 'num', vmin: 0, vmax: 1, int: false, face: 'plain' }, curve: 'linear' } },
					states: { 's-1': { ...state, name: 'rest', values: { 'a-1': 0.2 }, envelopes: { 'a-1': [0, 0.1, 1, 0.3] }, exit_values: { 'a-1': 0.9 }, value_expressions: { 'a-1': 'me.gain / 2' } }, 's-2': { ...state, name: 'peak' } },
					transitions: { t1: { from: 's-1', to: 's-2', duration: 0, values: { 'a-1': 0.7 } } },
					playheads: { 'p-1': { name: 'walker', color: '', start: 's-1' } }
				}
			},
			variable_groups: { sweep: { lock: { config: true, value: true }, owner: { machine: 'm-1' } } }
		});
		const m = g.machines['m-1'];
		expect(m.name).toBe('sweep');

		const own = machineCatalogue('m-1', g);
		expect([own.states, own.playheads]).toEqual([['rest', 'peak'], ['walker']]);
		expect(own.fields).toContain('gain');
		expect(own.fields).not.toContain('a-1');
		const [sweep] = liveCatalogue(g).machines;
		expect(sweep.name).toBe('sweep');
		expect(sweep.entries).toEqual(['walker_state', 'walker_progress', 'walker_gain']);

		// Before its `state` variable has a frame, a playhead is in the state it starts in.
		expect(stateOf(m, 'p-1')).toBe('s-1');

		// A copy leaves the machine, where an attribute id means nothing: it carries names.
		const copy = fragmentOf(m, ['s-1', 's-2']);
		expect(copy.states['s-1'].values).toEqual({ gain: 0.2 });
		expect(copy.states['s-1'].envelopes).toEqual({ gain: [0, 0.1, 1, 0.3] });
		expect(copy.states['s-1'].exit_values).toEqual({ gain: 0.9 });
		expect(copy.states['s-1'].value_expressions).toEqual({ gain: 'me.gain / 2' });
		expect(copy.transitions).toEqual([{ from: 's-1', to: 's-2', duration: 0, values: { gain: 0.7 } }]);
	});
});

/** A fresh session is a generation boundary: the old projections fall even when the new graph
 * is empty, so the fixture delivers an EMPTY document. */
describe('a new backend session, a reconnect and a load', () => {
	it('clears every document-derived projection, even when the fresh doc changes no type', () => {
		const { fc, g, d } = boot(catalog(), { instance_id: 'sess1' });
		hydrate(d, { out: { collapsed: true, kind: 'image' } });
		expect(g.nodes.length, 'precondition: the old session is on screen').toBe(2);
		expect(g.links.length).toBe(1);
		// Collapsed, not expanded: `isSlotExpanded` answers true for a slot with no stored flag, so a
		// `true` fixture could not tell "cleared" from "still set".
		expect(isSlotExpanded(g.nodeById('n1'), 'out')).toBe(false);
		expect(slotView(g.nodeById('n1'), 'out').kind).toBe('image');

		// A NEW backend session. The store resets the replica, and the fresh session's `doc_state`
		// carries an empty document — which is the case a reset has to survive, because nothing in
		// the arriving document mentions the old session's uids at all.
		fc.emit({ event: 'hello', payload: snap('sess2') });
		const fresh = seed(fc);

		expect(g.nodes, 'nodes').toEqual([]);
		expect(g.links, 'links').toEqual([]);
		expect(g.variables, 'variables').toEqual([]);
		expect(g.sessionEpoch, 'the startup hook fired once per server session').toBe(2);
		expect(g.nodeById('n1'), 'and no node record survives to carry its view state').toBeNull();

		// The new session mints `n1` again, and what it draws is the fresh document's alone: no kind,
		// and a slot that starts open.
		hydrate(fresh);
		expect(slotView(g.nodeById('n1'), 'out').kind, 'per-uid inline view state').toBeUndefined();
		expect(isSlotExpanded(g.nodeById('n1'), 'out'), 'per-uid slot expansion is at its default').toBe(
			true
		);
	});

	it('leaves a same-session reconnect alone', () => {
		// The other half: a transient drop re-delivers `hello` with the SAME instance_id, and the
		// replica is still valid. Clearing there would blank the canvas on every reconnect.
		const { fc, g, d } = boot(catalog(), { instance_id: 'sess1' });
		hydrate(d);

		fc.emit({ event: 'hello', payload: snap('sess1') });

		expect(g.nodes.length, 'the graph survives a reconnect to the same backend').toBe(2);
		expect(g.links.length).toBe(1);
		expect(g.sessionEpoch, 'a reconnect is not a start').toBe(1);
	});

	it('a load is settled only once the replica reaches the version the snapshot names', () => {
		// The snapshot-first order: a fit armed on the epoch would frame the OUTGOING nodes.
		const { fc, g, d } = boot(undefined, { node_types: catalog() });
		d.node('n1', 'signal:Oscillator', 'osc0', [0, 0]);
		expect(g.loadSettled).toBe(true);

		fc.emit({ event: 'graph_replaced', payload: snapshot({ doc_version: d.version + 1 }) });
		expect(g.loadSettled, 'the epoch moved, the document has not').toBe(false);
		d.node('n2', 'signal:Oscillator', 'osc1', [10, 10]);
		expect(g.loadSettled).toBe(true);
	});

	it('an in-session load onto a re-used uid draws the loaded patch, not the outgoing one', () => {
		const { fc, g, d } = boot([...catalog(), { ...catalog()[0], type: 'signal:Buffer' }], {});
		d.node('n1', 'signal:Oscillator', 'osc0', [0, 0], blob({ out: { collapsed: true, kind: 'image' } }));
		expect(isSlotExpanded(g.nodeById('n1'), 'out')).toBe(false);

		// A patch is loaded INTO the running session: same backend (so no generation reset), and it
		// restores the uids it was saved with — so `n1` is a SURVIVOR carrying a different node.
		fc.emit({ event: 'graph_replaced', payload: snapshot() });
		d.push({ nodes: { n1: { type: 'signal:Buffer', name: 'buf0', pos: [0, 0] } }, links: {}, instances: {}, variables: {}, arrangement: {} });

		expect(g.nodeById('n1')!.type, 'precondition: the uid now carries the loaded node').toBe('signal:Buffer');
		expect(isSlotExpanded(g.nodeById('n1'), 'out'), 'the outgoing collapse did not stick').toBe(true);
		expect(slotView(g.nodeById('n1'), 'out').kind, 'nor the outgoing kind').toBeUndefined();
	});

	it('graph_replaced (in-session load) drops pre-load undo steps', async () => {
		// Establish the session, then record a pre-load graph step.
		const { fc, g } = boot(undefined, {});
		await g.removeNode('x');
		expect(history().canUndo).toBe(true);

		// A load replaces the graph in the SAME backend session — the manager cleared its command
		// history (`load`/`new` → History::clear), so the client's stale entries would pop
		// mismatched. graph_replaced must reset the client history too.
		fc.emit({ event: 'graph_replaced', payload: snapshot() });
		expect(history().canUndo).toBe(false);
	});
});

describe('copy / paste / duplicate — the store carries the manager’s fragment', () => {
	it('duplicates INSIDE the scope the selection came from', async () => {
		// A fragment names a scope only when that scope is IN it, so a member copied on its own
		// names none — and a duplicate that does not say where it goes lands at the top level,
		// outside the sub-patch the user was working in.
		const { fc, g } = boot();
		fc.setCallResult('nodes copy', { doc: { nodes: { m1: { pos: [0, 0] } }, links: {} } });
		fc.setCallResult('nodes paste', { rename: { m1: 'newM' } });

		await g.cloneNodes(['m1'], [40, 40], 'i1');
		const paste = fc.recordedCalls().find((c) => c.op === 'nodes paste');
		expect(paste?.payload.inst_id, 'the copy stays where the original is').toBe('i1');
	});

	it('records ONE undoable step for a paste, so the two stacks stay in step', async () => {
		// The client keeps one entry per mutating RPC. A paste that mutates the manager and records
		// nothing leaves the manager's stack one deeper, and the next undo flips the wrong entry —
		// the user's last real edit stays and the paste disappears instead.
		const { fc, g } = boot();
		fc.setCallResult('nodes paste', { rename: { a: 'newA' } });

		await g.pasteNodes({ nodes: { a: { pos: [0, 0] } } });
		expect(fc.undoStack).toHaveLength(1);
		expect(history().canUndo).toBe(true);
	});
});

describe('params — the refresh spinner and fine-grained doc reactivity', () => {
	it('marks the param refreshing on refreshParam, then clears it when the node reports done', async () => {
		const { fc, g } = boot();

		expect(g.isRefreshing('uidA', 'audio', 'device')).toBe(false);

		await g.refreshParam('uidA', 'audio', 'device');
		// The RPC only *dispatches* the ctrl message; the node re-scans asynchronously
		// (LSL resolve is ~4s), so the entry stays disabled after the RPC resolves.
		expect(g.isRefreshing('uidA', 'audio', 'device')).toBe(true);

		// The node's post-refresh state push names the completed param → spinner clears.
		fc.emit({
			event: 'state_update',
			payload: {
				node: 'uidA',
				options: {},
				refreshed_params: [['audio', 'device']]
			}
		});
		expect(g.isRefreshing('uidA', 'audio', 'device')).toBe(false);
	});

	it('a patch wakes the readers of the leaves it names, and nobody else', () => {
		const { g, d } = boot(catalog());
		d.node('uidA', 'Oscillator', 'osc0', [0, 0], {
			params: { common: { frequency: { value: 1 } }, count: { reset: {} } },
			viewers: '{"out":{"collapsed":false}}'
		});
		const node = g.nodeById('uidA')!;
		let list = 0;
		let names = 0;
		let frequency = 0;
		let reset = 0;
		const stop = $effect.root(() => {
			$effect(() => {
				void g.nodes.length;
				list++;
			});
			$effect(() => {
				void node.name;
				names++;
			});
			$effect(() => {
				void node.params.common.frequency.value;
				frequency++;
			});
			$effect(() => {
				void node.params.count.reset.value;
				reset++;
			});
		});
		flushSync();
		expect([list, names, frequency, reset]).toEqual([1, 1, 1, 1]);

		d.variable('patch.gain', { value: 1 });
		d.patch({ variable_groups: { patch: { lock: { config: true, value: false } } } });
		flushSync();
		expect(g.variables.map((v) => v.name)).toContain('patch.gain');
		expect(g.variableGroups.patch, 'a group lock rides its own root').toEqual({ config: true, value: false });
		expect([list, names, frequency, reset], 'nothing a node reader read moved').toEqual([1, 1, 1, 1]);

		// A leaf write on the node wakes that leaf's reader and nothing beside it.
		d.patch({ nodes: { uidA: { params: { common: { frequency: { value: 7 } } } } } });
		flushSync();
		expect(node.params.common.frequency.value).toBe(7);
		expect([list, names, frequency, reset]).toEqual([1, 1, 2, 1]);
		d.patch({ nodes: { uidA: { name: 'osc1' } } });
		flushSync();
		expect(node.name).toBe('osc1');
		expect([list, names, frequency, reset]).toEqual([1, 2, 2, 1]);
		d.patch({ nodes: { uidA: { pos: [20, 30], scope: 'sub' } } });
		flushSync();
		expect([node.pos, node.scope]).toEqual([[20, 30], 'sub']);
		expect([list, names, frequency, reset], 'position and scope leave name and param readers asleep').toEqual([1, 2, 2, 1]);
		d.node('uidB', 'Oscillator', 'osc2');
		flushSync();
		expect([list, names, frequency, reset], 'membership wakes the list alone').toEqual([2, 2, 2, 1]);
		expect(g.nodeById('uidA'), 'one object per uid, for as long as the document holds it').toBe(node);
		stop();
	});
});
