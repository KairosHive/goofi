/** `v` held between `lo` and `hi`. */
export const clamp = (v: number, lo = 0, hi = 1): number => Math.min(hi, Math.max(lo, v));
/** A typed `[a, b, c]`, or bare numbers apart, as `n` numbers: a short list fills with zero, a
 * long one is cut. Null where a part is no number, or nothing is typed. */
export function numbersOf(text: string, n: number): number[] | null {
	const parts = text.replace(/[[\]]/g, '').split(/[,\s]+/).filter(Boolean).map(Number);
	if (parts.length === 0 || parts.some((v) => !Number.isFinite(v))) return null;
	return Array.from({ length: n }, (_, i) => parts[i] ?? 0);
}
/** `v` rounded to `places` decimals, as a number. */
export const fixed = (v: number, places = 3): number => Number(v.toFixed(places));
