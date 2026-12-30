import { vi } from 'vitest';
import type { TerminalLike } from '#lib/stores/termSession.ts';

/** A stand-in for the browser's `WebSocket`. It starts CONNECTING, as a real one does. */
export class FakeSocket {
	static all: FakeSocket[] = [];
	static CONNECTING = 0;
	static OPEN = 1;
	binaryType = '';
	readyState = 0;
	sent: unknown[] = [];
	closed = false;
	private listeners: Record<string, ((e: unknown) => void)[]> = {};
	constructor(readonly url: string) {
		FakeSocket.all.push(this);
	}
	addEventListener(t: string, cb: (e: unknown) => void): void {
		(this.listeners[t] ??= []).push(cb);
	}
	send(d: unknown): void {
		this.sent.push(d);
	}
	close(): void {
		this.closed = true;
		this.readyState = 3;
	}
	/** The handshake completing. */
	open(): void {
		this.readyState = 1;
		for (const cb of this.listeners.open ?? []) cb({});
	}
	/** The connection going away under us — a backend restart, a dropped link. */
	drop(): void {
		this.readyState = 3;
		for (const cb of this.listeners.close ?? []) cb({});
	}
	/** A frame from the manager. */
	deliver(data: unknown): void {
		for (const cb of this.listeners.message ?? []) cb({ data });
	}
	/** Everything this socket sent, JSON control frames parsed. */
	control(): Record<string, unknown>[] {
		return this.sent
			.filter((s): s is string => typeof s === 'string')
			.map((s) => JSON.parse(s) as Record<string, unknown>);
	}
}

/** `FakeSocket` as the `WebSocket` of a page at `here:8000`, with no socket made yet. */
export function stubSockets(): void {
	FakeSocket.all = [];
	vi.stubGlobal('WebSocket', FakeSocket as unknown as typeof WebSocket);
	vi.stubGlobal('location', { protocol: 'http:', host: 'here:8000' });
}

/** A stand-in for xterm's own element: what `open()` BUILDS and every later attach moves. */
export class FakeEl {
	kids: unknown[] = [];
	constructor(readonly name: string) {}
	appendChild(c: unknown): void {
		this.kids.push(c);
	}
	replaceChildren(...kids: unknown[]): void {
		this.kids = kids;
	}
}

/** A stand-in for xterm's `Terminal` — the calls the session drives, recorded. `open` builds an
 * element and, like the real one from 5.3 on, does nothing at all once it has. */
export class FakeTerm implements TerminalLike {
	element: HTMLElement | undefined;
	written: string[] = [];
	opened: unknown[] = [];
	size: [number, number] | null = null;
	disposed = false;
	fits: { cols: number; rows: number } | undefined;
	private typed: ((d: string) => void) | null = null;
	open(el: HTMLElement): void {
		this.opened.push(el);
		// xterm's own `open` BUILDS its element and inserts it into the parent — which is how a
		// first-time-open session lands beside a terminal the host was already showing.
		this.element ??= new FakeEl('xterm') as unknown as HTMLElement;
		(el as unknown as FakeEl).appendChild(this.element);
	}
	write(d: Uint8Array | string): void {
		this.written.push(typeof d === 'string' ? d : new TextDecoder().decode(d));
	}
	resize(cols: number, rows: number): void {
		this.size = [cols, rows];
	}
	onData(cb: (d: string) => void): { dispose(): void } {
		this.typed = cb;
		return { dispose() {} };
	}
	proposeDimensions(): { cols: number; rows: number } | undefined {
		return this.fits;
	}
	dispose(): void {
		this.disposed = true;
	}
	/** The user pressing a key. */
	type(s: string): void {
		this.typed?.(s);
	}
}
