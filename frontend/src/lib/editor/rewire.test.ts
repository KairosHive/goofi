import { describe, expect, it } from 'vitest';
import type { NodeTypeInfo } from '#lib/api/control.ts';
import {
	KINDS_DIFFER,
	ONE_CABLE,
	cableOps,
	converter,
	converts,
	defaultInput,
	defaultOutput,
	insertEdits,
	moveEdits,
	redirectEdits,
	replaceEdits,
	slotChoices,
	swapEdits,
	type Cable,
	type End
} from './rewire';

const type = (name: string, input: string, output: string): NodeTypeInfo =>
	({ type: name, available: true, input_slots: { input }, output_slots: { out: output } }) as unknown as NodeTypeInfo;
const TYPES = [type('graphics:SignalIn', 'ARRAY', 'TEXTURE'), type('signal:GraphicsIn', 'TEXTURE', 'ARRAY')];

const end = (node: string, slot: string, dtype = 'ARRAY'): End => ({ node, slot, dtype });
const cable = (from: End, to: End): Cable => ({ from, to });
const wire = (l: { node_out: string; slot_out: string; node_in: string; slot_in: string }): string => `${l.node_out}.${l.slot_out}>${l.node_in}.${l.slot_in}`;
const text = (edits: ReturnType<typeof swapEdits>): string[] | string | null =>
	Array.isArray(edits)
		? edits.map((e) => {
				const to = e.op === 'move' ? ` to ${wire(e.to)}` : '';
				const at = e.op === 'add' && e.at !== undefined ? ` at ${e.at}` : '';
				return `${e.op} ${wire(e.link)}${to}${at}${e.op !== 'remove' && e.via ? ` via ${e.via.type}` : ''}`;
			})
		: edits;

describe('converter', () => {
	it('names the seam node of the target plane, and nothing for a kind with no plane', () => {
		expect(converter(TYPES, 'ARRAY', 'TEXTURE')).toEqual({ type: 'graphics:SignalIn', input: 'input', output: 'out' });
		expect(converter(TYPES, 'ARRAY', 'AUDIO')).toBeNull(); // not in this library
		expect(converter(TYPES, 'STRING', 'ARRAY')).toBeNull();
	});
});

describe('a node put into a cable', () => {
	const ab = cable(end('a', 'out'), end('b', 'in'));
	it('moves the cable onto its output, so the wire keeps its place, and wires its input', () => {
		expect(text(insertEdits(TYPES, ab, end('x', 'in'), end('x', 'out')))).toEqual(['move a.out>b.in to x.out>b.in', 'add a.out>x.in']);
	});
	it('places a converter on the side whose kind differs', () => {
		const edits = insertEdits(TYPES, ab, end('x', 'in'), end('x', 'out', 'TEXTURE'));
		expect(text(edits)).toEqual(['move a.out>b.in to x.out>b.in via signal:GraphicsIn', 'add a.out>x.in']);
		expect(converts(edits!)).toBe(true);
	});
	it('is refused when no converter carries the kind', () => {
		expect(insertEdits(TYPES, ab, end('x', 'in', 'STRING'), end('x', 'out'))).toBeNull();
	});
	it('defaults to the first free input and the first output', () => {
		const node = { uid: 'x', input_slots: { p: 'ARRAY', q: 'ARRAY', r: 'ARRAY' }, output_slots: { u: 'STRING', v: 'ARRAY' }, input_multi: [] };
		const held = [cable(end('c', 'out'), end('x', 'p'))];
		const inputs = slotChoices(TYPES, node, 'input', ab.from, held);
		expect(inputs.map((c) => c.free)).toEqual([false, true, true]);
		expect(defaultInput(inputs)?.slot).toBe('q');
		expect(defaultInput(inputs.slice(0, 1))?.slot).toBe('p'); // none free: the first, replaced
		expect(defaultOutput(slotChoices(TYPES, node, 'output', ab.to, held))?.slot).toBe('v'); // STRING cannot reach
	});
});

describe('a cable dragged onto a cable', () => {
	const ab = cable(end('a', 'out'), end('b', 'in'));
	it('keeps the far end of the cable it replaces', () => {
		expect(text(replaceEdits(TYPES, ab, end('c', 'out'), 'source'))).toEqual(['move a.out>b.in to c.out>b.in']);
		expect(text(replaceEdits(TYPES, ab, end('d', 'in'), 'target'))).toEqual(['move a.out>b.in to a.out>d.in']);
	});
	it('converts a kind that differs', () => {
		expect(text(replaceEdits(TYPES, ab, end('c', 'out', 'TEXTURE'), 'source'))).toEqual(['move a.out>b.in to c.out>b.in via signal:GraphicsIn']);
	});
});

describe('swap and unplug', () => {
	const cables = [cable(end('a', 'o'), end('x', 'p')), cable(end('x', 'u'), end('b', 'i')), cable(end('x', 'u'), end('c', 'i'))];
	it('swaps a held input with an empty one', () => {
		expect(text(swapEdits(cables, 'target', end('x', 'p'), end('x', 'q')))).toEqual(['remove a.o>x.p', 'add a.o>x.q']);
	});
	it('swaps every cable of two outputs', () => {
		const both = [...cables, cable(end('x', 'v'), end('d', 'i'))];
		expect(text(swapEdits(both, 'source', end('x', 'u'), end('x', 'v')))).toEqual([
			'remove x.u>b.i',
			'remove x.u>c.i',
			'remove x.v>d.i',
			'add x.v>b.i',
			'add x.v>c.i',
			'add x.u>d.i'
		]);
	});
	it('puts a swapped output back at its place in a multi input', () => {
		const list = { ...end('m', 'in'), multi: true };
		const into = [cable(end('a', 'o'), list), cable(end('x', 'u'), list), cable(end('b', 'o'), list)];
		expect(text(swapEdits(into, 'source', end('x', 'u'), end('x', 'v')))).toEqual(['remove x.u>m.in', 'add x.v>m.in at 1']);
	});
	it('refuses a swap between kinds, and has nothing to do for two empty slots', () => {
		expect(swapEdits(cables, 'target', end('x', 'p'), end('x', 'q', 'STRING'))).toBe(KINDS_DIFFER);
		expect(swapEdits(cables, 'target', end('x', 'q'), end('x', 'r'))).toBeNull();
	});
	it('moves every cable of an unplugged output to the slot it is put on', () => {
		expect(text(moveEdits(cables.slice(1), 'source', end('y', 'o')))).toEqual(['move x.u>b.i to y.o>b.i', 'move x.u>c.i to y.o>c.i']);
	});
	it('puts an unplugged cable in place of the cable it is dropped on', () => {
		expect(text(redirectEdits(TYPES, cables.slice(0, 1), 'target', cables[1]))).toEqual(['remove x.u>b.i', 'move a.o>x.p to a.o>b.i']);
	});
	it('refuses several cables onto an input that takes one, and lets a multi input take them', () => {
		const list = { ...end('m', 'in'), multi: true };
		const held = [cable(end('a', 'o'), list), cable(end('b', 'o'), list)];
		expect(moveEdits(held, 'target', end('y', 'in'))).toBe(ONE_CABLE);
		expect(swapEdits(held, 'target', list, end('m', 'one'))).toBe(ONE_CABLE);
		expect(redirectEdits(TYPES, held, 'target', cables[1])).toBeNull();
		expect(text(moveEdits(held, 'target', { ...end('y', 'in'), multi: true }))).toEqual(['move a.o>m.in to a.o>y.in', 'move b.o>m.in to b.o>y.in']);
	});
});

describe('a plan as the calls of one command', () => {
	it('spells each edit in the op vocabulary, and asks for a converter where the plan has one', () => {
		const ab = cable(end('a', 'out'), end('b', 'in'));
		const edits = insertEdits(TYPES, ab, end('x', 'in'), end('x', 'out', 'TEXTURE'))!;
		expect(cableOps(edits, () => [24, 48])).toEqual([
			{ op: 'link move', payload: { from: 'a/out', to: 'b/in', new_from: 'x/out', new_to: 'b/in', convert: true, pos: [24, 48] } },
			{ op: 'link add', payload: { from: 'a/out', to: 'x/in', at: undefined } }
		]);
		expect(cableOps([{ op: 'remove', link: { node_out: 'a', slot_out: 'out', node_in: 'b', slot_in: 'in' } }])).toEqual([{ op: 'link remove', payload: { from: 'a/out', to: 'b/in' } }]);
	});
});
