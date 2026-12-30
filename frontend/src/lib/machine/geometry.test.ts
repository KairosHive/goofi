import { describe, expect, it } from 'vitest';
import type { MachineView } from '#lib/crdt/graphDoc.ts';
import { course, laneOf, marked, LANE_GAP, type Box } from './geometry';

/** How far `p` lies from the line through `a` and `b`. */
function off(p: { x: number; y: number }, a: { x: number; y: number }, b: { x: number; y: number }): number {
	return Math.abs((b.x - a.x) * (a.y - p.y) - (a.x - p.x) * (b.y - a.y)) / Math.hypot(b.x - a.x, b.y - a.y);
}

describe('laneOf', () => {
	it('puts a playhead in flight on the line its transition is drawn on, either way', () => {
		const m: MachineView = { name: 'machine0', attributes: {}, states: {}, transitions: {}, playheads: {} };
		for (const s of ['A', 'B']) m.states[s] = { name: s.toLowerCase(), pos: [0, 0], interval: 1, mode: 'random', noop: 0, weights: {}, expression: '', order: [] };
		m.transitions.ab = { from: 'A', to: 'B', edge: 'rising', duration: 1, internal: false };
		m.transitions.ba = { from: 'B', to: 'A', edge: 'rising', duration: 1, internal: false };
		const box: Record<string, Box> = { A: { x: 0, y: 0, w: 100, h: 50 }, B: { x: 300, y: 120, w: 100, h: 50 } };
		/** The line an edge draws, as its two ends. */
		const line = (id: string) => {
			const t = m.transitions[id];
			const c = course(box[t.from], box[t.to], laneOf(m, id));
			return [c.at(0), c.at(1)] as const;
		};
		for (const [id, other] of [['ab', 'ba'], ['ba', 'ab']]) {
			const t = m.transitions[id];
			for (const p of [0.25, 0.5, 0.75]) {
				const dot = course(box[t.from], box[t.to], laneOf(m, id)).at(p);
				expect(off(dot, ...line(id)), `${id} at ${p}`).toBeLessThan(1e-9);
				expect(off(dot, ...line(other)), `${id} at ${p}, beside ${other}`).toBeCloseTo(LANE_GAP, 6);
			}
		}
	});
});

describe('marked', () => {
	it('ends on a course whose length is no number a screen holds', () => {
		const endless = { d: 'M 0 0', length: Infinity, at: () => ({ x: 0, y: 0, angle: 0 }) };
		expect(marked(endless).length).toBeLessThan(1e6);
	});
});
