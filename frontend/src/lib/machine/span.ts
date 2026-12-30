/** Seconds as a state's interval and a transition's duration hold them: one count, or a range
 * the machine's seed draws in. */
import type { Span } from '#lib/api/generated.ts';

/** A span's two bounds: one count is both. */
export const boundsOf = (s: Span): [number, number] => (typeof s === 'number' ? [s, s] : [s.min, s.max]);

/** A span with both bounds times `f`, to two places. */
export function scaled(s: Span, f: number): Span {
	const at = (v: number): number => Number((v * f).toFixed(2));
	return typeof s === 'number' ? at(s) : { min: at(s.min), max: at(s.max) };
}

/** A span of seconds in the fewest words: one count, or the two bounds the seed draws between. */
export function seconds(s: Span, show: (v: number) => string = String): string {
	const [lo, hi] = boundsOf(s);
	return lo === hi ? `${show(lo)}s` : `${show(lo)}–${show(hi)}s`;
}
