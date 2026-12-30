import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { FakeEl, FakeSocket, FakeTerm, stubSockets } from '#lib/test/socket.ts';

let mod: typeof import('./termSession');
let term: FakeTerm;

beforeEach(async () => {
	vi.resetModules();
	stubSockets();
	mod = await import('./termSession');
	term = new FakeTerm();
});

afterEach(() => {
	vi.unstubAllGlobals();
});

const el = (name: string): HTMLElement => new FakeEl(name) as unknown as HTMLElement;
const sock = (): FakeSocket => FakeSocket.all[FakeSocket.all.length - 1];

describe('the terminal store', () => {
	it('keeps what is typed during the handshake, and sends it the instant the socket opens', () => {
		const s = mod.termSession('abc', () => term);
		s.attach(el('panel-1'));
		term.type('ls');
		term.type('\r');
		expect(sock().sent, 'a connecting socket carries nothing yet').toEqual([]);
		sock().open();
		const bytes = sock().sent.filter((d): d is Uint8Array => d instanceof Uint8Array).map((d) => new TextDecoder().decode(d));
		expect(bytes, 'typed before the open, out in order after it').toEqual(['ls', '\r']);
		term.type('x');
		expect(sock().sent.length, 'and an open socket carries a key at once').toBe(bytes.length + sock().control().length + 1);
	});

	it('sizes the terminal from the manager ALONE, and never answers a size with a size', () => {
		const s = mod.termSession('abc', () => term);
		sock().open();
		s.attach(el('p'));
		s.propose(80, 24);
		const asked = sock().control().length;

		sock().deliver(JSON.stringify({ op: 'size', cols: 120, rows: 40 }));
		expect(term.size, 'an authoritative size sets the terminal directly').toEqual([120, 40]);
		expect(sock().control()).toHaveLength(asked);

		// The invariant, stated as the loop it prevents: whatever arrives, this view proposes only
		// what its own container measured. A size that fed back into the fit addon would have two
		// views answering each other's frames forever.
		sock().deliver(JSON.stringify({ op: 'size', cols: 200, rows: 60 }));
		expect(sock().control()).toHaveLength(asked);
	});

	it('opens a fresh socket when the panel is shown again after the link dropped', () => {
		const s = mod.termSession('abc', () => term);
		sock().open();
		s.attach(el('p'));
		sock().drop();

		s.attach(el('p'));
		expect(FakeSocket.all, 'showing it again reconnects').toHaveLength(2);
		sock().open();
		term.fits = { cols: 40, rows: 10 };
		s.refit();
		expect(sock().control().at(-1)).toEqual({ op: 'resize', cols: 40, rows: 10 });
	});
});
