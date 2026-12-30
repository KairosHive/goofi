import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { DataFrame } from '#lib/codec/decode.ts';

/** Minimal Worker stand-in: records postMessage, emits inbound. */
class MockWorker {
	static instances: MockWorker[] = [];
	posted: unknown[] = [];
	private listeners: ((e: MessageEvent) => void)[] = [];
	constructor() {
		MockWorker.instances.push(this);
	}
	postMessage(m: unknown): void {
		this.posted.push(m);
	}
	addEventListener(_type: string, cb: (e: MessageEvent) => void): void {
		this.listeners.push(cb);
	}
	emit(data: unknown): void {
		for (const cb of this.listeners) cb({ data } as MessageEvent);
	}
	terminate(): void {}
}

let bindViewer: typeof import('./frames').bindViewer;
let latestHead: typeof import('./frames').latestHead;

/** Let the reconcile microtask run. */
const settle = (): Promise<void> => Promise.resolve();

let seq = 0;
/** Bind a viewer that constrains nothing, with a token of its own. */
const bind = (
	node: string,
	slot: string,
	cb: (f: DataFrame) => void = () => {}
): (() => void) => bindViewer(node, slot, `v${++seq}`, null, cb);

const line = (max: number) => ({
	dtype: 'array' as const,
	ndim: [['le', 3]] as [import('#lib/viewers/module.ts').DimCmp, number][],
	reduce: [{ dim: -1, max }]
});

const opsOf = (w: MockWorker, op: string): unknown[] =>
	w.posted.filter((m) => (m as { op: string }).op === op);

beforeEach(async () => {
	vi.resetModules();
	vi.useFakeTimers();
	MockWorker.instances = [];
	vi.stubGlobal('Worker', MockWorker as unknown as typeof Worker);
	seq = 0;
	({ bindViewer, latestHead } = await import('./frames'));
});

afterEach(() => {
	vi.useRealTimers();
	vi.unstubAllGlobals();
});

describe('one paint loop', () => {
	it('delivers every stream of a batch at once, and takes the paint count from the worker', async () => {
		// The worker's flush is the page's one paint loop: a batch is one of its flushes. Nothing
		// here paints on its own, so the HUD's "fps" is the worker's count and never a sum of two.
		const { paints } = await import('./frames');
		const delivered = vi.spyOn(paints, 'add');
		const gotA: DataFrame[] = [];
		const gotB: DataFrame[] = [];
		const offA = bind('osc-a', 'out', (f) => gotA.push(f));
		const offB = bind('osc-b', 'out', (f) => gotB.push(f));
		await settle(); // the reconcile opens the streams
		const w = MockWorker.instances[0];
		w.emit({
			batch: [
				{ node: 'osc-a', slot: 'out', frame: { shape: [1] } as unknown as DataFrame },
				{ node: 'osc-b', slot: 'out', frame: { shape: [2] } as unknown as DataFrame }
			]
		});
		expect(gotA.length, 'stream A delivered in the batch').toBe(1);
		expect(gotB.length, 'stream B delivered in the same batch').toBe(1);
		expect(delivered, 'a batch is not counted here').not.toHaveBeenCalled();
		w.emit({ stats: { paints: 2, streams: [] } });
		expect(delivered).toHaveBeenCalledWith(2);
		offA();
		offB();
	});
});

describe('the display rate', () => {
	it('is counted over frames the page painted, and starts over across a stretch it painted none', async () => {
		// The rate is measured once and declared to every stream, and the manager serves no faster.
		// A tab hidden a moment after it opened runs no animation frame until it is back: that gap,
		// counted into the half second, declared a rate of nothing for the rest of the session.
		let queued: ((t: number) => void)[] = [];
		vi.stubGlobal('requestAnimationFrame', (f: (t: number) => void) => queued.push(f));
		const paint = (t: number): void => {
			const due = queued;
			queued = [];
			for (const f of due) f(t);
		};
		bind('osc', 'out');
		await settle();
		const declared = (): number[] => opsOf(MockWorker.instances[0], 'rate').map((m) => (m as { fps: number }).fps);
		for (let t = 0; t <= 100; t += 1000 / 60) paint(1000 + t);
		paint(31_100);
		expect(declared(), 'the hidden stretch is not a measurement').toEqual([]);
		for (let t = 1000 / 60; t <= 520; t += 1000 / 60) paint(31_100 + t);
		expect(declared(), 'the frames after it are').toEqual([60]);
	});
});

describe('a joining viewer', () => {
	it('replays the slot’s current frame to a late-joining consumer, immediately and once', async () => {
		// A consumer that joins a stream already open in this page causes no worker traffic, so
		// the join replays the frame the slot holds.
		const gotA: DataFrame[] = [];
		const offA = bind('osc', 'out', (f) => gotA.push(f));
		await settle();
		const frame1 = { shape: [1] } as unknown as DataFrame;
		MockWorker.instances[0].emit({ batch: [{ node: 'osc', slot: 'out', frame: frame1 }] });
		expect(gotA, 'the first consumer painted the frame').toEqual([frame1]);

		// The late joiner: no new worker frame, no timers — the cached frame arrives at once.
		const gotB: DataFrame[] = [];
		const offB = bind('osc', 'out', (f) => gotB.push(f));
		expect(gotB, 'a late joiner is served the cached current frame').toEqual([frame1]);
		expect(gotA, 'the replay reaches only the joiner, not the settled consumers').toEqual([
			frame1
		]);

		// And it is a replay, not a re-delivery loop: nothing further arrives unprompted.
		await vi.advanceTimersByTimeAsync(200);
		expect(gotB).toEqual([frame1]);
		offA();
		offB();
	});

	it('a joiner of a slot with no frame yet is not called', () => {
		const got: DataFrame[] = [];
		const off = bind('osc', 'out', (f) => got.push(f));
		expect(got).toEqual([]);
		off();
	});
});

describe('a held frame’s stamps', () => {
	it('land on the latest head, without a delivery', async () => {
		// The reducer sends a frame that says what the last one said as its stamps alone. The
		// metadata panel polls `latestHead`, so the stamps must show there; the viewers drew
		// nothing new, so no callback runs.
		const got: DataFrame[] = [];
		const off = bind('osc', 'out', (f) => got.push(f));
		await settle();
		const w = MockWorker.instances[0];
		const frame = { dtype: 'ARRAY', data: { dtype: '<f4', shape: [1], values: [3] }, meta: { procstart: 1, index: 1 } };
		w.emit({ batch: [{ node: 'osc', slot: 'out', frame }] });
		expect(got.length).toBe(1);
		w.emit({ batch: [{ node: 'osc', slot: 'out', stamps: { procstart: 2, index: 2 } }] });
		const head = latestHead('osc', 'out');
		expect(head?.meta).toEqual({ procstart: 2, index: 2 });
		expect(head?.array?.max, 'the body is the held one').toBe(3);
		expect(got[0].meta, 'the delivered frame is not changed').toEqual({ procstart: 1, index: 1 });
		expect(got.length, 'stamps alone deliver nothing').toBe(1);
		off();
	});
});

/** The registry alone decides what the backend is asked for, read once the tick has settled. */
describe('what the registry tells the backend', () => {
	it('opens once for a slot, whatever the viewer count, and closes when the last one goes', async () => {
		const offA = bind('osc', 'out');
		const offB = bind('osc', 'out');
		await settle();
		const w = MockWorker.instances[0];
		expect(opsOf(w, 'spec'), 'two viewers, one stream').toEqual([
			{ op: 'spec', node: 'osc', slot: 'out', specs: [], frames: true }
		]);

		offA();
		await settle();
		expect(opsOf(w, 'unsub'), 'one viewer left, and it is still watched').toEqual([]);
		offB();
		await settle();
		expect(opsOf(w, 'unsub')).toEqual([{ op: 'unsub', node: 'osc', slot: 'out' }]);
	});

	it('sends the specs only when the list actually changes', async () => {
		bindViewer('osc', 'out', 'a', [line(150)], () => {});
		await settle();
		const w = MockWorker.instances[0];
		expect(opsOf(w, 'spec')).toEqual([
			{ op: 'spec', node: 'osc', slot: 'out', specs: [line(150)], frames: true }
		]);

		// Re-binding the same viewer with the same need — a re-render — says nothing.
		bindViewer('osc', 'out', 'a', [line(150)], () => {});
		await settle();
		expect(opsOf(w, 'spec'), 'an unchanged need is not renegotiated').toHaveLength(1);

		// A resize is a real change, and it is sent.
		bindViewer('osc', 'out', 'a', [line(320)], () => {});
		await settle();
		expect(opsOf(w, 'spec')).toHaveLength(2);
		expect((opsOf(w, 'spec').at(-1) as { specs: unknown[] }).specs).toEqual([line(320)]);
	});

	it('collects every viewer’s need, and lets a reader contribute none', async () => {
		// Sent verbatim as a LIST: the bridge folds them, because only it has the real frame to
		// drop the ones a shape rules out. A null-spec viewer (the metadata panel) reads the same
		// stream without narrowing it to a budget it never asked for.
		bindViewer('osc', 'out', 'wide', [line(2000)], () => {});
		bindViewer('osc', 'out', 'narrow', [line(150)], () => {});
		bindViewer('osc', 'out', 'reader', null, () => {});
		await settle();
		const w = MockWorker.instances[0];
		expect((opsOf(w, 'spec').at(-1) as { specs: unknown[] }).specs).toEqual([
			line(2000),
			line(150)
		]);
	});
});
