/** The one answer both keyboard scopes ask: does this keystroke belong to a text editor or to the
 * app? Duck-typed over the two fields it reads, so it needs no DOM. */
export function isTextEditingTarget(target: EventTarget | null): boolean {
	const el = target as (Partial<HTMLElement> & EventTarget) | null;
	if (!el) return false;
	if (el.isContentEditable === true) return true;
	const tag = el.tagName ?? '';
	// A slider, toggle or colour well takes no letters, so the app's keys stay the app's.
	if (tag === 'INPUT') return !NO_TEXT.has((el as Partial<HTMLInputElement>).type ?? 'text');
	return tag === 'TEXTAREA' || tag === 'SELECT';
}
const NO_TEXT = new Set(['range', 'checkbox', 'radio', 'button', 'submit', 'reset', 'color', 'file']);

/** Whether a key or clipboard event is the app's to act on: no handler took it, and it is neither
 * typed into a text field nor sent inside an open dialog. The DOM says a modal owns the keyboard,
 * NOT `ui().modalOpen`: that count also rises for a merely expanded in-panel textarea. */
export function isAppEvent(e: Event): boolean {
	const t = e.target as Element | null;
	return !e.defaultPrevented && !isTextEditingTarget(t) && !t?.closest?.('dialog[open]');
}

/** An action for a field that opens to be typed over: it takes the focus with its text selected. */
export function focusSelect(el: HTMLInputElement): void {
	el.focus();
	el.select();
}
