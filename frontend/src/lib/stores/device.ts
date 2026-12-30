/** The soft keyboard's overlap of the layout viewport, published as `--kb-inset` so `#lib/ui/index.ts`
 * primitives can read it without importing a store. */

/** Keep `--kb-inset` current; returns the listener removal. */
export function trackKeyboardInset(): () => void {
	const vv = window.visualViewport;
	const measure = (): void => {
		document.documentElement.style.setProperty('--kb-inset', `${vv ? Math.max(0, window.innerHeight - vv.height) : 0}px`);
	};
	const stop = new AbortController();
	// The layout viewport is the reference the overlap is measured against, so it moves it too.
	vv?.addEventListener('resize', measure, { signal: stop.signal });
	window.addEventListener('resize', measure, { signal: stop.signal });
	measure();
	return () => stop.abort();
}
