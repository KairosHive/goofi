import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest';
import { ParamLive, type LiveSource } from './paramLive';
import { FakeSocket, stubSockets } from '$lib/test/socket';

beforeEach(stubSockets);
afterEach(() => vi.unstubAllGlobals());

const seen: [string, LiveSource][] = [];
const live = (): ParamLive => {
	seen.length = 0;
	return new ParamLive((node, l) => seen.push([node, l]));
};

describe('the live param plane', () => {
	it('opens one socket per node and hands each frame to the store', () => {
		const p = live();
		p.watch('n1');
		expect(FakeSocket.all.map((s) => s.url)).toEqual(['ws://here:8000/params/n1']);
		FakeSocket.all[0].deliver(
			JSON.stringify({ node: 'n1', values: { lfo: { frequency: 3 } }, errors: {} })
		);
		expect(seen).toEqual([['n1', { values: { lfo: { frequency: 3 } }, errors: {} }]]);
	});

	// Two inspectors can show one node — a second editor's pane, a Parameters panel — and the one
	// that closes first must not take the other's readout with it.
	it('shares one socket between holders, and closes it when the last one lets go', async () => {
		const p = live();
		const a = p.watch('n1');
		const b = p.watch('n1');
		expect(FakeSocket.all.length, 'one socket, two holders').toBe(1);
		a();
		expect(FakeSocket.all[0].closed, 'the other holder still wants it').toBe(false);
		b();
		await Promise.resolve();
		expect(FakeSocket.all[0].closed).toBe(true);
	});

	it('settles demand before closing and reconnects while readers remain', async () => {
		vi.useFakeTimers();
		try {
			const p = live();
			const a = p.watch('n1');
			a();
			const b = p.watch('n1');
			const c = p.watch('n1');
			await Promise.resolve();
			expect(FakeSocket.all).toHaveLength(1);
			expect(FakeSocket.all[0].closed).toBe(false);
			FakeSocket.all[0].drop();
			await vi.advanceTimersByTimeAsync(500);
			expect(FakeSocket.all).toHaveLength(2);
			FakeSocket.all[1].deliver(JSON.stringify({ node: 'n1', values: { lfo: { frequency: 4 } } }));
			expect(seen.at(-1)?.[1].values.lfo.frequency).toBe(4);
			b();
			b();
			await Promise.resolve();
			expect(FakeSocket.all[1].closed).toBe(false);
			FakeSocket.all[1].drop();
			c();
			await Promise.resolve();
			await vi.advanceTimersByTimeAsync(1000);
			expect(FakeSocket.all).toHaveLength(2);
			const d = p.watch('n1');
			expect(FakeSocket.all).toHaveLength(3);
			d();
			await Promise.resolve();
			expect(FakeSocket.all[2].closed).toBe(true);
		} finally {
			vi.useRealTimers();
		}
	});

	it('ignores a frame that names no node, rather than writing onto one', () => {
		const p = live();
		p.watch('n1');
		FakeSocket.all[0].deliver(JSON.stringify({ values: {}, errors: {} }));
		expect(seen).toEqual([]);
	});

	// A frame is BOTH maps or neither: an absent one reads as empty, never as "unchanged", or a
	// param whose error cleared would keep showing it.
	it('reads an absent map as empty', () => {
		const p = live();
		p.watch('n1');
		FakeSocket.all[0].deliver(JSON.stringify({ node: 'n1' }));
		expect(seen).toEqual([['n1', { values: {}, errors: {} }]]);
	});
});
