import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { FakeEl, FakeSocket, FakeTerm, stubSockets } from '$lib/test/socket';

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

	it('keeps ONE Terminal per instance, so a panel can close and reopen without losing it', () => {
		const first = mod.termSession('abc', () => term);
		sock().open();
		first.attach(el('panel-1'));
		sock().deliver(new TextEncoder().encode('hello agent').buffer);

		// The panel unmounts: it stops speaking for the size, but the socket and the buffer stay.
		first.retract();
		expect(sock().closed, 'an unmount does not drop the stream').toBe(false);
		sock().deliver(new TextEncoder().encode(' — still running').buffer);

		// …and a NEW panel asking for the same instance is handed the same terminal, redrawn into
		// its element. Nothing was replayed: the scrollback is the Terminal object's own.
		const again = mod.termSession('abc', () => new FakeTerm());
		expect(again.term, 'a second ask mints a second terminal').toBe(term);
		const second = el('panel-2');
		again.attach(second);
		// xterm's `open()` does nothing once the terminal has an element, so a remount must move
		// what the first open built.
		expect((second as unknown as FakeEl).kids, 'the terminal was moved into the new panel')
			.toEqual([term.element]);
		expect(term.opened, 'and never opened twice').toHaveLength(1);
		expect(term.written.join('')).toBe('hello agent — still running');
		expect(FakeSocket.all).toHaveLength(1);
	});

	it('carries bytes both ways', () => {
		const s = mod.termSession('abc', () => term);
		sock().open();
		expect(sock().url).toBe('ws://here:8000/term/abc');
		expect(sock().binaryType).toBe('arraybuffer');
		s.attach(el('p'));
		term.type('ls\r');
		expect(sock().sent.at(-1)).toEqual(new TextEncoder().encode('ls\r'));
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

	it('nudges the size on attach, so a full-screen TUI repaints itself', () => {
		const s = mod.termSession('abc', () => term);
		sock().open();
		s.attach(el('p'));
		s.propose(100, 30);
		expect(sock().control()).toEqual([
			{ op: 'resize', cols: 99, rows: 30 },
			{ op: 'resize', cols: 100, rows: 30 }
		]);

		// Only on attach: a container that settles at the same size afterwards says nothing more.
		s.propose(100, 30);
		expect(sock().control()).toHaveLength(2);
		s.propose(90, 30);
		expect(sock().control().at(-1)).toEqual({ op: 'resize', cols: 90, rows: 30 });
	});

	it('proposes what the fit addon measured, and says nothing when it measured nothing', () => {
		const s = mod.termSession('abc', () => term);
		sock().open();
		s.attach(el('p'));
		s.refit();
		expect(sock().control(), 'a terminal with no laid-out box proposes nothing').toEqual([]);
		term.fits = { cols: 64, rows: 16 };
		s.refit();
		expect(sock().control().at(-1)).toEqual({ op: 'resize', cols: 64, rows: 16 });
	});

	it('retracts with a zero size, and proposes again on the next attach', () => {
		const s = mod.termSession('abc', () => term);
		sock().open();
		s.attach(el('p'));
		s.propose(100, 30);
		s.retract();
		expect(sock().control().at(-1)).toEqual({ op: 'resize', cols: 0, rows: 0 });
		s.attach(el('p2'));
		s.propose(100, 30);
		expect(sock().control().slice(-2)).toEqual([
			{ op: 'resize', cols: 99, rows: 30 },
			{ op: 'resize', cols: 100, rows: 30 }
		]);
	});

	it('detaches by dropping the socket and keeping the terminal; ending drops both', () => {
		const s = mod.termSession('abc', () => term);
		sock().open();
		s.attach(el('p'));
		s.detach();
		expect(sock().closed, 'the manager sees the detach and re-arbitrates the size').toBe(true);
		expect(term.disposed, 'the transcript survives a detach').toBe(false);
		expect(mod.liveTermSessions()).toEqual(['abc']);

		// Re-attaching from the switcher opens a fresh socket onto the SAME terminal.
		s.attach(el('p'));
		expect(FakeSocket.all).toHaveLength(2);
		expect(sock().closed).toBe(false);

		mod.endTermSession('abc');
		expect(term.disposed).toBe(true);
		expect(sock().closed).toBe(true);
		expect(mod.liveTermSessions()).toEqual([]);
	});

	// The panel's ResizeObserver fires before the handshake completes, so the first proposal
	// must wait for the open socket and not be lost.
	it('holds the first proposal until the socket is open, nudge and all', () => {
		const s = mod.termSession('abc', () => term);
		s.attach(el('p'));
		term.fits = { cols: 88, rows: 38 };
		s.refit();
		expect(sock().readyState, 'this is the beat the panel measures in').toBe(FakeSocket.CONNECTING);
		expect(sock().control(), 'a CONNECTING socket carries nothing').toEqual([]);

		sock().open();
		expect(sock().control(), 'and what the panel measured is what lands, nudge intact').toEqual([
			{ op: 'resize', cols: 87, rows: 38 },
			{ op: 'resize', cols: 88, rows: 38 }
		]);
	});

	// One host, one terminal. A panel switching instances keeps its host element (`{#if id}` never
	// goes false), so an attach replaces what the host shows.
	it('draws into a host ALONE, so switching instances does not stack two terminals', () => {
		const host = el('panel');
		const first = mod.termSession('a', () => term);
		first.attach(host);
		expect((host as unknown as FakeEl).kids).toEqual([term.element]);

		const second = mod.termSession('b', () => new FakeTerm());
		second.attach(host);
		expect((host as unknown as FakeEl).kids, 'the host shows the instance it switched to').toEqual([
			second.term.element
		]);
		// …and the one it left keeps its element, so switching back is still a re-attach.
		first.attach(host);
		expect((host as unknown as FakeEl).kids).toEqual([term.element]);
		expect(term.opened, 'never opened twice').toHaveLength(1);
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
