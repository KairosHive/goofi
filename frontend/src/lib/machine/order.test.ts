import { describe, expect, it } from 'vitest';
import type { MachineView } from '#lib/crdt/graphDoc.ts';
import { outgoing } from './model';
import { columnOrder, duration, joined, widths } from './order';
import { scaled, seconds } from './span';

/** A machine of `states`, wired by `edges` written `A>B`. */
function machine(states: string[], edges: string[], start?: string): MachineView {
	const m: MachineView = { name: 'machine0', attributes: {}, states: {}, transitions: {}, playheads: {} };
	for (const s of states) m.states[s] = { name: s.toLowerCase(), pos: [0, 0], interval: 1, mode: 'random', noop: 0, weights: {}, expression: '', order: [] };
	edges.forEach((e, i) => {
		const [from, to] = e.split('>');
		m.transitions[`t${i + 1}`] = { from, to, edge: 'rising', duration: 0, internal: false };
	});
	if (start) m.playheads.p = { name: 'playhead0', color: '', start };
	return m;
}

describe('columnOrder', () => {
	it('leads with the largest loop, from the playhead start', () => {
		const m = machine(['A', 'B', 'C', 'D'], ['A>B', 'B>C', 'C>A', 'C>D', 'D>C'], 'B');
		expect(columnOrder(m)).toEqual(['B', 'C', 'D', 'A']);
	});
	it('opens a smaller loop at the state it shares', () => {
		const m = machine(['A', 'B', 'C', 'D', 'E'], ['A>B', 'B>C', 'C>D', 'D>A', 'B>E', 'E>B'], 'A');
		expect(columnOrder(m)).toEqual(['A', 'B', 'E', 'C', 'D']);
	});
	it('hangs a chain after the state that leads to it, and a loop reached by a door after its door', () => {
		const m = machine(['A', 'B', 'X', 'Y', 'P', 'Q'], ['A>B', 'B>A', 'B>X', 'X>Y', 'A>P', 'P>Q', 'Q>P'], 'A');
		expect(columnOrder(m)).toEqual(['A', 'P', 'Q', 'B', 'X', 'Y']);
	});
	it('keeps the document order where nothing is wired, and skips a self loop', () => {
		expect(columnOrder(machine(['C', 'A', 'B'], ['A>A']))).toEqual(['C', 'A', 'B']);
		expect(columnOrder(machine([], []))).toEqual([]);
	});
	it('joins neighbours either way, and through a * transition', () => {
		const m = machine(['A', 'B', 'C'], ['A>B', '*>C']);
		expect(joined(m, 'A', 'B')).toBe(true);
		expect(joined(m, 'B', 'A')).toBe(true);
		expect(joined(m, 'B', 'C')).toBe(true);
		expect(joined(m, 'C', 'A')).toBe(true);
		expect(joined(machine(['A', 'B'], []), 'A', 'B')).toBe(false);
	});
});

describe('outgoing', () => {
	it('counts the transitions out in the order of the state, then the rest as made', () => {
		const m = machine(['A', 'B', 'C'], ['A>B', 'A>C', '*>A', 'B>A']);
		expect(outgoing(m, 'A')).toEqual(['t1', 't2', 't3']);
		// One that does not leave the state, or is gone, has no place.
		m.states.A.order = ['t3', 't9', 't4', 't1'];
		expect(outgoing(m, 'A')).toEqual(['t3', 't1', 't2']);
	});
});

describe('a span', () => {
	it('is one count or the two bounds of a range', () => {
		expect([seconds(1), seconds({ min: 0.5, max: 2 }), seconds({ min: 1, max: 1 })]).toEqual(['1s', '0.5–2s', '1s']);
		expect(scaled({ min: 1, max: 3 }, 1.5)).toEqual({ min: 1.5, max: 4.5 });
		const m = machine(['A'], []);
		m.states.A.interval = { min: 1, max: 3 };
		expect(duration(m, 'A')).toBe(2);
	});
});

describe('widths', () => {
	it('shares the width by duration, floors the short, and splits evenly where nothing lasts', () => {
		expect(widths([1, 3], 400, 50)).toEqual([100, 300]);
		expect(widths([0.1, 10], 400, 50)).toEqual([50, 350]);
		expect(widths([0, 0, 0], 300, 50)).toEqual([100, 100, 100]);
		expect(widths([1, 1, 1], 60, 50)).toEqual([50, 50, 50]);
		expect(widths([], 100, 50)).toEqual([]);
	});
});
