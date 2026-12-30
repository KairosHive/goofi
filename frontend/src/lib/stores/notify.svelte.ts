import { lazy } from '#lib/lazy.ts';

/** What a rejection says: its message, or the value itself. */
export function errorText(e: unknown): string {
	return (e as Error)?.message ?? String(e);
}

/** An answer of the message dialog: its label, and what it does once the dialog is closed. */
export type DialogButton = { label: string; onclick?: () => void };

/** The app's one transient alarm channel — not a queue: the latest message wins. */
export class NotifyStore {
	message = $state<string | null>(null);
	/** The message dialog, open while set: a title, a text and its buttons. */
	dialog = $state<{ title: string; text: string; buttons: DialogButton[] } | null>(null);

	/** Say what a load op warned of, in the op's own words. */
	warned(loaded: { warnings?: string[] }): void {
		const text = loaded.warnings?.join('\n');
		if (text) this.dialog = { title: 'Warning', text, buttons: [{ label: 'OK' }] };
	}

	raise(text: string): void {
		this.message = text;
	}

	/** Raise a verb plus whatever an RPC rejection threw. */
	failure(verb: string, e: unknown): void {
		this.raise(`${verb} failed: ${errorText(e)}`);
	}

	/** Dismiss — a click on the toast, or its own timeout. */
	clear(): void {
		this.message = null;
	}
}

/** The app-wide alarm singleton. */
export const notify = lazy(() => new NotifyStore());
